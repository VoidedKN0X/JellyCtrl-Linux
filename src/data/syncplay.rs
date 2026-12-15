// SPDX-License-Identifier: GPL-3.0-only
//! SyncPlay, "watch together" (SyncPlay.kt, SyncClock.kt): being in one of the server's groups,
//! keeping this phone's clock lined up with the server's, and passing the group's queue and
//! commands on to the video player. The player carries the commands out; this module only talks to
//! the server (the /SyncPlay endpoints and the live connection's updates). Main thread.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicI64, Ordering};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{Client, Q};
use crate::data::accounts;
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::util::Message;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct SyncGroup {
    pub group_id: String,
    pub group_name: String,
    /// Idle, Waiting, Paused or Playing.
    pub state: String,
    pub participants: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct SyncQueueItem {
    pub item_id: String,
    pub playlist_item_id: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct SyncQueue {
    pub reason: String,
    pub last_update: Option<String>,
    pub playlist: Vec<SyncQueueItem>,
    pub playing_item_index: i32,
    pub start_position_ticks: i64,
    pub is_playing: bool,
}

impl SyncQueue {
    pub fn current(&self) -> Option<&SyncQueueItem> {
        if self.playing_item_index < 0 {
            return None;
        }
        self.playlist.get(self.playing_item_index as usize)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SyncCommand {
    pub group_id: String,
    pub playlist_item_id: String,
    pub when: Option<String>,
    pub position_ticks: Option<i64>,
    pub command: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct UtcTime {
    request_reception_time: String,
    response_transmission_time: String,
}

/// Ids compare without dashes or case.
pub fn same_id(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.replace('-', "").eq_ignore_ascii_case(&b.replace('-', "")),
        _ => false,
    }
}

/// Server clock minus phone clock (ms).
static OFFSET_MS: AtomicI64 = AtomicI64::new(0);
static BEST_RTT: AtomicI64 = AtomicI64::new(i64::MAX);

thread_local! {
    static GROUP: RefCell<Option<SyncGroup>> = const { RefCell::new(None) };
    static QUEUE: RefCell<Option<SyncQueue>> = const { RefCell::new(None) };
    static JOINED_AT: Cell<i64> = const { Cell::new(0) };
    static CLOCK_GEN: Cell<u64> = const { Cell::new(0) };
    static SCREEN_OPEN: Cell<bool> = const { Cell::new(false) };
    static WATCHERS: RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn()>)>> = const { RefCell::new(Vec::new()) };
}

fn wall_ms() -> i64 {
    gtk::glib::real_time() / 1000
}

pub fn group() -> Option<SyncGroup> {
    GROUP.try_with(|g| g.borrow().clone()).ok().flatten()
}
pub fn queue() -> Option<SyncQueue> {
    QUEUE.try_with(|q| q.borrow().clone()).ok().flatten()
}

/// Whether the live connection is needed for SyncPlay (in a group, or the screen is open).
pub fn in_use() -> bool {
    group().is_some() || SCREEN_OPEN.try_with(|s| s.get()).unwrap_or(false)
}

pub fn set_screen_open(open: bool) {
    SCREEN_OPEN.with(|s| s.set(open));
    crate::data::socket::update();
}

/// Calls `f` when the group or its queue changes, while `owner` lives.
pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn() + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    // The owner keeps `f` (it goes with the owner's screen, release.rs); the list only a weak reference.
    let f: Rc<dyn Fn()> = Rc::new(f);
    let f = crate::ui::release::tie(owner, f);
    WATCHERS.with(|w| w.borrow_mut().push((weak, f)));
}

fn changed() {
    let list: Vec<_> = WATCHERS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
        w.iter().filter_map(|(_, f)| f.upgrade()).collect()
    });
    for f in list {
        f();
    }
    crate::data::socket::update();
}

/// The server's time now (ms since 1970).
pub fn server_now() -> i64 {
    wall_ms() + OFFSET_MS.load(Ordering::Relaxed)
}

/// A server time as a time on this phone's clock.
pub fn local_time_of(iso: Option<&str>) -> Option<i64> {
    crate::ui::fmt::iso_to_epoch_ms(iso).map(|t| t - OFFSET_MS.load(Ordering::Relaxed))
}

/// Where the queue's current item is now (ticks).
pub fn position_now_ticks(q: &SyncQueue) -> i64 {
    let updated = crate::ui::fmt::iso_to_epoch_ms(q.last_update.as_deref());
    let elapsed = match updated {
        Some(u) if q.is_playing => (server_now() - u).max(0),
        _ => 0,
    };
    q.start_position_ticks + elapsed * 10_000
}

fn api() -> anyhow::Result<Client> {
    accounts::client().ok_or_else(|| Message(t("Not signed in").into()).into())
}

async fn post(path: &'static str, body: Option<Value>) -> anyhow::Result<()> {
    let c = api()?;
    rt::run(async move { c.post_unit(path, &Q::new(), body.as_ref()).await }).await
}

// ---------------------------------------------------------------- groups

pub async fn list_groups() -> anyhow::Result<Vec<SyncGroup>> {
    let c = api()?;
    rt::run(async move { c.get("SyncPlay/List", &Q::new()).await }).await
}

/// Waits a few seconds for the live connection; the group's updates arrive over it.
async fn await_connection() -> anyhow::Result<()> {
    crate::data::socket::update();
    for _ in 0..40 {
        if crate::data::socket::connected() {
            return Ok(());
        }
        gtk::glib::timeout_future(std::time::Duration::from_millis(200)).await;
    }
    Err(Message(t("Couldn't reach the server's live connection. Check the connection and try again.").into()).into())
}

pub async fn create(name: String) -> anyhow::Result<()> {
    await_connection().await?;
    let c = api()?;
    let answer: Value = rt::run(async move { c.post("SyncPlay/New", &Q::new(), Some(&json!({"GroupName": name}))).await }).await.unwrap_or(Value::Null);
    if group().is_none() {
        if let Ok(g) = serde_json::from_value::<SyncGroup>(answer) {
            if !g.group_id.is_empty() {
                joined(g);
            }
        }
    }
    Ok(())
}

pub async fn join(group_id: String) -> anyhow::Result<()> {
    await_connection().await?;
    post("SyncPlay/Join", Some(json!({"GroupId": group_id}))).await?;
    if !same_id(group().as_ref().map(|g| g.group_id.as_str()), Some(&group_id)) {
        gtk::glib::timeout_future(std::time::Duration::from_millis(1500)).await;
        if !same_id(group().as_ref().map(|g| g.group_id.as_str()), Some(&group_id)) {
            if let Ok(list) = list_groups().await {
                if let Some(g) = list.into_iter().find(|g| same_id(Some(&g.group_id), Some(&group_id))) {
                    joined(g);
                }
            }
        }
    }
    Ok(())
}

fn joined(g: SyncGroup) {
    if !same_id(Some(&g.group_id), group().as_ref().map(|x| x.group_id.as_str())) {
        QUEUE.with(|q| q.replace(None));
    }
    JOINED_AT.with(|j| j.set(gtk::glib::monotonic_time() / 1000));
    GROUP.with(|x| x.replace(Some(g)));
    start_clock();
    changed();
}

pub async fn leave() -> anyhow::Result<()> {
    let _ = post("SyncPlay/Leave", None).await;
    left();
    Ok(())
}

pub async fn request_unpause() -> anyhow::Result<()> {
    post("SyncPlay/Unpause", None).await
}
pub async fn request_pause() -> anyhow::Result<()> {
    post("SyncPlay/Pause", None).await
}
pub async fn request_seek(position_ticks: i64) -> anyhow::Result<()> {
    post("SyncPlay/Seek", Some(json!({"PositionTicks": position_ticks}))).await
}
pub async fn set_queue(item_ids: Vec<String>, index: usize, start_ticks: i64) -> anyhow::Result<()> {
    post("SyncPlay/SetNewQueue", Some(json!({"PlayingQueue": item_ids, "PlayingItemPosition": index, "StartPositionTicks": start_ticks}))).await
}
/// Only acts while `playlist_item_id` is still the group's current item.
pub async fn next_item(playlist_item_id: String) -> anyhow::Result<()> {
    post("SyncPlay/NextItem", Some(json!({"PlaylistItemId": playlist_item_id}))).await
}
pub async fn previous_item(playlist_item_id: String) -> anyhow::Result<()> {
    post("SyncPlay/PreviousItem", Some(json!({"PlaylistItemId": playlist_item_id}))).await
}

/// This phone is loading or stalled (`buffering`) or ready again.
pub async fn report_state(buffering: bool, position_ticks: i64, is_playing: bool, playlist_item_id: String) -> anyhow::Result<()> {
    let when = gtk::glib::DateTime::from_unix_utc(server_now() / 1000).ok().and_then(|d| d.add(gtk::glib::TimeSpan::from_milliseconds(server_now() % 1000)).ok()).and_then(|d| d.format_iso8601().ok()).map(|s| s.to_string()).unwrap_or_default();
    let body = json!({"When": when, "PositionTicks": position_ticks, "IsPlaying": is_playing, "PlaylistItemId": playlist_item_id});
    post(if buffering { "SyncPlay/Buffering" } else { "SyncPlay/Ready" }, Some(body)).await
}

/// `ignore`: the group doesn't wait for this phone (its player is closed).
pub async fn set_ignore_wait(ignore: bool) {
    if group().is_none() {
        return;
    }
    let _ = post("SyncPlay/SetIgnoreWait", Some(json!({"IgnoreWait": ignore}))).await;
}

// ---------------------------------------------------------------- updates from the server

fn toast(text: &str) {
    if crate::is_foreground() {
        if let Some(w) = crate::ui::window::Window::current() {
            w.toast(text);
        }
    }
}

/// A message from the live connection (main thread).
pub fn handle(kind: &str, data: &Value) {
    match kind {
        "SyncPlayCommand" => {
            tracing::debug!("syncplay command: {}", data.get("Command").and_then(|v| v.as_str()).unwrap_or(""));
            let Ok(cmd) = serde_json::from_value::<SyncCommand>(data.clone()) else { return };
            if same_id(Some(&cmd.group_id), group().as_ref().map(|g| g.group_id.as_str())) {
                if let Some(p) = crate::player::active() {
                    p.on_sync_command(&cmd);
                }
            }
        }
        "SyncPlayGroupUpdate" => {
            let Some(kind) = data.get("Type").and_then(|v| v.as_str()) else { return };
            on_group_update(kind, data.get("Data").cloned().unwrap_or(Value::Null));
        }
        _ => {}
    }
}

fn on_group_update(kind: &str, data: Value) {
    tracing::debug!("syncplay: {kind}");
    match kind {
        "GroupJoined" => {
            if let Ok(g) = serde_json::from_value::<SyncGroup>(data) {
                joined(g);
            }
        }
        "UserJoined" | "UserLeft" => {
            let name = data.as_str().unwrap_or("").to_string();
            GROUP.with(|g| {
                if let Some(g) = g.borrow_mut().as_mut() {
                    if kind == "UserJoined" {
                        if !g.participants.contains(&name) {
                            g.participants.push(name.clone());
                        }
                    } else {
                        g.participants.retain(|p| *p != name);
                    }
                }
            });
            if !name.is_empty() {
                toast(&f(if kind == "UserJoined" { "{a0} joined the group" } else { "{a0} left the group" }, &[("a0", &name)]));
            }
            changed();
        }
        "StateUpdate" => {
            if let Some(s) = data.get("State").and_then(|v| v.as_str()) {
                GROUP.with(|g| {
                    if let Some(g) = g.borrow_mut().as_mut() {
                        g.state = s.to_string();
                    }
                });
                changed();
            }
        }
        "PlayQueue" => {
            let Ok(q) = serde_json::from_value::<SyncQueue>(data) else { return };
            if group().is_none() {
                return;
            }
            QUEUE.with(|x| x.replace(Some(q.clone())));
            match crate::player::active() {
                Some(p) if p.sync_active.get() => p.sync_load(&q),
                Some(_) => {}
                None => open_player_for(&q),
            }
            changed();
        }
        "GroupLeft" | "NotInGroup" | "GroupDoesNotExist" => {
            let was = group().is_some();
            left();
            if was && kind == "GroupDoesNotExist" {
                toast(t("That group no longer exists"));
            }
        }
        "LibraryAccessDenied" => toast(t("Someone in the group can't see this title in their libraries, so it wasn't started")),
        _ => {}
    }
}

/// The group started something and no player is open: open it if JellyCtrl is on screen and
/// unlocked, otherwise tell the group not to wait for this phone.
fn open_player_for(q: &SyncQueue) {
    if q.current().is_none() || !matches!(q.reason.as_str(), "NewPlaylist" | "SetCurrentItem" | "NextItem" | "PreviousItem") {
        return;
    }
    let locked = crate::data::lock::enabled() && !crate::data::lock::is_open();
    match crate::ui::window::Window::current() {
        Some(w) if crate::is_foreground() && !locked => crate::player::play_sync(&w),
        _ => rt::spawn_local(async { set_ignore_wait(true).await }),
    }
}

fn left() {
    GROUP.with(|g| g.replace(None));
    QUEUE.with(|q| q.replace(None));
    CLOCK_GEN.with(|c| c.set(c.get() + 1));
    BEST_RTT.store(i64::MAX, Ordering::Relaxed);
    if let Some(p) = crate::player::active() {
        p.on_sync_left();
    }
    changed();
}

/// Signed out, another account, or locked: the group belonged to the session that's gone.
pub fn reset() {
    if group().is_some() {
        left();
    }
}

/// The connection came back while in a group and the player follows it: join again, so the server
/// sends the group and its queue once more.
pub fn on_reconnected() {
    let Some(g) = group() else { return };
    if !crate::player::active().is_some_and(|p| p.sync_active.get()) {
        return;
    }
    rt::spawn_local(async move {
        let _ = join(g.group_id).await;
    });
}

/// The server's group list, just fetched: forget a group that's gone or no longer has us.
pub fn reconcile(groups: &[SyncGroup]) {
    let Some(mine) = group() else { return };
    let since = gtk::glib::monotonic_time() / 1000 - JOINED_AT.with(|j| j.get());
    if since < 10_000 {
        return;
    }
    let me = accounts::active().map(|s| s.account.user_name);
    match groups.iter().find(|g| same_id(Some(&g.group_id), Some(&mine.group_id))) {
        None => left(),
        Some(l) if me.as_ref().is_some_and(|m| !l.participants.is_empty() && !l.participants.iter().any(|p| p.eq_ignore_ascii_case(m))) => left(),
        Some(l) => {
            GROUP.with(|g| g.replace(Some(SyncGroup { group_name: l.group_name.clone(), state: l.state.clone(), participants: l.participants.clone(), ..mine })));
            changed();
        }
    }
}

// ---------------------------------------------------------------- clock

/// Round trip without the server's own time; never negative.
pub fn round_trip_ms(sent: i64, server_in: i64, server_out: i64, received: i64) -> i64 {
    ((received - sent) - (server_out - server_in)).max(0)
}

/// Server clock minus phone clock, assuming the way there took as long as the way back.
pub fn offset_ms(sent: i64, server_in: i64, server_out: i64, received: i64) -> i64 {
    ((server_in - sent) + (server_out - received)) / 2
}

/// Measures the server's clock a few times quickly, then once a minute.
fn start_clock() {
    let generation = CLOCK_GEN.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    rt::spawn_local(async move {
        let mut round = 0;
        while CLOCK_GEN.with(|c| c.get()) == generation && group().is_some() {
            if let Some(c) = accounts::client() {
                rt::run(async move { measure(c).await }).await;
            }
            round += 1;
            gtk::glib::timeout_future(std::time::Duration::from_millis(if round < 4 { 1500 } else { 60_000 })).await;
        }
    });
}

async fn measure(c: Client) {
    let sent = gtk::glib::real_time() / 1000;
    let Ok(time) = c.get::<UtcTime>("GetUtcTime", &Q::new()).await else { return };
    let received = gtk::glib::real_time() / 1000;
    let (Some(si), Some(so)) = (crate::ui::fmt::iso_to_epoch_ms(Some(&time.request_reception_time)), crate::ui::fmt::iso_to_epoch_ms(Some(&time.response_transmission_time))) else { return };
    let rtt = round_trip_ms(sent, si, so, received);
    if rtt <= BEST_RTT.load(Ordering::Relaxed) {
        BEST_RTT.store(rtt, Ordering::Relaxed);
        OFFSET_MS.store(offset_ms(sent, si, so, received), Ordering::Relaxed);
    }
    let _ = c.post_unit("SyncPlay/Ping", &Q::new(), Some(&json!({"Ping": rtt / 2}))).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock() {
        assert_eq!(round_trip_ms(0, 100, 110, 30), 20);
        assert_eq!(offset_ms(0, 100, 110, 30), 90);
        assert!(same_id(Some("AB-cd"), Some("abcd")));
    }
}
