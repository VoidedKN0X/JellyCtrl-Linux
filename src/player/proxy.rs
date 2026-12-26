// SPDX-License-Identifier: GPL-3.0-only
//! A small HTTP relay on 127.0.0.1 between GStreamer and the signed-in server.
//!
//! GStreamer fetches HLS playlists, segments, subtitles and direct streams through it, and the relay
//! adds the Authorization header (Client::authorize: only for the signed-in server, never over plain
//! HTTP to a server you didn't choose that for). So the access token never goes into an address, a
//! log or a redirect, the same as on Android, and HLS segments (which GStreamer fetches itself) are
//! authenticated too. The relay only answers addresses under a random secret path, so other programs
//! on the phone can't use it.

use std::sync::{Mutex, OnceLock};

use futures_util::StreamExt;
use rand::RngCore;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::api::Client;

struct Relay {
    port: u16,
    secret: String,
}

static RELAY: OnceLock<Option<Relay>> = OnceLock::new();
static CLIENT: Mutex<Option<Client>> = Mutex::new(None);

/// No data from the server for this long while GStreamer wants more: the connection is dead.
const UPSTREAM_STALL: std::time::Duration = std::time::Duration::from_secs(8);

/// Bytes the relay handed to GStreamer so far (for the diagnostics log's network speed).
pub static BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn relay() -> Option<&'static Relay> {
    RELAY
        .get_or_init(|| {
            let std_listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
            std_listener.set_nonblocking(true).ok()?;
            let port = std_listener.local_addr().ok()?.port();
            let mut b = [0u8; 16];
            rand::thread_rng().fill_bytes(&mut b);
            let secret = hex::encode(b);
            let s2 = secret.clone();
            crate::rt::rt().spawn(async move {
                let Ok(listener) = TcpListener::from_std(std_listener) else { return };
                loop {
                    let Ok((sock, _)) = listener.accept().await else { continue };
                    let s = s2.clone();
                    tokio::spawn(async move {
                        let _ = serve(sock, &s).await;
                    });
                }
            });
            Some(Relay { port, secret })
        })
        .as_ref()
}

/// The address GStreamer should open for `url`: through the relay when it's on `client`'s server,
/// otherwise unchanged (another site gets no token anyway).
pub fn local_url(client: &Client, url: &str) -> String {
    if !client.owns_url(url) {
        return url.to_string();
    }
    let Some(r) = relay() else { return url.to_string() };
    *CLIENT.lock().unwrap() = Some(client.clone());
    let Ok(u) = url::Url::parse(url) else { return url.to_string() };
    let mut out = format!("http://127.0.0.1:{}/{}{}", r.port, r.secret, u.path());
    if let Some(q) = u.query() {
        out.push('?');
        out.push_str(q);
    }
    out
}

async fn serve(mut sock: TcpStream, secret: &str) -> anyhow::Result<()> {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 2048];
    let head_end = loop {
        let n = sock.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if buf.len() > 32 * 1024 {
            return Ok(());
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let prefix = format!("/{secret}/");
    let client = CLIENT.lock().unwrap().clone();
    let (Some(rest), Some(client), true) = (target.strip_prefix(&prefix), client, method == "GET" || method == "HEAD") else {
        sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
        return Ok(());
    };
    let base = url::Url::parse(&client.base_url)?;
    let url = format!("{}://{}/{}", base.scheme(), base.host_str().unwrap_or("").to_string() + &base.port().map(|p| format!(":{p}")).unwrap_or_default(), rest);
    let mut req = crate::api::http().request(if method == "HEAD" { reqwest::Method::HEAD } else { reqwest::Method::GET }, &url).header("Accept-Encoding", "identity");
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            let k = k.trim();
            if k.eq_ignore_ascii_case("range") || k.eq_ignore_ascii_case("accept") || k.eq_ignore_ascii_case("icy-metadata") {
                req = req.header(k, v.trim());
            }
        }
    }
    let req = match client.authorize(req, &url, false) {
        Ok(r) => r,
        Err(_) => {
            sock.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
            return Ok(());
        }
    };
    let resp = match client.sent(req).await {
        Ok(r) => r,
        Err(_) => {
            sock.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
            return Ok(());
        }
    };
    let status = resp.status();
    let mut out = format!("HTTP/1.1 {} {}\r\nConnection: close\r\n", status.as_u16(), status.canonical_reason().unwrap_or(""));
    for name in ["content-type", "content-length", "content-range", "accept-ranges", "last-modified", "etag"] {
        if let Some(v) = resp.headers().get(name).and_then(|v| v.to_str().ok()) {
            out.push_str(&format!("{name}: {v}\r\n"));
        }
    }
    out.push_str("\r\n");
    sock.write_all(out.as_bytes()).await?;
    if method == "HEAD" {
        return Ok(());
    }
    let mut body = resp.bytes_stream();
    loop {
        // The server stopped sending in the middle (a dead connection after Wi-Fi roamed, a NAT
        // or proxy that dropped it): hang up, so GStreamer connects again from where it got to
        // (Range) instead of waiting for a minute while its buffer runs dry.
        let chunk = match tokio::time::timeout(UPSTREAM_STALL, body.next()).await {
            Ok(Some(c)) => c?,
            Ok(None) => break,
            Err(_) => {
                super::diag::log("relay", &format!("upstream stalled for {} s, reconnecting", UPSTREAM_STALL.as_secs()));
                return Ok(());
            }
        };
        sock.write_all(&chunk).await?;
        BYTES.fetch_add(chunk.len() as u64, std::sync::atomic::Ordering::Relaxed);
    }
    sock.flush().await?;
    Ok(())
}
