// SPDX-License-Identifier: GPL-3.0-only
//! Downloads for watching offline (DownloadRepository.kt, DownloadWorker.kt, DownloadPlan.kt,
//! OfflineProgress.kt).
//!
//! - The list of downloads (titles and details) and the positions of downloads watched offline are
//!   encrypted at rest with the data key from the keyring (sealed.rs). The media files, posters and
//!   subtitles are ordinary files in ~/.local/share/jellyctrl/downloads, named by a hash of the
//!   item id, never by title, because the players open them directly.
//! - One download runs at a time, on Tokio: the original file, or a version converted by the server
//!   at the bitrate chosen in Settings. A dropped connection continues where it stopped (HTTP
//!   Range); a conversion starts again. Wi-Fi only, the space limit, retries with a growing wait.
//! - While anything is unfinished, an XDG autostart entry starts `jellyctrl --background` at login
//!   to pick it up again (Android's WorkManager after a reboot); it's removed when all are done.
//! - What you watch offline is kept and sent to the server once it can be reached.
//! - While the app is locked, a running download keeps the sign-in it needs in memory until the
//!   queue is empty; downloads waiting since a restart wait for the unlock.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Digest;

use crate::api::models::{Item, MediaSourceInfo, MediaStream};
use crate::api::{Client, Q};
use crate::data::network::{self, Net};
use crate::data::sealed::{Read, Sealed};
use crate::data::{accounts, lock, prefs};
use crate::i18n::{f, t};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Status {
    Queued,
    Running,
    Done,
    Failed,
    Paused,
}

/// A subtitle saved next to a download.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DownloadedSub {
    /// The stream's index on the server, so playback can pick the same subtitle as when streaming.
    pub index: i32,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub file_name: String,
    pub is_default: bool,
    pub is_forced: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub item_id: String,
    pub account_key: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub series_name: Option<String>,
    /// The item as the server described it (Jellyfin's JSON).
    pub item_json: String,
    pub file_name: String,
    pub poster_file: Option<String>,
    pub total_bytes: i64,
    pub downloaded_bytes: i64,
    pub status: Status,
    pub error: Option<String>,
    pub added_at: i64,
    /// Bits per second the server converted it to; 0 = the original file.
    pub bitrate: i64,
    pub subtitles: Vec<DownloadedSub>,
}

impl Default for Entry {
    fn default() -> Self {
        Self {
            item_id: String::new(),
            account_key: String::new(),
            name: String::new(),
            kind: None,
            series_name: None,
            item_json: String::new(),
            file_name: String::new(),
            poster_file: None,
            total_bytes: 0,
            downloaded_bytes: 0,
            status: Status::Queued,
            error: None,
            added_at: 0,
            bitrate: 0,
            subtitles: vec![],
        }
    }
}

impl Entry {
    pub fn converted(&self) -> bool {
        self.bitrate > 0
    }
    pub fn item(&self) -> Item {
        serde_json::from_str(&self.item_json).unwrap_or_else(|_| Item { id: self.item_id.clone(), name: Some(self.name.clone()), ..Default::default() })
    }
    pub fn progress(&self) -> f64 {
        if self.total_bytes > 0 { (self.downloaded_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) } else { 0.0 }
    }
}

/// Where a download watched offline got to, waiting to be sent to the server.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PendingProgress {
    pub account_key: String,
    pub item_id: String,
    pub position_ticks: i64,
    #[serde(default)]
    pub runtime_ticks: Option<i64>,
    /// When it was watched, ms since 1970.
    pub at: i64,
    /// A song that was heard to its end. That holds, whatever is played later: it has no place that a newer one
    /// replaces. Only marking it by hand goes over it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub heard: bool,
}

// ---------------------------------------------------------------- the rules (DownloadPlan.kt)

pub mod plan {
    use super::*;

    /// Audio bitrate inside converted videos.
    pub const VIDEO_AUDIO_BPS: i64 = 192_000;
    /// Biggest subtitle file kept.
    pub const MAX_SUBTITLE_BYTES: usize = 5 * 1024 * 1024;

    pub fn is_audio(item: &Item) -> bool {
        item.media_type.as_deref() == Some("Audio") || item.kind() == "Audio"
    }

    /// Bitrate to convert `item` to; 0 = the original file.
    pub fn bitrate_for(item: &Item, video_mbps: u32, music_kbps: u32) -> i64 {
        if is_audio(item) { music_kbps as i64 * 1000 } else { video_mbps as i64 * 1_000_000 }
    }

    pub fn converted_extension(item: &Item) -> &'static str {
        if is_audio(item) { "mp3" } else { "mp4" }
    }

    /// Tag in a half-finished file's name, so a part saved at another quality is never continued.
    pub fn part_tag(bitrate: i64) -> String {
        if bitrate <= 0 { "orig".into() } else { format!("b{bitrate}") }
    }

    /// The original file, or a conversion by the server (H.264 + AAC in MP4, or MP3) at `bitrate`.
    pub fn media_url(client: &Client, item: &Item, bitrate: i64, play_session_id: &str) -> String {
        if bitrate <= 0 {
            return client.download_url(&item.id);
        }
        let source = item.media_sources.first();
        let sid = source.and_then(|s| s.id.as_deref());
        if is_audio(item) {
            let q = Q::new()
                .s("static", false)
                .s("container", "mp3")
                .s("audioCodec", "mp3")
                .s("audioBitRate", bitrate)
                .s("maxAudioChannels", 2)
                .opt("mediaSourceId", sid)
                .s("deviceId", &client.device_id)
                .s("playSessionId", play_session_id);
            client.url(&format!("Audio/{}/stream.mp3", item.id), &q)
        } else {
            let video = (bitrate - VIDEO_AUDIO_BPS).max(bitrate / 2);
            let q = Q::new()
                .s("static", false)
                .s("container", "mp4")
                .s("videoCodec", "h264")
                .s("audioCodec", "aac")
                .s("videoBitRate", video)
                .s("audioBitRate", VIDEO_AUDIO_BPS)
                .s("maxAudioChannels", 2)
                .opt("mediaSourceId", sid)
                .opt("audioStreamIndex", source.and_then(|s| s.default_audio_stream_index))
                .s("deviceId", &client.device_id)
                .s("playSessionId", play_session_id)
                .s("subtitleMethod", "Drop");
            client.url(&format!("Videos/{}/stream.mp4", item.id), &q)
        }
    }

    /// The text format to ask for a subtitle in; None for picture subtitles.
    pub fn subtitle_format(codec: Option<&str>) -> Option<&'static str> {
        match codec.map(|c| c.to_lowercase()).as_deref() {
            Some("ass") | Some("ssa") => Some("ass"),
            Some("vtt") | Some("webvtt") => Some("vtt"),
            Some("srt") | Some("subrip") | Some("mov_text") | Some("tx3g") | Some("text") | Some("ttml") | Some("smi") | Some("sami") | Some("microdvd") => Some("srt"),
            _ => None,
        }
    }

    /// Subtitles to save with a video: separate files on the server, or every text subtitle of a conversion.
    pub fn subtitles_to_fetch(source: Option<&MediaSourceInfo>, converted: bool) -> Vec<MediaStream> {
        let mut seen = std::collections::HashSet::new();
        source
            .map(|s| s.media_streams.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.kind.as_deref() == Some("Subtitle") && subtitle_format(s.codec.as_deref()).is_some() && (converted || s.is_external))
            .filter(|s| seen.insert(s.index))
            .take(40)
            .collect()
    }

    pub fn subtitle_url(client: &Client, item_id: &str, source_id: &str, index: i32, format: &str) -> String {
        client.url(&format!("Videos/{item_id}/{source_id}/Subtitles/{index}/0/Stream.{format}"), &Q::new())
    }

    /// About how big the download will be; 0 when unknown.
    pub fn expected_bytes(item: &Item, bitrate: i64) -> i64 {
        let runtime = item.run_time_ticks.or_else(|| item.media_sources.first().and_then(|s| s.run_time_ticks)).unwrap_or(0) / 10_000_000;
        if bitrate <= 0 { item.media_sources.first().and_then(|s| s.size).unwrap_or(0) } else { bitrate / 8 * runtime }
    }

    pub fn exceeds_limit(used: i64, expected: i64, limit: i64) -> bool {
        limit > 0 && used + expected > limit
    }

    /// "Next N unwatched": the first n unplayed episodes after the last one you watched (no specials).
    pub fn next_unwatched(episodes: &[Item], n: usize) -> Vec<Item> {
        if n == 0 {
            return vec![];
        }
        let mut ordered: Vec<&Item> = episodes.iter().filter(|e| e.kind() == "Episode" && e.parent_index_number.unwrap_or(1) != 0 && e.location_type.as_deref() != Some("Virtual")).collect();
        ordered.sort_by_key(|e| (e.parent_index_number.unwrap_or(i32::MAX), e.index_number.unwrap_or(i32::MAX)));
        let last = ordered.iter().rposition(|e| e.played()).map(|i| i + 1).unwrap_or(0);
        ordered[last..].iter().filter(|e| !e.played()).take(n).map(|e| (*e).clone()).collect()
    }

    /// Jellyfin's resume rules: under 5 % isn't a resume point, from 90 % on it's watched.
    /// Returns (position, played), or None when there's nothing worth sending.
    pub fn progress_update(p: &PendingProgress) -> Option<(i64, bool)> {
        let Some(runtime) = p.runtime_ticks.filter(|r| *r > 0) else { return Some((p.position_ticks.max(0), false)) };
        let pct = p.position_ticks as f64 * 100.0 / runtime as f64;
        if pct >= 90.0 {
            Some((0, true))
        } else if pct < 5.0 {
            None
        } else {
            Some((p.position_ticks, false))
        }
    }
}

// ---------------------------------------------------------------- state

struct State {
    entries: Vec<Entry>,
    loaded: bool,
    index: Sealed,
    pending: Vec<PendingProgress>,
    /// When the newest place the server got in this run was watched, by account and item.
    arrived: Arrived,
    progress: Sealed,
    /// The download running now, so it can be stopped.
    current: Option<(String, tokio::task::AbortHandle)>,
    /// Sign-ins the queue needs, kept in memory until it's empty (also while the app is locked).
    clients: HashMap<String, Client>,
    /// Failed tries per item and when to try again.
    attempts: HashMap<String, (u32, Instant)>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static WAKE: OnceLock<tokio::sync::Notify> = OnceLock::new();
static EVENTS: OnceLock<async_channel::Sender<Event>> = OnceLock::new();

enum Event {
    Changed,
    /// Running: (title, progress 0..1, done bytes, total bytes)
    Progress(String, f64, i64, i64),
    Finished(String),
    Failed(String, String),
    Idle,
}

const MAX_ATTEMPTS: u32 = 8;
const GIB: i64 = 1024 * 1024 * 1024;

pub fn dir() -> PathBuf {
    gtk::glib::user_data_dir().join("jellyctrl").join("downloads")
}

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| {
        Mutex::new(State {
            entries: vec![],
            loaded: false,
            index: Sealed::new(list_path()),
            pending: vec![],
            arrived: HashMap::new(),
            progress: Sealed::new(progress_path()),
            current: None,
            clients: HashMap::new(),
            attempts: HashMap::new(),
        })
    })
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut g = state().lock().unwrap_or_else(|e| e.into_inner());
    f(&mut g)
}

/// There may be something to do now (also after unlocking: the sign-ins can be read again).
pub fn wake() {
    WAKE.get_or_init(tokio::sync::Notify::new).notify_one();
}

fn emit(e: Event) {
    if let Some(tx) = EVENTS.get() {
        let _ = tx.try_send(e);
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Local names come from a hash of the item id, never the id itself: a hostile server can't point
/// a download outside the folder.
pub fn local_base_name(item_id: &str) -> String {
    hex::encode(sha2::Sha256::digest(item_id.as_bytes()))[..32].to_string()
}

/// A stored file name inside the downloads folder, or None if it would leave it.
pub fn safe_file(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\\') || name.contains('\0') {
        return None;
    }
    Some(dir().join(name))
}

// (Before the files were read, what is here isn't all there is: never written over them. [load] puts it on top.)

fn save_index(s: &State) {
    if !s.loaded {
        return;
    }
    if let Ok(j) = serde_json::to_vec(&s.entries) {
        s.index.write(&j);
    }
}

fn save_progress(s: &State) {
    if !s.loaded {
        return;
    }
    if let Ok(j) = serde_json::to_vec(&s.pending) {
        s.progress.write(&j);
    }
}

/// Saves what couldn't be saved before. True: it still couldn't.
fn save_again() -> bool {
    if !with(|s| s.index.unsaved() || s.progress.unsaved()) {
        return false;
    }
    let _ = crate::data::keys::get(crate::data::keys::DATA, false);
    with(|s| {
        if s.index.unsaved() {
            save_index(s);
        }
        if s.progress.unsaved() {
            save_progress(s);
        }
        s.index.unsaved() || s.progress.unsaved()
    })
}

pub fn list_path() -> PathBuf {
    dir().join("index.json")
}

pub fn progress_path() -> PathBuf {
    gtk::glib::user_data_dir().join("jellyctrl").join("offline-progress.json")
}

fn load(s: &mut State, key: &Result<Option<[u8; 32]>, ()>) {
    // What was queued or watched before the files could be read (the keyring's question can be up for minutes) comes on
    // top of what they hold, and stays here as long as they can't be read.
    match if s.loaded && !s.index.unreadable { Read::Missing } else { s.index.read(key) } {
        Read::Ok(b) => {
            let new = std::mem::take(&mut s.entries);
            let saved: Vec<Entry> = crate::intact::parse(s.index.path(), &b).0;
            // Anything that was mid-download when the app stopped is queued again.
            s.entries = saved
                .into_iter()
                .filter(|e| !e.item_id.is_empty() && !new.iter().any(|n| n.item_id == e.item_id))
                .map(|mut e| {
                    if e.status == Status::Running {
                        e.status = Status::Queued;
                    }
                    e
                })
                .collect();
            if !new.is_empty() {
                s.entries.extend(new);
                s.index.write_later();
            }
        }
        Read::Missing if !s.entries.is_empty() && !s.loaded => s.index.write_later(),
        Read::Missing | Read::Unreadable => {}
    }
    match s.progress.read(key) {
        Read::Ok(b) => {
            // Positions from while the file couldn't be read come on top of what it holds.
            let new = std::mem::take(&mut s.pending);
            s.pending = crate::intact::parse(s.progress.path(), &b).0;
            for p in new {
                if put_place(&mut s.pending, &s.arrived, p) {
                    s.progress.write_later();
                }
            }
        }
        Read::Missing if !s.pending.is_empty() => s.progress.write_later(),
        Read::Missing | Read::Unreadable => {}
    }
    s.loaded = true;
}

// ---------------------------------------------------------------- start and events

type Watcher = (gtk::glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn()>);

thread_local! {
    static WATCHERS: RefCell<Vec<Watcher>> = const { RefCell::new(Vec::new()) };
    static NOTIFIED_AT: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// Starts reading the list and the download queue. Call once on the main thread at start-up
/// (the other functions start it too).
pub fn start() {
    if EVENTS.get().is_some() {
        return;
    }
    let (tx, rx) = async_channel::unbounded::<Event>();
    if EVENTS.set(tx).is_err() {
        return;
    }
    gtk::glib::MainContext::default().spawn_local(async move {
        while let Ok(ev) = rx.recv().await {
            on_event(ev);
        }
    });
    crate::rt::rt().spawn(async {
        reload().await;
        emit(Event::Changed);
        worker().await;
    });
}

fn ensure() {
    if EVENTS.get().is_none() && gtk::is_initialized_main_thread() {
        start();
    }
}

/// Calls `f` on the main loop after every change while `owner` is alive.
pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn() + 'static) {
    use gtk::prelude::*;
    ensure();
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
}

fn notify(id: &str, title: &str, body: Option<&str>, low: bool) {
    use gtk::prelude::*;
    if !prefs::load().notifications_allowed {
        return;
    }
    let Some(app) = gtk::gio::Application::default() else { return };
    let n = gtk::gio::Notification::new(title);
    n.set_body(body);
    n.set_icon(&gtk::gio::ThemedIcon::new(crate::APP_ID));
    n.set_category(Some("transfer"));
    n.set_priority(if low { gtk::gio::NotificationPriority::Low } else { gtk::gio::NotificationPriority::Normal });
    n.set_default_action_and_target_value("app.open", Some(&"downloads".to_variant()));
    app.send_notification(Some(id), &n);
}

fn on_event(ev: Event) {
    match ev {
        Event::Changed => {}
        Event::Progress(name, p, done, total) => {
            // The "Downloading …" notification, updated every few seconds (Phosh shows no bars).
            let now = gtk::glib::monotonic_time() / 1000;
            if now - NOTIFIED_AT.with(|n| n.get()) > 4000 {
                NOTIFIED_AT.with(|n| n.set(now));
                let body = if total > 0 {
                    f("{a0}%  ·  {a1} of {a2}", &[("a0", &((p * 100.0) as i64)), ("a1", &crate::ui::fmt::bytes(done)), ("a2", &crate::ui::fmt::bytes(total))])
                } else {
                    t("Preparing download").into()
                };
                notify("download", &f("Downloading {a0}", &[("a0", &name)]), Some(&body), true);
            }
        }
        Event::Finished(name) => {
            NOTIFIED_AT.with(|n| n.set(0));
            notify("download", t("Downloaded"), Some(&name), true);
        }
        Event::Failed(name, err) => {
            NOTIFIED_AT.with(|n| n.set(0));
            notify(&format!("failed:{name}"), t("Download failed"), Some(&format!("{name}: {err}")), false);
        }
        Event::Idle => {
            if !busy() {
                accounts::media_stopped();
            }
        }
    }
    set_autostart(busy());
    changed();
}

/// Starts JellyCtrl at login while downloads are unfinished.
pub fn set_autostart(on: bool) {
    let on = on && crate::data::prefs::load().background;
    let dir = gtk::glib::user_config_dir().join("autostart");
    let file = dir.join("com.vknxworks.JellyCtrl.desktop");
    if !on {
        let _ = std::fs::remove_file(file);
        return;
    }
    // Written again every time, so a stale entry (an old path) is fixed.
    let exe = crate::exe_path();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(
        file,
        format!("[Desktop Entry]\nType=Application\nName=JellyCtrl (downloads)\nComment=Finishes your downloads\nExec={exe} --background\nIcon=com.vknxworks.JellyCtrl\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n"),
    );
}

// ---------------------------------------------------------------- the list

/// Every download (empty until the list was read).
pub fn entries() -> Vec<Entry> {
    ensure();
    with(|s| s.entries.clone())
}

pub fn find(item_id: &str) -> Option<Entry> {
    ensure();
    with(|s| s.entries.iter().find(|e| Item::same_id(&e.item_id, item_id)).cloned())
}

/// The list was read (or found unreadable).
pub fn loaded() -> bool {
    ensure();
    with(|s| s.loaded)
}

/// The download list or the offline positions are encrypted and can't be opened right now.
pub fn unreadable() -> bool {
    ensure();
    with(|s| s.index.unreadable || s.progress.unreadable)
}

/// [unreadable] only because the keyring doesn't answer: they are read again by themselves ([worker]), and there is
/// nothing to start empty for.
pub fn silent() -> bool {
    with(|s| s.index.silent || s.progress.silent)
}

/// "Try again": reads the files once more. The keyring may show its password question again.
pub async fn retry_unreadable() {
    crate::data::guard::ask_again();
    crate::rt::run(reload()).await;
    emit(Event::Changed);
    wake();
}

/// Reads the files (again). The keyring is asked before the state is held: that can take a while.
async fn reload() {
    tokio::task::spawn_blocking(|| {
        let key = crate::data::keys::get(crate::data::keys::DATA, false);
        with(|s| load(s, &key));
    })
    .await
    .ok();
}

/// "Start empty": the files that can't be opened are renamed (kept), the lists start empty.
pub async fn start_empty() {
    crate::rt::run(async {
        tokio::task::spawn_blocking(|| {
            let key = crate::data::keys::get(crate::data::keys::DATA, false);
            with(|s| {
                // (What it says now counts, not what it said when the button was drawn.)
                load(s, &key);
                if s.index.unreadable && !s.index.silent {
                    s.index.set_aside();
                    s.index.write_later();
                }
                if s.progress.unreadable && !s.progress.silent {
                    s.progress.set_aside();
                }
                load(s, &key);
            })
        })
        .await
        .ok();
    })
    .await;
    emit(Event::Changed);
}

/// Something is queued or downloading.
pub fn busy() -> bool {
    ensure();
    busy_now()
}

fn busy_now() -> bool {
    with(|s| s.entries.iter().any(|e| matches!(e.status, Status::Queued | Status::Running)))
}

/// Bytes the downloads folder takes up.
pub fn used_bytes() -> i64 {
    std::fs::read_dir(dir()).map(|d| d.filter_map(|e| e.ok()).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len() as i64).sum()).unwrap_or(0)
}

/// Files in the downloads folder that no download in the list belongs to: what's left when the list was damaged or
/// started empty. (Only names that JellyCtrl gives.) None while the list can't be read.
pub fn strays() -> Option<Vec<(PathBuf, i64)>> {
    ensure();
    with(|s| {
        if !s.loaded || s.index.unreadable {
            return None;
        }
        let d = std::fs::read_dir(dir()).ok()?;
        Some(d.flatten().filter(|f| not_listed(&s.entries, &f.file_name().to_string_lossy())).filter_map(|f| Some((f.path(), f.metadata().ok().filter(|m| m.is_file())?.len() as i64))).collect())
    })
}

fn not_listed(entries: &[Entry], name: &str) -> bool {
    let Some((base, _)) = name.split_once('.') else { return false };
    let ours = base.len() == 32 && base.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    ours && !entries.iter().any(|e| {
        let own = |n: &str| n.split_once('.').map_or(n, |(b, _)| b) == base;
        local_base_name(&e.item_id) == base || own(&e.file_name) || e.poster_file.as_deref().is_some_and(own) || e.subtitles.iter().any(|x| own(&x.file_name))
    })
}

/// Removes those files; only when the user asked. False: some are still there.
pub fn remove_strays() -> bool {
    // (Looked up again: something may have come into the list since the question.)
    let ok = strays().is_some_and(|l| l.iter().filter(|(p, _)| std::fs::remove_file(p).is_err()).count() == 0);
    emit(Event::Changed);
    ok
}

/// The downloaded file of `item_id`, when it's complete.
pub fn local_file(item_id: &str) -> Option<PathBuf> {
    let e = find(item_id).filter(|e| e.status == Status::Done)?;
    safe_file(&e.file_name).filter(|p| p.is_file())
}

/// The poster saved with a download.
pub fn poster_file(e: &Entry) -> Option<PathBuf> {
    e.poster_file.as_deref().and_then(safe_file).filter(|p| p.is_file())
}

/// Subtitles saved with a download: (file, language, title).
pub fn local_subtitles(item_id: &str) -> Vec<(PathBuf, Option<String>, Option<String>)> {
    subtitles(item_id).into_iter().map(|(s, p)| (p, s.language, s.title)).collect()
}

/// The saved subtitles with everything known about them (index, default, forced…).
pub fn subtitles(item_id: &str) -> Vec<(DownloadedSub, PathBuf)> {
    let Some(e) = find(item_id) else { return vec![] };
    e.subtitles.iter().filter_map(|s| safe_file(&s.file_name).filter(|p| p.is_file()).map(|p| (s.clone(), p))).collect()
}

/// Queues `item` for the account `account_key`. `bitrate` asks the server to convert it; 0 = original.
pub fn enqueue(item: &Item, account_key: &str, bitrate: i64) {
    ensure();
    with(|s| {
        if s.index.unreadable {
            return;
        }
        let ext = if bitrate > 0 {
            plan::converted_extension(item).to_string()
        } else {
            let c = item.container.clone().or_else(|| item.media_sources.first().and_then(|m| m.container.clone())).unwrap_or_else(|| "mkv".into());
            let c = c.split(',').next().unwrap_or("").trim().to_lowercase();
            if !c.is_empty() && c.len() <= 5 && c.chars().all(|x| x.is_ascii_alphanumeric()) { c } else { "mkv".into() }
        };
        let base = local_base_name(&item.id);
        let existing = s.entries.iter().find(|e| e.item_id == item.id).cloned();
        let file_name = existing.as_ref().map(|e| e.file_name.clone()).filter(|n| safe_file(n).is_some() && n.ends_with(&format!(".{ext}"))).unwrap_or_else(|| format!("{base}.{ext}"));
        if let Some(old) = &existing {
            if old.file_name != file_name {
                if let Some(p) = safe_file(&old.file_name) {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        let entry = Entry {
            item_id: item.id.clone(),
            account_key: account_key.to_string(),
            name: item.name.clone().unwrap_or_else(|| t("Item").into()),
            kind: item.kind.clone(),
            series_name: item.series_name.clone(),
            item_json: serde_json::to_string(item).unwrap_or_default(),
            file_name,
            poster_file: existing.as_ref().and_then(|e| e.poster_file.clone()).filter(|n| safe_file(n).is_some()).or(Some(format!("{base}.jpg"))),
            bitrate: bitrate.max(0),
            added_at: now_ms(),
            ..Default::default()
        };
        s.attempts.remove(&item.id);
        s.entries.retain(|e| e.item_id != item.id);
        s.entries.push(entry);
        save_index(s);
    });
    set_autostart(true);
    emit(Event::Changed);
    wake();
}

pub fn retry(item_id: &str) {
    if let Some(e) = find(item_id) {
        enqueue(&e.item(), &e.account_key, e.bitrate);
    }
}

/// Stops a download and removes it with its files (Cancel and Delete).
pub fn delete(item_id: &str) {
    ensure();
    let removed = with(|s| {
        if s.index.unreadable {
            return None;
        }
        if let Some((id, h)) = &s.current {
            if id == item_id {
                h.abort();
            }
        }
        let e = s.entries.iter().find(|e| e.item_id == item_id).cloned()?;
        s.entries.retain(|x| x.item_id != item_id);
        s.attempts.remove(item_id);
        save_index(s);
        Some(e)
    });
    if let Some(e) = removed {
        remove_files(&e);
    }
    emit(Event::Changed);
    wake();
}

fn remove_files(e: &Entry) {
    if let Some(p) = safe_file(&e.file_name) {
        let _ = std::fs::remove_file(p);
    }
    delete_parts(e, None);
    for s in &e.subtitles {
        if let Some(p) = safe_file(&s.file_name) {
            let _ = std::fs::remove_file(p);
        }
    }
    if let Some(p) = e.poster_file.as_deref().and_then(safe_file) {
        let _ = std::fs::remove_file(p);
    }
}

/// Half-finished files of `e` (any quality), except `keep`.
fn delete_parts(e: &Entry, keep: Option<&PathBuf>) {
    let prefix = format!("{}.", e.file_name.rsplit_once('.').map(|(a, _)| a).unwrap_or(&e.file_name));
    if let Ok(d) = std::fs::read_dir(dir()) {
        for f in d.filter_map(|x| x.ok()) {
            let n = f.file_name().to_string_lossy().to_string();
            if n.starts_with(&prefix) && n.ends_with(".part") && Some(&f.path()) != keep {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}

/// When the newest place was watched that the server got, by account and item; with `true`: the newest of those that go
/// over a song heard to its end as well.
type Arrived = HashMap<(String, String, bool), i64>;

/// The server got a place of the same item that was watched later (or this one).
fn known(arrived: &Arrived, p: &PendingProgress) -> bool {
    arrived.get(&(p.account_key.clone(), p.item_id.clone(), p.heard)).is_some_and(|at| *at >= p.at)
}

/// Puts `p` among the places that wait, unless there's a newer one, here or on the server. True: there's something new.
fn put_place(pending: &mut Vec<PendingProgress>, arrived: &Arrived, p: PendingProgress) -> bool {
    let same = |x: &PendingProgress| x.account_key == p.account_key && x.item_id == p.item_id;
    if known(arrived, &p) || pending.iter().any(|x| same(x) && (x.heard, x.at) > (p.heard, p.at)) {
        return false;
    }
    pending.retain(|x| !same(x));
    pending.push(p);
    let n = pending.len();
    if n > 500 {
        pending.drain(..n - 500);
    }
    true
}

/// `p` is on the server, or what was marked by `hand`: older ones that wait here may not go over it. True: there was one.
fn place_arrived(pending: &mut Vec<PendingProgress>, arrived: &mut Arrived, p: &PendingProgress, hand: bool) -> bool {
    for over_heard in [false, true] {
        if !over_heard || hand || p.heard {
            let at = arrived.entry((p.account_key.clone(), p.item_id.clone(), over_heard)).or_insert(p.at);
            *at = p.at.max(*at);
        }
    }
    let n = pending.len();
    pending.retain(|x| !known(arrived, x));
    pending.len() != n
}

/// How far something is watched now, for [keep] and [arrived]. (Made with the report: when that fails later, this is
/// still the time it was watched. `at`: see [Moved].)
pub fn place(item_id: &str, position_ticks: i64, played: bool, at: i64) -> Option<PendingProgress> {
    ensure();
    let entry = find(item_id);
    let account = entry.as_ref().map(|e| e.account_key.clone()).or_else(|| accounts::active().map(|s| s.account.key()));
    let account_key = account?;
    let item = entry.as_ref().map(|e| e.item());
    let runtime = item.as_ref().and_then(|i| i.run_time_ticks);
    let heard = played && item.is_some_and(|i| i.kind() == "Audio");
    let (position, runtime) = if played {
        let r = runtime.unwrap_or(position_ticks).max(1);
        (r, Some(r))
    } else {
        (position_ticks, runtime)
    };
    Some(PendingProgress { account_key, item_id: entry.map(|e| e.item_id).unwrap_or_else(|| item_id.to_string()), position_ticks: position, runtime_ticks: runtime, at, heard })
}

/// Remembers how far a download was watched (or that it was finished), to send to the server once it can be reached.
pub fn keep(p: PendingProgress) {
    keep_quietly(p);
    wake();
}

/// The same without sending it: the report about it is on its way, and this is for when the app ends before that.
pub fn keep_quietly(p: PendingProgress) {
    if signed_out(&p.account_key) {
        return;
    }
    with(|s| {
        if put_place(&mut s.pending, &s.arrived, p) {
            save_progress(s);
        }
    });
}

/// Nothing of that account comes back. (Unless the list of accounts was damaged: it may be missing from it.)
fn signed_out(account_key: &str) -> bool {
    !accounts::list().iter().any(|a| a.key() == account_key) && crate::intact::complete(&accounts::path())
}

/// The film was stopped there: the download itself has the place from now on, also when the server got it. (Not for
/// every "how far": this writes the whole list.)
pub fn stopped_at(p: &PendingProgress) {
    if signed_out(&p.account_key) {
        return;
    }
    with(|s| {
        let Some(e) = s.entries.iter_mut().find(|e| e.account_key == p.account_key && e.item_id == p.item_id) else { return };
        let mut item = e.item();
        if set_place(&mut item, p) {
            e.item_json = serde_json::to_string(&item).unwrap_or_default();
            save_index(s);
        }
    });
}

/// When a film or song last went on: while it's paused the time stands still too, or a film paused here, watched to its
/// end elsewhere and closed here later would have the newest place.
#[derive(Default)]
pub struct Moved {
    id: String,
    place_ms: i64,
    at: i64,
}

impl Moved {
    /// Its state `now`; gives when it last went on. (A jump while paused counts as well.)
    pub fn see(&mut self, id: &str, playing: bool, place_ms: i64, now: i64) -> i64 {
        if playing || self.id != id || (place_ms - self.place_ms).abs() > 1000 {
            *self = Moved { id: id.to_string(), place_ms, at: now };
        }
        self.at
    }
}

/// While it plays: once a minute the download has the place too, for when the app is killed before "stopped".
pub fn plays_at(p: &PendingProgress) {
    static LAST: Mutex<Option<(String, i64)>> = Mutex::new(None);
    if minute_over(&mut LAST.lock().unwrap(), &p.item_id, p.at) {
        stopped_at(p);
    }
}

/// (The first time only from then on.)
fn minute_over(last: &mut Option<(String, i64)>, id: &str, at: i64) -> bool {
    let due = match last {
        Some((i, t)) if i == id => at - *t >= 60_000,
        _ => {
            *last = Some((id.to_string(), at));
            false
        }
    };
    if due {
        *last = Some((id.to_string(), at));
    }
    due
}

/// When the item was last watched, as it says itself.
fn watched_at(item: &Item) -> i64 {
    let date = item.user_data.as_ref().and_then(|u| u.last_played_date.as_deref());
    date.and_then(|d| gtk::glib::DateTime::from_iso8601(d, Some(&gtk::glib::TimeZone::utc())).ok()).map_or(0, |d| d.to_unix() * 1000)
}

/// The server says it was watched after the place that waits here. (Its clock and the phone's may differ a little: a
/// minute doesn't count.)
fn newer_there(there: i64, here: i64) -> bool {
    there > here + 60_000
}

/// Marked as watched (or not) by hand, on the server too: the download says the same, and an older place that waits
/// doesn't go over it. `id`: an item, or a whole season or series.
pub fn marked(id: &str, played: bool) {
    let Some(account) = accounts::active().map(|s| s.account.key()) else { return };
    ensure();
    with(|s| {
        let at = now_ms();
        let mut done = vec![];
        for e in s.entries.iter_mut().filter(|e| e.account_key == account) {
            let mut item = e.item();
            if is_part_of(&item, id) {
                mark(&mut item, played, at);
                e.item_json = serde_json::to_string(&item).unwrap_or_default();
                done.push(e.item_id.clone());
            }
        }
        if !done.is_empty() {
            save_index(s);
        }
        // (Its download may be gone while what was heard still waits.)
        done.extend(s.pending.iter().filter(|p| p.account_key == account && Item::same_id(&p.item_id, id)).map(|p| p.item_id.clone()));
        for item_id in done {
            let p = PendingProgress { account_key: account.clone(), item_id, position_ticks: 0, runtime_ticks: None, at, heard: false };
            if place_arrived(&mut s.pending, &mut s.arrived, &p, true) {
                save_progress(s);
            }
        }
    });
}

fn is_part_of(item: &Item, id: &str) -> bool {
    Item::same_id(&item.id, id) || [&item.series_id, &item.season_id].into_iter().flatten().any(|x| Item::same_id(x, id))
}

fn mark(item: &mut Item, played: bool, at: i64) {
    let u = item.user_data.get_or_insert_with(Default::default);
    u.played = played;
    u.playback_position_ticks = 0;
    u.last_played_date = Some(iso(at));
}

/// Gives `item` the place `p`, unless it was watched after that. True: it has it now.
fn set_place(item: &mut Item, p: &PendingProgress) -> bool {
    if watched_at(item) > p.at {
        return false;
    }
    // (Hardly begun: from the start.)
    let (position, played) = plan::progress_update(p).unwrap_or((0, false));
    let u = item.user_data.get_or_insert_with(Default::default);
    u.playback_position_ticks = position;
    u.played |= played;
    u.last_played_date = Some(iso(p.at));
    true
}

/// `item` as the server (or the download) has it, with the place of `account` that still waits to be sent if that is
/// newer.
pub fn with_kept_place(item: &Item, account: &str) -> Item {
    let mut item = item.clone();
    let kept = with(|s| s.pending.iter().find(|p| p.account_key == account && Item::same_id(&p.item_id, &item.id)).cloned());
    if let Some(p) = kept {
        if !set_place(&mut item, &p) && p.heard {
            // Played again since: it still was heard.
            item.user_data.get_or_insert_with(Default::default).played = true;
        }
    }
    item
}

fn iso(at_ms: i64) -> String {
    gtk::glib::DateTime::from_unix_utc(at_ms / 1000).ok().and_then(|d| d.format_iso8601().ok()).map(|s| s.to_string()).unwrap_or_default()
}

/// The server got this place.
pub fn arrived(p: &PendingProgress) {
    with(|s| {
        if place_arrived(&mut s.pending, &mut s.arrived, p, false) {
            save_progress(s);
        }
    });
}

/// Forgets the offline positions of a signed-out account.
pub fn forget_progress(account_key: &str) {
    with(|s| {
        s.pending.retain(|p| p.account_key != account_key);
        save_progress(s);
    });
}

/// Queues an item, or every playable child of a season, series or album (with `next_unwatched` > 0,
/// a series or season only gets its next that many unwatched episodes). Quality from Settings.
/// Returns how many were queued. Runs on Tokio.
pub async fn download_item_with(client: Client, account_key: String, item: Item, next_unwatched: usize) -> anyhow::Result<usize> {
    let p = prefs::read_fresh();
    let targets: Vec<Item> = if !item.is_folder {
        vec![item.clone()]
    } else if next_unwatched > 0 && matches!(item.kind(), "Series" | "Season") {
        let series = if item.kind() == "Series" { item.id.clone() } else { item.series_id.clone().or(item.parent_id.clone()).unwrap_or_default() };
        let eps = client.episodes(&series, if item.kind() == "Season" { Some(&item.id) } else { None }).await?;
        plan::next_unwatched(&eps, next_unwatched)
    } else {
        let q = crate::api::library::ItemQuery {
            parent_id: Some(item.id.clone()),
            recursive: true,
            include_item_types: ["Episode", "Movie", "Audio", "Video", "MusicVideo"].iter().map(|s| s.to_string()).collect(),
            sort_by: ["ParentIndexNumber", "IndexNumber", "SortName"].iter().map(|s| s.to_string()).collect(),
            fields: ["MediaSources", "Path", "PrimaryImageAspectRatio", "Overview"].iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        client.items(&q, 0, 1000).await?.items
    };
    let mut n = 0;
    for t in targets {
        if find(&t.id).is_some_and(|e| e.status == Status::Done) {
            continue;
        }
        // An item from a list may lack its media sources (container, size, subtitles): ask for it in full.
        let full = if t.media_sources.is_empty() { client.item(&t.id).await.unwrap_or(t) } else { t };
        enqueue(&full, &account_key, plan::bitrate_for(&full, p.download_video_mbps, p.download_music_kbps));
        n += 1;
    }
    Ok(n)
}

// ---------------------------------------------------------------- the worker

fn client_for_key(key: &str) -> Option<Client> {
    if let Some(c) = with(|s| s.clients.get(key).cloned()) {
        return Some(c);
    }
    let acc = accounts::list().into_iter().find(|a| a.key() == key)?;
    let c = accounts::client_for(&acc)?;
    with(|s| s.clients.insert(key.to_string(), c.clone()));
    Some(c)
}

fn set(item_id: &str, persist: bool, f: impl FnOnce(&mut Entry)) {
    with(|s| {
        if let Some(e) = s.entries.iter_mut().find(|e| e.item_id == item_id) {
            f(e);
            if persist {
                save_index(s);
            }
        }
    });
}

fn fail(e: &Entry, msg: String) {
    set(&e.item_id, true, |x| {
        x.status = Status::Failed;
        x.error = Some(msg.clone());
    });
    emit(Event::Failed(e.name.clone(), msg));
}

async fn worker() {
    let notify = WAKE.get_or_init(tokio::sync::Notify::new);
    let mut was_busy = false;
    loop {
        // The lists couldn't be read because the keyring didn't answer: read again, not taken for empty.
        while with(|s| s.index.silent || s.progress.silent) {
            tokio::time::sleep(Duration::from_secs(3)).await;
            reload().await;
            emit(Event::Changed);
        }
        let unsaved = tokio::task::spawn_blocking(save_again).await.unwrap_or(false);
        // Offline positions first: they're small.
        flush_progress().await;
        let next = with(|s| {
            if !s.loaded || s.index.unreadable {
                return None;
            }
            let now = Instant::now();
            let mut q: Vec<&Entry> = s.entries.iter().filter(|e| e.status == Status::Queued && s.attempts.get(&e.item_id).is_none_or(|(_, at)| *at <= now)).collect();
            q.sort_by_key(|e| e.added_at);
            q.first().map(|e| (*e).clone())
        });
        let any_queued = busy_now();
        if let Some(entry) = next {
            was_busy = true;
            let wifi_only = prefs::read_fresh().download_wifi_only;
            let net = tokio::task::spawn_blocking(network::state).await.unwrap_or(Net::Unmetered);
            let blocked = net == Net::Offline || (wifi_only && net == Net::Metered);
            if !blocked {
                if !accounts::list().iter().any(|a| a.key() == entry.account_key) {
                    fail(&entry, t("Account was signed out").into());
                    continue;
                }
                match client_for_key(&entry.account_key) {
                    // JellyCtrl restarted with the app lock on: the sign-in stays sealed until you unlock.
                    None if lock::enabled() && !lock::is_open() => {}
                    // The keyring doesn't answer: later.
                    None if accounts::silent() => {}
                    None => {
                        fail(&entry, t("Account token unavailable").into());
                        continue;
                    }
                    Some(client) => {
                        run_one(entry, client).await;
                        continue;
                    }
                }
            }
        } else if was_busy && !any_queued {
            was_busy = false;
            // Nothing left: let go of the sign-ins the queue held.
            with(|s| s.clients.clear());
            emit(Event::Idle);
        }
        let _ = tokio::time::timeout(Duration::from_secs(if any_queued || unsaved { 20 } else { 120 }), notify.notified()).await;
    }
}

async fn run_one(entry: Entry, client: Client) {
    let id = entry.item_id.clone();
    set(&id, true, |e| {
        e.status = Status::Running;
        e.error = None;
    });
    emit(Event::Changed);
    let (e2, c2) = (entry.clone(), client.clone());
    let task = tokio::spawn(async move { download(&e2, &c2).await });
    with(|s| s.current = Some((id.clone(), task.abort_handle())));
    let r = task.await;
    with(|s| s.current = None);
    match r {
        // Stopped on purpose (cancel / delete): the entry is already gone.
        Err(_) => {}
        Ok(Ok(())) => {
            with(|s| s.attempts.remove(&id));
            emit(Event::Finished(entry.name.clone()));
        }
        Ok(Err(Outcome::Fail(msg))) => fail(&entry, msg),
        Ok(Err(Outcome::Retry(msg))) => {
            let tries = with(|s| {
                let a = s.attempts.entry(id.clone()).or_insert((0, Instant::now()));
                a.0 += 1;
                a.1 = Instant::now() + Duration::from_secs(15 * (1u64 << a.0.min(5)));
                a.0
            });
            if tries >= MAX_ATTEMPTS {
                fail(&entry, msg);
            } else {
                set(&id, true, |e| {
                    e.status = Status::Queued;
                    e.error = Some(msg.clone());
                });
            }
        }
    }
    emit(Event::Changed);
}

enum Outcome {
    Fail(String),
    Retry(String),
}

async fn download(entry: &Entry, client: &Client) -> Result<(), Outcome> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    let id = &entry.item_id;
    let item = entry.item();
    let _ = std::fs::create_dir_all(dir());
    // Poster, best effort.
    if let Some(p) = entry.poster_file.as_deref().and_then(safe_file) {
        if !p.exists() {
            let url = client.primary_image(&item, 500).unwrap_or_else(|| client.image_url(id, "Primary", None, Some(500), None));
            if let Ok(b) = client.get_bytes(&url).await {
                let _ = std::fs::write(&p, b);
            }
        }
    }
    let target = safe_file(&entry.file_name).ok_or_else(|| Outcome::Fail(t("Invalid file name").into()))?;
    let base = entry.file_name.rsplit_once('.').map(|(a, _)| a.to_string()).unwrap_or_else(|| entry.file_name.clone());
    let part = safe_file(&format!("{base}.{}.part", plan::part_tag(entry.bitrate))).ok_or_else(|| Outcome::Fail(t("Invalid file name").into()))?;
    delete_parts(entry, Some(&part));
    let converted = entry.converted();
    // A conversion is made on the fly, so it can't continue mid-file.
    if converted {
        let _ = std::fs::remove_file(&part);
    }
    let session = uuid::Uuid::new_v4().simple().to_string();
    let p = prefs::read_fresh();
    let limit = p.download_limit_gb as i64 * GIB;
    let others: i64 = with(|s| s.entries.iter().filter(|e| e.item_id != *id && e.status == Status::Done).map(|e| e.total_bytes).sum());
    let expected = plan::expected_bytes(&item, entry.bitrate);
    let limit_gb = p.download_limit_gb;
    let limit_msg = move || f("Not enough room: downloads may use {a0} (Settings > Downloads)", &[("a0", &f("{a0} GB", &[("a0", &limit_gb)]))]);
    if plan::exceeds_limit(others, expected, limit) {
        return Err(Outcome::Fail(limit_msg()));
    }
    let result = async {
        let existing = std::fs::metadata(&part).map(|m| m.len() as i64).unwrap_or(0);
        let url = plan::media_url(client, &item, entry.bitrate, &session);
        let mut req = client.authorize(crate::api::http().get(&url), &url, false).map_err(|e| Outcome::Fail(crate::ui::util::humanize(&e)))?;
        if existing > 0 {
            req = req.header("Range", format!("bytes={existing}-"));
        }
        let resp = client.sent(req).await.map_err(|e| {
            let said = crate::ui::util::humanize(&e);
            if crate::ui::util::is_unauthorized(&e) { Outcome::Fail(said) } else { Outcome::Retry(said) }
        })?;
        let code = resp.status().as_u16();
        let resumed = match answer(code, existing) {
            Answer::Resume => true,
            Answer::FromStart => false,
            Answer::StartOver => {
                // The part can't be continued (it is whole already, or the file changed): from the start.
                let _ = std::fs::remove_file(&part);
                return Err(Outcome::Retry(f("Server returned {a0}", &[("a0", &code)])));
            }
            Answer::Later => return Err(Outcome::Retry(f("Server returned {a0}", &[("a0", &code)]))),
            Answer::Refused => return Err(Outcome::Fail(f("Server returned {a0}", &[("a0", &code)]))),
        };
        let start = if resumed { existing } else { 0 };
        // Conversions have no known length: estimated from the bitrate.
        let total = resp.content_length().map(|l| l as i64 + start).filter(|l| *l > 0).unwrap_or(expected);
        set(id, true, |e| {
            e.total_bytes = total;
            e.downloaded_bytes = start;
        });
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(&part)
            .await
            .map_err(|_| Outcome::Fail(t("Could not save file").into()))?;
        let mut written = start;
        let mut last = Instant::now() - Duration::from_secs(5);
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    let _ = file.flush().await;
                    let w = written;
                    set(id, true, |e| e.downloaded_bytes = w);
                    return Err(Outcome::Retry(crate::ui::util::humanize(&e.into())));
                }
            };
            file.write_all(&chunk).await.map_err(|_| Outcome::Fail(t("Could not save file").into()))?;
            written += chunk.len() as i64;
            if limit > 0 && others + written > limit {
                drop(file);
                let _ = std::fs::remove_file(&part);
                return Err(Outcome::Fail(limit_msg()));
            }
            if last.elapsed() > Duration::from_secs(1) {
                last = Instant::now();
                let w = written;
                set(id, false, |e| {
                    e.downloaded_bytes = w;
                    e.total_bytes = e.total_bytes.max(w);
                });
                let tot = total.max(w);
                emit(Event::Progress(entry.name.clone(), if tot > 0 { (w as f64 / tot as f64).min(0.99) } else { 0.0 }, w, tot));
                emit(Event::Changed);
            }
        }
        file.flush().await.map_err(|_| Outcome::Fail(t("Could not save file").into()))?;
        drop(file);
        let _ = std::fs::remove_file(&target);
        std::fs::rename(&part, &target).map_err(|_| Outcome::Fail(t("Could not save file").into()))?;
        let subs = if plan::is_audio(&item) { vec![] } else { save_subtitles(client, &item, &base, converted).await };
        let size = std::fs::metadata(&target).map(|m| m.len() as i64).unwrap_or(written);
        set(id, true, |e| {
            e.status = Status::Done;
            e.downloaded_bytes = size;
            e.total_bytes = size;
            e.subtitles = subs;
            e.error = None;
        });
        Ok(())
    }
    .await;
    if converted {
        // The server stops converting as soon as the download ends.
        client.stop_encoding(&session).await;
    }
    result
}

/// Saves the text subtitles that go with a video (best effort: one that fails is skipped).
async fn save_subtitles(client: &Client, item: &Item, base: &str, converted: bool) -> Vec<DownloadedSub> {
    let Some(source) = item.media_sources.first() else { return vec![] };
    let source_id = source.id.clone().unwrap_or_else(|| item.id.clone());
    let mut out = vec![];
    for s in plan::subtitles_to_fetch(Some(source), converted) {
        let Some(format) = plan::subtitle_format(s.codec.as_deref()) else { continue };
        let name = format!("{base}.sub{}.{format}", s.index);
        let Some(file) = safe_file(&name) else { continue };
        let Ok(bytes) = client.get_bytes(&plan::subtitle_url(client, &item.id, &source_id, s.index, format)).await else { continue };
        if bytes.len() > plan::MAX_SUBTITLE_BYTES || std::fs::write(&file, bytes).is_err() {
            continue;
        }
        out.push(DownloadedSub {
            index: s.index,
            codec: format.into(),
            language: s.language.clone(),
            title: s.display_title.clone().or(s.title.clone()),
            file_name: name,
            is_default: s.is_default,
            is_forced: s.is_forced,
        });
    }
    out
}

/// The server says no to a place for good: the item is gone, or this account can't change it. (Not a web page: that
/// comes from something in between, and the place waits until Jellyfin itself answers.)
fn says_no(e: &crate::api::ApiError) -> bool {
    !e.page && matches!(e.status, 400 | 403 | 404)
}

/// Sends one of them. True when nothing is left to do for it; false when it waits.
async fn send_place(client: &crate::api::Client, p: &PendingProgress) -> bool {
    let no = |e: &anyhow::Error| e.downcast_ref::<crate::api::ApiError>().is_some_and(says_no);
    let Some((pos, played)) = plan::progress_update(p) else { return true };
    let there = match client.item(&p.item_id).await {
        Ok(item) => watched_at(&item),
        // (Without an answer it isn't known whether there is something newer.)
        Err(e) => return no(&e),
    };
    // Watched later on another device: that place stays.
    if !p.heard && newer_there(there, p.at) {
        return true;
    }
    // A song that was played again since: when that was stays as the server has it.
    let at = iso(if p.heard { p.at.max(there) } else { p.at });
    let mut body = json!({"PlaybackPositionTicks": pos, "LastPlayedDate": at});
    if played {
        body["Played"] = json!(true);
    }
    let uid = client.user_id.clone().unwrap_or_default();
    match client.post_unit(&format!("UserItems/{}/UserData", p.item_id), &Q::new().s("userId", uid), Some(&body)).await {
        Ok(()) => true,
        Err(e) => no(&e),
    }
}

/// Sends the positions of downloads watched offline, for every account whose sign-in can be read.
async fn flush_progress() {
    let pending = with(|s| if s.progress.unreadable { vec![] } else { s.pending.clone() });
    if pending.is_empty() {
        return;
    }
    let list = accounts::list();
    for p in pending {
        // (Something newer came by meanwhile.)
        if with(|s| known(&s.arrived, &p)) {
            continue;
        }
        let sent = match list.iter().find(|a| a.key() == p.account_key) {
            // Signed out: nothing more to do. (Unless the list of accounts was damaged: it may be missing from it.)
            None => crate::intact::complete(&accounts::path()),
            Some(acc) => {
                // The app lock keeps the sign-in sealed until you unlock: try again later.
                let Some(client) = accounts::client_for(acc) else { continue };
                send_place(&client, &p).await
            }
        };
        if sent {
            arrived(&p);
        }
    }
}

/// What the server's answer to a download request means, with `existing` bytes of it here already.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Answer {
    /// 206: the rest follows; append to the part.
    Resume,
    /// The whole file follows (also when the server ignored our Range): write from the start.
    FromStart,
    /// 416 to a Range request: the part is no use; remove it and ask again for the whole file.
    StartOver,
    /// Busy or broken for now (5xx, 429): try again after a wait.
    Later,
    /// Anything else (not found, not allowed): this download fails.
    Refused,
}

fn answer(code: u16, existing: i64) -> Answer {
    match code {
        206 if existing > 0 => Answer::Resume,
        200..=299 => Answer::FromStart,
        416 if existing > 0 => Answer::StartOver,
        429 | 500..=599 => Answer::Later,
        _ => Answer::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(s: i32, e: i32, played: bool) -> Item {
        Item {
            id: format!("{s}-{e}"),
            kind: Some("Episode".into()),
            parent_index_number: Some(s),
            index_number: Some(e),
            user_data: Some(crate::api::models::UserItemData { played, ..Default::default() }),
            ..Default::default()
        }
    }

    /// Continuing a download after it was cut off.
    #[test]
    fn resume_answers() {
        // Nothing here yet: the whole file.
        assert_eq!(answer(200, 0), Answer::FromStart);
        // Half of it here: the server sends the rest, or ignores the Range and sends it all.
        assert_eq!(answer(206, 5_000), Answer::Resume);
        assert_eq!(answer(200, 5_000), Answer::FromStart);
        // A 206 nobody asked for is the whole file as far as we go.
        assert_eq!(answer(206, 0), Answer::FromStart);
        // The part is as long as the file (cut off just before the rename) or the file changed.
        assert_eq!(answer(416, 5_000), Answer::StartOver);
        assert_eq!(answer(416, 0), Answer::Refused);
        // Wait and try again, or give up.
        for c in [429, 500, 502, 503] {
            assert_eq!(answer(c, 0), Answer::Later);
        }
        for c in [401, 403, 404, 302] {
            assert_eq!(answer(c, 5_000), Answer::Refused);
        }
    }

    fn at(account: &str, item: &str, at: i64) -> PendingProgress {
        PendingProgress { account_key: account.into(), item_id: item.into(), position_ticks: at, runtime_ticks: None, at, heard: false }
    }

    #[test]
    fn what_was_queued_before_the_list_was_read_joins_it() {
        let d = std::env::temp_dir().join(format!("jellyctrl-late-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let e = |id: &str| Entry { item_id: id.into(), status: Status::Queued, ..Default::default() };
        let (index, progress) = (d.join("index.json"), d.join("offline-progress.json"));
        std::fs::write(&index, serde_json::to_vec(&vec![e("a"), e("b"), e("c")]).unwrap()).unwrap();
        std::fs::write(&progress, serde_json::to_vec(&vec![at("me", "a", 1)]).unwrap()).unwrap();
        let fresh = || State { entries: vec![], loaded: false, index: Sealed::new(index.clone()), pending: vec![], arrived: HashMap::new(), progress: Sealed::new(progress.clone()), current: None, clients: HashMap::new(), attempts: HashMap::new() };
        let mut s = fresh();
        // The keyring's question is still up.
        s.entries.push(e("new"));
        s.pending.push(at("me", "new", 5));
        let before = (std::fs::read(&index).unwrap(), std::fs::read(&progress).unwrap());
        save_index(&s);
        save_progress(&s);
        assert!(before == (std::fs::read(&index).unwrap(), std::fs::read(&progress).unwrap()));
        load(&mut s, &Ok(None));
        let ids = |s: &State| s.entries.iter().map(|e| e.item_id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&s), ["a", "b", "c", "new"]);
        assert_eq!(s.pending.len(), 2);
        assert!(s.index.unsaved() && s.progress.unsaved());
        // Read again for the other file's sake: nothing comes back that was deleted meanwhile, nothing goes.
        s.entries.retain(|e| e.item_id != "a");
        load(&mut s, &Ok(None));
        assert_eq!(ids(&s), ["b", "c", "new"]);
        // Removed again before the answer: it isn't there after it.
        let mut s = fresh();
        s.entries.push(e("new"));
        s.entries.retain(|e| e.item_id != "new");
        load(&mut s, &Ok(None));
        assert_eq!(ids(&s), ["a", "b", "c"]);
        // The answer came first.
        s.entries.push(e("new"));
        assert_eq!(ids(&s), ["a", "b", "c", "new"]);
        // Sealed, and the keyring doesn't answer: it stays for when it does.
        std::fs::write(&index, b"JCSEALED1\nxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx").unwrap();
        let mut s = fresh();
        s.entries.push(e("new"));
        load(&mut s, &Err(()));
        assert!(s.index.unreadable && ids(&s) == ["new"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_proxys_page_drops_nothing() {
        let e = |status, page| crate::api::ApiError { status, message: String::new(), page };
        for status in [400, 401, 403, 404] {
            assert!(!says_no(&e(status, true)));
        }
        for status in [400, 403, 404] {
            assert!(says_no(&e(status, false)));
        }
        // Its sign-in is refused, or it's busy: sent later.
        assert!(!says_no(&e(401, false)) && !says_no(&e(503, false)));
    }

    /// The item can't be read, though the place would be taken: nothing is sent, and it waits.
    #[tokio::test]
    async fn without_the_servers_own_place_nothing_goes_over_it() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let (item, asked) = (std::sync::Arc::new(Mutex::new(("503 Busy", ""))), std::sync::Arc::new(Mutex::new(vec![])));
        let (said, log) = (item.clone(), asked.clone());
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut b = [0u8; 4096];
                let n = c.read(&mut b).unwrap_or(0);
                let method = String::from_utf8_lossy(&b[..n]).split(' ').next().unwrap_or("").to_string();
                let (head, body) = if method == "GET" { *said.lock().unwrap() } else { ("204 No Content", "") };
                log.lock().unwrap().push(method);
                let _ = write!(c, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        crate::api::approve_cleartext(&base);
        let client = crate::api::Client::new(&base, Some("token".into()), Some("user".into()), "device");
        let place = PendingProgress { position_ticks: 500, runtime_ticks: Some(1000), ..at("a", "film", 1_700_000_000_000) };
        assert!(!send_place(&client, &place).await);
        assert_eq!(*asked.lock().unwrap(), ["GET"]);
        // Watched later on another device: that place stays, and this one is done with.
        *item.lock().unwrap() = ("200 OK", r#"{"Id":"film","UserData":{"LastPlayedDate":"2025-01-01T00:00:00Z"}}"#);
        assert!(send_place(&client, &place).await);
        assert_eq!(*asked.lock().unwrap(), ["GET", "GET"]);
        // Watched before: this one goes there.
        *item.lock().unwrap() = ("200 OK", r#"{"Id":"film","UserData":{"LastPlayedDate":"2020-01-01T00:00:00Z"}}"#);
        assert!(send_place(&client, &place).await);
        assert_eq!(*asked.lock().unwrap(), ["GET", "GET", "GET", "POST"]);
        // The item is gone.
        *item.lock().unwrap() = ("404 Not Found", "");
        assert!(send_place(&client, &place).await);
    }

    fn places(p: &[PendingProgress]) -> Vec<i64> {
        p.iter().map(|p| p.at).collect()
    }

    /// "How far" (made at 10) gets no answer and "stopped" (made at 40) arrives.
    #[test]
    fn an_older_place_is_never_kept_over_a_newer_one_that_arrived() {
        let (early, late) = (at("a", "film", 10), at("a", "film", 40));
        // Given up before "stopped" arrives.
        let (mut wait, mut there) = (vec![], Arrived::new());
        assert!(put_place(&mut wait, &there, early.clone()));
        assert!(place_arrived(&mut wait, &mut there, &late, false));
        assert!(wait.is_empty());
        // Given up only after it.
        let (mut wait, mut there) = (vec![], Arrived::new());
        assert!(!place_arrived(&mut wait, &mut there, &late, false));
        assert!(!put_place(&mut wait, &there, early.clone()));
        assert!(wait.is_empty());
        // And what is watched after that waits again.
        assert!(put_place(&mut wait, &there, at("a", "film", 50)));
        // An older one that arrives late takes nothing newer away, and doesn't count over it.
        assert!(!place_arrived(&mut wait, &mut there, &early, false));
        assert_eq!((places(&wait), there.len(), there.values().next()), (vec![50], 1, Some(&40)));
    }

    #[test]
    fn of_two_places_that_fail_the_later_one_waits_in_either_order() {
        for order in [[10, 40], [40, 10]] {
            let mut wait = vec![];
            for t in order {
                put_place(&mut wait, &Arrived::new(), at("a", "film", t));
            }
            assert_eq!(places(&wait), [40]);
        }
    }

    #[test]
    fn a_song_heard_to_its_end_holds_when_it_is_played_again() {
        let heard = |t| PendingProgress { heard: true, ..at("a", "song", t) };
        let (mut wait, mut there) = (vec![], Arrived::new());
        assert!(put_place(&mut wait, &there, at("a", "song", 5)));
        assert!(put_place(&mut wait, &there, heard(10)));
        // Played again, without a connection and with one.
        assert!(!put_place(&mut wait, &there, at("a", "song", 40)));
        assert!(!place_arrived(&mut wait, &mut there, &at("a", "song", 50), false));
        assert_eq!((places(&wait), wait[0].heard), (vec![10], true));
        // Heard again: the later one waits. On the server: neither does.
        assert!(put_place(&mut wait, &there, heard(60)));
        assert_eq!(places(&wait), [60]);
        assert!(place_arrived(&mut wait, &mut there, &heard(60), false));
        assert!(wait.is_empty() && !put_place(&mut wait, &there, heard(10)));
        // One that waited behind a place that arrived in between still counts.
        let (mut wait, mut there) = (vec![], Arrived::new());
        place_arrived(&mut wait, &mut there, &at("a", "song", 50), false);
        assert!(put_place(&mut wait, &there, heard(10)));
        // Marked by hand goes over it, and what is heard after that counts again.
        assert!(place_arrived(&mut wait, &mut there, &at("a", "song", 70), true));
        assert!(wait.is_empty() && !put_place(&mut wait, &there, heard(65)) && put_place(&mut wait, &there, heard(80)));
    }

    #[test]
    fn heard_is_kept_in_the_file_and_old_files_go_on() {
        let old: PendingProgress = serde_json::from_str(r#"{"accountKey":"a","itemId":"i","positionTicks":1,"at":2}"#).unwrap();
        assert!(!old.heard && !serde_json::to_string(&old).unwrap().contains("heard"));
        let new = PendingProgress { heard: true, ..old };
        assert_eq!(serde_json::from_str::<PendingProgress>(&serde_json::to_string(&new).unwrap()).unwrap(), new);
    }

    #[test]
    fn a_place_that_arrives_is_about_that_item_and_account_only() {
        let (mut wait, mut there) = (vec![], Arrived::new());
        for p in [at("a", "film", 10), at("a", "other", 20), at("b", "film", 30)] {
            put_place(&mut wait, &there, p);
        }
        assert!(place_arrived(&mut wait, &mut there, &at("a", "film", 10), false));
        assert_eq!(places(&wait), [20, 30]);
    }

    #[test]
    fn paused_here_and_watched_elsewhere_meanwhile_the_other_place_stays() {
        const HOUR: i64 = 3_600_000;
        let mut m = Moved::default();
        assert_eq!(m.see("film", true, 590_000, 20 * HOUR - 10_000), 20 * HOUR - 10_000);
        // Paused at 20:00, stopped at 22:00.
        assert_eq!(m.see("film", false, 600_000, 20 * HOUR), 20 * HOUR);
        let at = m.see("film", false, 600_000, 22 * HOUR);
        assert_eq!(at, 20 * HOUR);
        assert!(newer_there(21 * HOUR, at));
        // A jump while paused is a new place, going on as well, and so is another film.
        assert_eq!(m.see("film", false, 900_000, 23 * HOUR), 23 * HOUR);
        assert_eq!(m.see("film", true, 900_000, 24 * HOUR), 24 * HOUR);
        assert_eq!(m.see("other", false, 900_000, 25 * HOUR), 25 * HOUR);
    }

    #[test]
    fn the_place_while_playing_is_written_once_a_minute() {
        let mut last = None;
        let due: Vec<bool> = [("a", 0), ("a", 10_000), ("a", 60_000), ("a", 70_000), ("b", 80_000), ("b", 139_999), ("b", 140_000)].map(|(i, t)| minute_over(&mut last, i, t)).to_vec();
        assert_eq!(due, [false, false, true, false, false, false, true]);
    }

    #[test]
    fn marked_by_hand_is_newer_than_an_older_place() {
        let mut i = Item { id: "ab-cd".into(), series_id: Some("s1".into()), season_id: Some("t1".into()), ..Default::default() };
        assert!(is_part_of(&i, "abcd") && is_part_of(&i, "s1") && is_part_of(&i, "t1") && !is_part_of(&i, "s2"));
        mark(&mut i, true, 50_000);
        assert!(i.played() && i.position_ticks() == 0);
        assert!(!set_place(&mut i, &at("a", "abcd", 40_000)));
        mark(&mut i, false, 60_000);
        assert!(!i.played());
        assert!(!newer_there(60_000, 50_000) && newer_there(200_000, 50_000) && !newer_there(0, 50_000));
    }

    #[test]
    fn a_download_goes_on_at_the_newest_place() {
        let film = |date: Option<&str>| Item {
            user_data: Some(crate::api::models::UserItemData { playback_position_ticks: 200, last_played_date: date.map(Into::into), ..Default::default() }),
            ..Default::default()
        };
        // 2026-01-02T00:00:00Z
        let p = |position_ticks| PendingProgress { position_ticks, runtime_ticks: Some(1000), ..at("a", "film", 1_767_312_000_000) };
        let after = |mut i: Item, p: &PendingProgress| (set_place(&mut i, p), i.position_ticks(), i.played());
        // As Jellyfin writes its dates.
        assert_eq!(after(film(Some("2026-01-01T23:59:00.1234567Z")), &p(400)), (true, 400, false));
        assert_eq!(after(film(None), &p(400)), (true, 400, false));
        assert_eq!(after(film(Some("2026-01-02T00:01:00.1234567Z")), &p(400)), (false, 200, false));
        // Watched, or hardly begun: from the start.
        assert_eq!(after(film(None), &p(950)), (true, 0, true));
        assert_eq!(after(film(None), &p(20)), (true, 0, false));
        // Kept with the download, an older one doesn't come over it.
        let mut i = film(None);
        assert!(set_place(&mut i, &p(400)));
        let mut i: Item = serde_json::from_str(&serde_json::to_string(&i).unwrap()).unwrap();
        assert!(!set_place(&mut i, &PendingProgress { at: 1_767_311_000_000, ..p(300) }));
        assert_eq!(i.position_ticks(), 400);
    }

    #[test]
    fn next_unwatched_after_last_watched() {
        let eps = vec![ep(1, 1, true), ep(1, 2, false), ep(1, 3, true), ep(1, 4, false), ep(2, 1, false), ep(0, 1, false)];
        let ids: Vec<String> = plan::next_unwatched(&eps, 2).into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["1-4", "2-1"]);
    }

    #[test]
    fn progress_rules() {
        let p = |pos| PendingProgress { account_key: "a".into(), item_id: "i".into(), position_ticks: pos, runtime_ticks: Some(1000), at: 0, heard: false };
        assert_eq!(plan::progress_update(&p(10)), None);
        assert_eq!(plan::progress_update(&p(500)), Some((500, false)));
        assert_eq!(plan::progress_update(&p(950)), Some((0, true)));
    }

    #[test]
    fn only_files_without_a_download_are_strays() {
        let (a, b) = (local_base_name("a"), local_base_name("b"));
        let old = "0123456789abcdef0123456789abcdef";
        let e = Entry { item_id: "a".into(), file_name: format!("{a}.mkv"), poster_file: Some(format!("{old}.jpg")), ..Default::default() };
        let l = [e];
        for n in [format!("{a}.mkv"), format!("{a}.1500k.part"), format!("{a}.sub2.srt"), format!("{old}.jpg"), "index.json".into(), "index.json.unreadable-20261225-125000".into(), "holiday.mkv".into(), "noname".into()] {
            assert!(!not_listed(&l, &n), "{n}");
        }
        assert!(not_listed(&l, &format!("{b}.mkv")) && not_listed(&l, &format!("{b}.sub1.srt")));
        assert!(not_listed(&[], &format!("{a}.mkv")));
    }

    #[test]
    fn safe_names() {
        assert!(safe_file("../x").is_none());
        assert!(safe_file("abc.mkv").is_some());
        assert_eq!(local_base_name("x").len(), 32);
    }

    #[test]
    fn entry_json_matches_android() {
        let e = Entry { item_id: "i".into(), status: Status::Done, ..Default::default() };
        let j = serde_json::to_string(&e).unwrap();
        assert!(j.contains("\"itemId\":\"i\"") && j.contains("\"status\":\"DONE\""));
    }
}
