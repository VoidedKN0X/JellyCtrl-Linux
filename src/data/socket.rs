// SPDX-License-Identifier: GPL-3.0-only
//! The live connection to the signed-in server (`/socket`, ServerSocket.kt), over which the server
//! sends remote-control commands and SyncPlay updates. The access token travels in the
//! Authorization header, never in the address, and never over plain HTTP unless you chose that for
//! the server. It's only open while it's of use: JellyCtrl is on screen (or music plays) and either
//! other devices may control this phone, or Watch together is in use. Reconnects with growing pauses.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use crate::api::Client;
use crate::data::{accounts, prefs};
use crate::rt;

static CONNECTED: AtomicBool = AtomicBool::new(false);
const RETRY_MS: [u64; 5] = [1_000, 3_000, 10_000, 30_000, 60_000];
const KEEP_ALIVE: &str = "{\"MessageType\":\"KeepAlive\"}";

enum Event {
    Opened,
    Message(String, Value),
}

thread_local! {
    static CURRENT: RefCell<Option<(String, rt::TaskGuard)>> = const { RefCell::new(None) };
    static STARTED: Cell<bool> = const { Cell::new(false) };
    static REMOTE: Cell<Option<bool>> = const { Cell::new(None) };
}

pub fn connected() -> bool {
    CONNECTED.load(Ordering::Relaxed)
}

/// Starts watching when the connection is wanted (call once at startup).
pub fn start() {
    if STARTED.with(|s| s.replace(true)) {
        return;
    }
    poke();
}

/// Something the connection depends on changed (foreground, account, settings, music or the
/// player): open or close it now, and tell the server when "Let other devices control this phone"
/// flipped. Called where those change (no polling timer: it woke the phone every 2 s). Main thread.
pub fn poke() {
    if !STARTED.with(|s| s.get()) || !gtk::glib::MainContext::default().is_owner() {
        return;
    }
    update();
    let on = prefs::load().remote_control;
    if REMOTE.with(|r| r.replace(Some(on))).is_some_and(|was| was != on) {
        if let Some(c) = accounts::client() {
            rt::rt().spawn(async move { c.post_capabilities(on).await });
        }
    }
}

/// Opens, keeps or closes the connection as the situation asks. Main thread.
pub fn update() {
    let wanted = accounts::client().filter(|_| (crate::is_foreground() || crate::music::is_running() || crate::player::is_open()) && (prefs::load().remote_control || crate::data::syncplay::in_use()));
    let key = wanted.as_ref().map(|c| format!("{}|{}|{}", c.base_url, c.token.as_deref().unwrap_or(""), c.device_id));
    let same = CURRENT.with(|c| c.borrow().as_ref().map(|(k, _)| k.clone()) == key);
    if same {
        return;
    }
    // Another account, signed out or locked: the group belonged to the session that's gone.
    let had = CURRENT.with(|c| c.borrow_mut().take()).is_some();
    CONNECTED.store(false, Ordering::Relaxed);
    if had && key.is_some() {
        crate::data::syncplay::reset();
    }
    let (Some(c), Some(key)) = (wanted, key) else { return };
    let (tx, rx) = async_channel::unbounded::<Event>();
    let handle = rt::rt().spawn(keep_open(c, tx));
    CURRENT.with(|cur| cur.replace(Some((key, rt::TaskGuard::from_handle(handle)))));
    rt::spawn_local(async move {
        while let Ok(ev) = rx.recv().await {
            match ev {
                Event::Opened => crate::data::syncplay::on_reconnected(),
                Event::Message(kind, data) => {
                    crate::data::remote_target::handle(&kind, &data);
                    crate::data::syncplay::handle(&kind, &data);
                }
            }
        }
    });
}

async fn keep_open(c: Client, tx: async_channel::Sender<Event>) {
    let mut failures = 0usize;
    loop {
        let opened = session(&c, &tx).await;
        CONNECTED.store(false, Ordering::Relaxed);
        if tx.is_closed() {
            return;
        }
        failures = if opened { 0 } else { failures + 1 };
        tokio::time::sleep(Duration::from_millis(RETRY_MS[failures.min(RETRY_MS.len() - 1)])).await;
    }
}

/// One connection, from opening to its end. True when it was open at some point.
async fn session(c: &Client, tx: &async_channel::Sender<Event>) -> bool {
    let http_url = c.url("socket", &crate::api::Q::new());
    let Ok(parsed) = url::Url::parse(&http_url) else { return false };
    if !crate::api::cleartext_allowed(&parsed) {
        return false;
    }
    let ws_url = if let Some(rest) = http_url.strip_prefix("https://") { format!("wss://{rest}") } else { http_url.replacen("http://", "ws://", 1) };
    let Ok(mut req) = ws_url.into_client_request() else { return false };
    let Ok(h) = c.auth_header().parse() else { return false };
    req.headers_mut().insert("Authorization", h);
    // (Refused: nothing goes out, and the loop above looks again later.)
    let Ok(turn) = c.turn().await else { return false };
    let answer = tokio::time::timeout(Duration::from_secs(20), tokio_tungstenite::connect_async(req)).await;
    let status = match &answer {
        Ok(Ok(_)) => Some(101),
        Ok(Err(tokio_tungstenite::tungstenite::Error::Http(r))) => Some(r.status().as_u16()),
        _ => None,
    };
    turn.answered(status, matches!(&answer, Ok(Err(tokio_tungstenite::tungstenite::Error::Http(r))) if crate::api::says_refused(r.status().as_u16(), r.headers())));
    let ws = match answer {
        Ok(Ok((ws, _))) => ws,
        Ok(Err(e)) => {
            tracing::info!("live connection failed: {e}");
            return false;
        }
        Err(_) => return false,
    };
    tracing::debug!("live connection open");
    CONNECTED.store(true, Ordering::Relaxed);
    let _ = tx.send(Event::Opened).await;
    let (mut write, mut read) = ws.split();
    let mut keep_every: Option<Duration> = None;
    let mut next_ping = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let wait = match keep_every {
            Some(_) => next_ping,
            None => tokio::time::Instant::now() + Duration::from_secs(30),
        };
        tokio::select! {
            msg = read.next() => {
                let Some(Ok(msg)) = msg else { break };
                let text = match msg {
                    WsMessage::Text(t) => t.to_string(),
                    WsMessage::Close(_) => break,
                    WsMessage::Ping(p) => {
                        let _ = write.send(WsMessage::Pong(p)).await;
                        continue;
                    }
                    _ => continue,
                };
                let Ok(root) = serde_json::from_str::<Value>(&text) else { continue };
                let Some(kind) = root.get("MessageType").and_then(|v| v.as_str()).map(str::to_string) else { continue };
                let data = root.get("Data").cloned().unwrap_or(Value::Null);
                match kind.as_str() {
                    // How long the server waits on a silent connection: answer well within that.
                    "ForceKeepAlive" => {
                        let secs = data.as_i64().unwrap_or(60).clamp(10, 600) as u64;
                        keep_every = Some(Duration::from_millis(secs * 500));
                        let _ = write.send(WsMessage::Text(KEEP_ALIVE.into())).await;
                        next_ping = tokio::time::Instant::now() + keep_every.unwrap();
                    }
                    "KeepAlive" => {}
                    _ => {
                        if tx.send(Event::Message(kind, data)).await.is_err() {
                            break;
                        }
                    }
                }
            }
            _ = tokio::time::sleep_until(wait) => {
                if write.send(WsMessage::Text(KEEP_ALIVE.into())).await.is_err() {
                    break;
                }
                next_ping = tokio::time::Instant::now() + keep_every.unwrap_or(Duration::from_secs(30));
            }
        }
    }
    true
}
