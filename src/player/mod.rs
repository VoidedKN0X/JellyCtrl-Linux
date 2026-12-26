// SPDX-License-Identifier: GPL-3.0-only
//! The video player (PlayerActivity.kt, PlayerViewModel.kt): what plays, the queue, resolving
//! streams (direct play first, the server converting when that fails), skip intro/credits, up next,
//! chapters, the sleep timer, track and subtitle choices, progress reports, downloads played
//! offline and SyncPlay. The screen is in screen.rs, the GStreamer engine in engine.rs.

mod ass;
mod bar;
pub mod brightness;
pub mod diag;
pub mod engine;
mod hwgate;
pub mod net;
pub mod profiles;
pub mod proxy;
pub mod resolver;
pub mod screen;
pub mod subsearch;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use crate::api::Client;
use crate::api::library::ItemQuery;
use crate::api::models::{ChapterInfo, Item, MediaSegment, MediaStream, TrickplayInfo, ms_to_ticks, ticks_to_ms};
use crate::api::playback::ProgressReport;
use crate::data::reports::{self, Report};
use crate::data::{accounts, downloads, prefs, syncplay};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::util::{Message, humanize};
use crate::ui::window::Window;
use engine::{Engine, EngineState, LoadRequest};
use resolver::{ExternalSub, Resolved, SubSelection};

/// "Nothing plays after this video" for the sleep timer.
pub const SLEEP_AT_END: i32 = -1;
/// Subtitle timing can move at most this far either way.
pub const MAX_SUBTITLE_DELAY_MS: i64 = 60_000;
const MAX_SYNC_QUEUE: usize = 50;
const SYNC_TOLERANCE_MS: i64 = 400;
const SYNC_STALL_MS: i64 = 1_500;
/// So long after "stopped" Home and the item's page ask the server again.
const PAGES_ASK: std::time::Duration = std::time::Duration::from_millis(800);

/// What to play (PlayerArgs).
#[derive(Clone, Debug, Default)]
pub struct Args {
    pub item_id: Option<String>,
    pub start_ms: Option<i64>,
    pub media_source_id: Option<String>,
    pub audio_index: Option<i32>,
    pub subtitle_index: Option<i32>,
    pub container_id: Option<String>,
    pub shuffle: bool,
    pub queue: Option<Vec<String>>,
    pub queue_index: usize,
    /// Opened because the SyncPlay group started something.
    pub sync: bool,
}

/// How video is fitted to the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ResizeMode {
    Fit,
    Zoom,
    Fill,
}

fn now_ms() -> i64 {
    gtk::glib::monotonic_time() / 1000
}

fn wall_ms() -> i64 {
    gtk::glib::real_time() / 1000
}

pub struct Player {
    pub win: Window,
    engine: RefCell<Rc<Engine>>,
    pub item: RefCell<Option<Item>>,
    pub playback: RefCell<Option<Resolved>>,
    pub loading: Cell<bool>,
    pub error: RefCell<Option<String>>,
    pub active_segment: RefCell<Option<MediaSegment>>,
    pub next_item: RefCell<Option<Item>>,
    pub show_up_next: Cell<bool>,
    pub trickplay: RefCell<Option<TrickplayInfo>>,
    pub resize: Cell<ResizeMode>,
    pub max_bitrate_override: Cell<Option<i64>>,
    pub finished: Cell<bool>,
    pub notice: RefCell<Option<String>>,
    pub sleep_at: Cell<Option<i64>>,
    pub sleep_at_end: Cell<bool>,
    pub sleep_paused: Cell<bool>,
    pub subtitle_delay_ms: Cell<i64>,
    queue: RefCell<Vec<String>>,
    queue_index: Cell<usize>,
    segments: RefCell<Vec<MediaSegment>>,
    skipped: RefCell<HashSet<String>>,
    tried_fallback: Cell<bool>,
    reported_start: Cell<bool>,
    load_gen: Cell<u64>,
    up_next_dismissed: Cell<bool>,
    last_report: Cell<i64>,
    /// Whether it should be playing, as the engine last said: the server hears of it when that changes.
    was_playing: Cell<Option<bool>>,
    moved: RefCell<downloads::Moved>,
    // SyncPlay
    pub sync_active: Cell<bool>,
    sync_item: RefCell<Option<String>>,
    sync_ready_owed: Cell<bool>,
    sync_ready_not_before: Cell<i64>,
    sync_stall_reported: Cell<bool>,
    stall_since: Cell<i64>,
    sync_timed: Cell<u64>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
    closed: Cell<bool>,
    inhibit: Cell<u32>,
    // The watchdog: when playback last moved on, the position then and the fullest the buffer got there.
    progress_at: Cell<i64>,
    progress_sig: Cell<(i64, i32)>,
    /// Where to pick up after the engine got stuck (the new engine knows no position).
    stall_pos: Cell<Option<i64>>,
    /// And how fast it played.
    stall_speed: Cell<Option<f64>>,
    /// The diagnostics log's last sample: (monotonic ms, CPU ms, relay bytes).
    diag_sample: Cell<(i64, i64, u64)>,
    /// What the watchdog did for this video so far (0: nothing; 1: started it again).
    recoveries: Cell<u32>,
    kicked_at: Cell<i64>,
    /// Decode video in software (JELLYCTRL_HW_DECODE=0, or the hardware decoder got stuck on this video).
    software_only: Cell<bool>,
    /// The video the hardware decoder got stuck on: only that one is decoded in software.
    software_for: RefCell<Option<String>>,
    /// How often the hardware decoder got stuck since the player was opened.
    hangs: Cell<u32>,
    /// Pictures shown and dropped at the last check, and how many checks in a row dropped too many.
    frames_seen: Cell<(u64, u64)>,
    slow_windows: Cell<u32>,
}

/// The hardware video decoders may be used (unless JELLYCTRL_HW_DECODE=0). Android's "Hardware
/// decoding in mpv" is only kept for backups: it was about the mpv player.
fn hw_decoding_allowed() -> bool {
    crate::hook!("JELLYCTRL_HW_DECODE").map(|v| v != "0").unwrap_or(true)
}

/// No progress for this long while it should play: the stream or the pipeline is stuck. The
/// server may need longer to start converting (and catch up after a seek).
const STALL_MS: i64 = 20_000;
const STALL_TRANSCODE_MS: i64 = 45_000;
/// A state change or seek this long on the engine's thread doesn't come back.
const STUCK_MS: i64 = 12_000;
/// Asked to play, ready to, but standing still in PAUSED this long: push it to PLAYING.
const KICK_MS: i64 = 3_000;

thread_local! {
    static ACTIVE: RefCell<Option<Rc<Player>>> = const { RefCell::new(None) };
}

/// The player that is open, if any (PlayerBridge).
pub fn active() -> Option<Rc<Player>> {
    ACTIVE.try_with(|a| a.borrow().clone()).ok().flatten()
}

// ---------------------------------------------------------------- the interface for the rest of the app

/// Plays a video item (movie, episode, recording, channel…). `start_ms`: None = resume where you
/// left off, Some(0) = from the start.
pub fn play(win: &Window, item_id: &str, start_ms: Option<i64>) {
    open(win, Args { item_id: Some(item_id.into()), start_ms, ..Default::default() });
}

/// Plays a series, season, collection or video playlist from its first unwatched item (or shuffled).
pub fn play_container(win: &Window, id: &str, shuffle: bool) {
    open(win, Args { container_id: Some(id.into()), shuffle, ..Default::default() });
}

/// Plays a list of items from `start_index` (another device's "play these here"; the detail page's
/// version, audio and subtitle choice for one item).
pub fn play_queue(win: &Window, ids: Vec<String>, start_index: usize, start_ms: Option<i64>, source_id: Option<String>, audio: Option<i32>, subtitle: Option<i32>) {
    open(win, Args { queue: Some(ids), queue_index: start_index, start_ms, media_source_id: source_id, audio_index: audio, subtitle_index: subtitle, ..Default::default() });
}

/// Opens what the SyncPlay group is playing.
pub fn play_sync(win: &Window) {
    open(win, Args { sync: true, ..Default::default() });
}

/// A video player is open.
pub fn is_open() -> bool {
    active().is_some()
}

/// Search and download subtitles for `item_id` with the server's subtitle plugins
/// (SubtitleSearch.kt); `on_done` runs after one was downloaded (the page reloads).
pub fn search_subtitles(win: &Window, item_id: &str, on_done: Box<dyn Fn()>) {
    subsearch::open(win, item_id, None, None, Rc::new(move |_| on_done()));
}

fn open(win: &Window, args: Args) {
    if let Some(old) = active() {
        old.close();
    }
    let hw = hw_decoding_allowed();
    let engine = match Engine::new(hw) {
        Ok(e) => e,
        Err(e) => {
            win.toast(&f("Playback error: {a0}", &[("a0", &e)]));
            return;
        }
    };
    // Music pauses for a video (Android's audio focus).
    if crate::music::is_running() {
        crate::music::set_playing(false);
    }
    let p = Rc::new(Player {
        win: win.clone(),
        engine: RefCell::new(engine),
        item: RefCell::new(None),
        playback: RefCell::new(None),
        loading: Cell::new(true),
        error: RefCell::new(None),
        active_segment: RefCell::new(None),
        next_item: RefCell::new(None),
        show_up_next: Cell::new(false),
        trickplay: RefCell::new(None),
        resize: Cell::new(ResizeMode::Fit),
        max_bitrate_override: Cell::new(None),
        finished: Cell::new(false),
        notice: RefCell::new(None),
        sleep_at: Cell::new(None),
        sleep_at_end: Cell::new(false),
        sleep_paused: Cell::new(false),
        subtitle_delay_ms: Cell::new(0),
        queue: RefCell::new(vec![]),
        queue_index: Cell::new(0),
        segments: RefCell::new(vec![]),
        skipped: RefCell::new(HashSet::new()),
        tried_fallback: Cell::new(false),
        reported_start: Cell::new(false),
        load_gen: Cell::new(0),
        up_next_dismissed: Cell::new(false),
        last_report: Cell::new(0),
        was_playing: Cell::new(None),
        moved: RefCell::default(),
        sync_active: Cell::new(args.sync),
        sync_item: RefCell::new(None),
        sync_ready_owed: Cell::new(false),
        sync_ready_not_before: Cell::new(0),
        sync_stall_reported: Cell::new(false),
        stall_since: Cell::new(0),
        sync_timed: Cell::new(0),
        listeners: RefCell::new(vec![]),
        closed: Cell::new(false),
        inhibit: Cell::new(0),
        progress_at: Cell::new(now_ms()),
        progress_sig: Cell::new((0, 0)),
        stall_pos: Cell::new(None),
        stall_speed: Cell::new(None),
        diag_sample: Cell::new((0, 0, 0)),
        recoveries: Cell::new(0),
        kicked_at: Cell::new(0),
        software_only: Cell::new(!hw),
        software_for: RefCell::new(None),
        hangs: Cell::new(0),
        frames_seen: Cell::new((0, 0)),
        slow_windows: Cell::new(0),
    });
    // For checking on a device: JELLYCTRL_MAX_BITRATE=1000000 makes the server convert.
    if let Some(b) = crate::hook!("JELLYCTRL_MAX_BITRATE").ok().and_then(|v| v.parse::<i64>().ok()) {
        p.max_bitrate_override.set(Some(b));
    }
    // For checking on a device (test instance only): JELLYCTRL_TEST_SEEKS="8:600000,20:30000" seeks
    // to 600000 ms after 8 s, then to 30000 ms after 20 s.
    if crate::test_mode() {
        for (secs, ms) in crate::hook!("JELLYCTRL_TEST_SEEKS").unwrap_or_default().split(',').filter_map(|s| s.split_once(':')).filter_map(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<i64>().ok()?))) {
            let w = Rc::downgrade(&p);
            gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(secs), move || {
                if let Some(p) = w.upgrade().filter(|p| !p.closed.get()) {
                    tracing::info!("test: seek to {ms} ms");
                    p.seek_to(ms);
                }
            });
        }
        // JELLYCTRL_TEST_HANG="20,60": after 20 s and after 60 s the engine's thread hangs (as in a decoder that
        // never comes back), for the watchdog to deal with.
        for secs in crate::hook!("JELLYCTRL_TEST_HANG").unwrap_or_default().split(',').filter_map(|s| s.parse::<u64>().ok()) {
            let w = Rc::downgrade(&p);
            gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(secs), move || {
                if let Some(p) = w.upgrade().filter(|p| !p.closed.get()) {
                    tracing::info!("test: engine hangs");
                    p.engine().test_hang();
                }
            });
        }
        // JELLYCTRL_TEST_AGAIN=20: after 20 s the film is opened again, as after a seek that doesn't end.
        if let Some(secs) = crate::hook!("JELLYCTRL_TEST_AGAIN").ok().and_then(|v| v.parse::<u64>().ok()) {
            let w = Rc::downgrade(&p);
            gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(secs), move || {
                if let Some(p) = w.upgrade().filter(|p| !p.closed.get()) {
                    tracing::info!("test: opened again; before: {}", p.engine().test_tracks());
                    p.engine().test_again();
                    gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(6), move || tracing::info!("test: after: {}", p.engine().test_tracks()));
                }
            });
        }
        // JELLYCTRL_TEST_DIPS="20,40": a buffering dip (down and straight back up, as GStreamer
        // reports a short network hiccup) after 20 s and after 40 s.
        for secs in crate::hook!("JELLYCTRL_TEST_DIPS").unwrap_or_default().split(',').filter_map(|s| s.parse::<u64>().ok()) {
            let w = Rc::downgrade(&p);
            gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(secs), move || {
                if let Some(p) = w.upgrade().filter(|p| !p.closed.get()) {
                    tracing::info!("test: buffering dip");
                    p.engine().test_dip();
                }
            });
        }
    }
    ACTIVE.with(|a| a.replace(Some(p.clone())));
    crate::data::socket::poke();
    p.wire_engine();
    screen::show(&p);
    p.keep_awake(true);
    // The tick: position-driven things (segments, up next, sleep timer, reports, SyncPlay).
    {
        let w = Rc::downgrade(&p);
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(500), move || match w.upgrade() {
            Some(p) if !p.closed.get() => {
                p.watchdog();
                p.tick();
                gtk::glib::ControlFlow::Continue
            }
            _ => gtk::glib::ControlFlow::Break,
        });
    }
    let p2 = p.clone();
    rt::spawn_local(async move { p2.build_queue_and_start(args).await });
}

impl Player {
    /// Calls `f` whenever something on screen should change.
    pub fn listen(&self, f: impl Fn() + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }

    pub fn changed(&self) {
        let list: Vec<_> = self.listeners.borrow().clone();
        for f in list {
            f();
        }
    }

    pub fn state(&self) -> EngineState {
        self.engine().state()
    }

    /// The engine playing now (a new one replaces it when it got stuck).
    pub fn engine(&self) -> Rc<Engine> {
        self.engine.borrow().clone()
    }

    fn wire_engine(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        let e = self.engine();
        e.set_on_change(move || {
            if let Some(p) = w.upgrade() {
                p.on_engine_change();
            }
        });
        let st = prefs::load();
        e.set_subtitle_style(st.subtitle_size_percent as f64 / 100.0, st.subtitle_rgb());
    }

    /// Leaves the current engine behind (its thread may never come back from a stuck decoder; it
    /// stops on its own if it does) and starts over with a new one: same volume, nothing loaded.
    fn replace_engine(self: &Rc<Self>) {
        let old = self.engine();
        let new = match Engine::new(!self.software_only.get()) {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!("player: no new engine: {e}");
                return;
            }
        };
        new.set_volume(old.volume());
        new.set_muted(old.muted());
        old.release();
        self.engine.replace(new);
        self.wire_engine();
        self.progress_at.set(now_ms());
        self.changed();
    }

    /// Never an endless spinner (the decisions are [`stalled`], [`stall_reason`], [`stall_action`]). When playback should move on but hasn't for a while (or the
    /// engine's thread hangs in a seek or state change), it first starts again where it was with
    /// a fresh pipeline and connection (that clears a dead connection or a wedged pipeline without
    /// bothering the server); if it gets stuck again, the server converts it; if that stalls too,
    /// the error screen says so with "Try again".
    fn watchdog(self: &Rc<Self>) {
        let now = now_ms();
        let e = self.engine();
        let active = self.playback.borrow().is_some() && !self.loading.get() && self.error.borrow().is_none();
        let stuck = e.stuck_ms();
        let st = e.state();
        // In a SyncPlay group the group decides when to wait (it has its own stall handling).
        let waiting = active && st.play_when_ready && !st.ended && st.error.is_none() && !self.sync_active.get();
        // Progress: the position moves, or the buffer fills beyond the fullest it was at this
        // position (a source that keeps reconnecting without getting data doesn't count).
        let (pos, best) = self.progress_sig.get();
        if !waiting || st.position_ms != pos || st.buffer_percent > best {
            self.progress_sig.set((st.position_ms, if st.position_ms != pos { st.buffer_percent } else { st.buffer_percent.max(best) }));
            self.progress_at.set(now);
        }
        let idle = now - self.progress_at.get();
        // Ready to play, asked to play, yet standing still in PAUSED: give it a push first.
        if waiting && stuck == 0 && idle > KICK_MS && e.paused_but_ready() && self.kicked_at.get() < self.progress_at.get() {
            self.kicked_at.set(now);
            diag::log("watchdog", &format!("reason=paused-while-ready action=play pos={}s {}", st.position_ms / 1000, e.diag_stats()));
            e.play();
            return;
        }
        let transcoding = self.playback.borrow().as_ref().is_some_and(|p| p.is_transcoding());
        if !stalled(active, waiting, stuck, idle, transcoding) {
            return;
        }
        let Some(pb) = self.playback.borrow().clone() else { return };
        let reason = stall_reason(stuck, st.buffering);
        let step = self.recoveries.get();
        let action = stall_action(step, can_fall_back(self.tried_fallback.get(), pb.offline, pb.is_transcoding()));
        tracing::warn!("player: playback stuck at {} ms ({reason}, engine busy for {stuck} ms, no progress for {idle} ms): {action}", st.position_ms);
        diag::log("watchdog", &format!("reason={reason} action={action} pos={}s busy={stuck}ms no_progress={idle}ms {}", st.position_ms / 1000, e.diag_stats()));
        self.recoveries.set(step + 1);
        // A hardware decoder that hung (or a picture that froze with it): software for the rest of this video.
        if reason != "network" && !self.software_only.get() && e.uses_hw_decoder() {
            self.software_only.set(true);
            self.hangs.set(self.hangs.get() + 1);
            self.software_for.replace(self.queue.borrow().get(self.queue_index.get()).cloned());
            diag::log("watchdog", "decoder=software for this video");
        }
        self.stall_speed.set(Some(st.speed));
        self.replace_engine();
        match action {
            "restart" => {
                self.set_notice(t("Playback got stuck - starting again"));
                self.start_engine(pb, st.position_ms);
            }
            "transcode" => {
                self.stall_pos.set(Some(st.position_ms));
                self.tried_fallback.set(true);
                self.set_notice(t("Playback got stuck - transcoding"));
                self.reload(pb.audio_index, Some(pb.subtitle_index.unwrap_or(-1)), true);
            }
            _ => {
                self.error.replace(Some(t("Playback got stuck. Check the connection and try again.").into()));
                self.changed();
            }
        }
    }

    fn client(&self) -> Option<Client> {
        accounts::client()
    }

    pub fn set_notice(&self, text: impl Into<String>) {
        self.notice.replace(Some(text.into()));
        self.changed();
    }

    /// Keeps the screen on while a video plays (FLAG_KEEP_SCREEN_ON).
    fn keep_awake(&self, on: bool) {
        use gtk::prelude::*;
        let Some(app) = self.win.widget().application() else { return };
        let cookie = self.inhibit.replace(0);
        if cookie != 0 {
            app.uninhibit(cookie);
        }
        if on {
            let c = app.inhibit(Some(self.win.widget()), gtk::ApplicationInhibitFlags::IDLE | gtk::ApplicationInhibitFlags::SUSPEND, Some(t("Play")));
            self.inhibit.set(c);
        }
    }

    // ---------------------------------------------------------------- queue

    async fn build_queue_and_start(self: Rc<Self>, args: Args) {
        let r: anyhow::Result<()> = async {
            if args.sync {
                syncplay::set_ignore_wait(false).await;
                match syncplay::queue() {
                    Some(q) if q.current().is_some() => {
                        self.sync_load(&q);
                        return Ok(());
                    }
                    _ => return Err(Message(t("The group isn't playing anything right now").into()).into()),
                }
            }
            let client = self.client();
            let in_group = syncplay::group().is_some() && client.is_some() && net::is_online();
            if let Some(explicit) = args.queue.clone().filter(|q| !q.is_empty()) {
                let idx = args.queue_index.min(explicit.len() - 1);
                self.queue.replace(explicit.clone());
                self.queue_index.set(idx);
                if in_group {
                    self.start_in_group(explicit, idx, args.start_ms).await?;
                } else {
                    self.play_index(idx, args.start_ms, args.media_source_id.clone(), args.audio_index, args.subtitle_index);
                }
            } else if let (Some(cid), Some(c)) = (args.container_id.clone(), client.clone()) {
                let shuffle = args.shuffle;
                let c2 = c.clone();
                let cid2 = cid.clone();
                let (container, list) = rt::run(async move {
                    let container = c2.item(&cid2).await?;
                    let list: Vec<Item> = if container.kind() == "Playlist" {
                        c2.playlist_items(&cid2).await?.into_iter().filter(|i| i.media_type.as_deref() == Some("Video")).collect()
                    } else {
                        let q = ItemQuery {
                            parent_id: Some(cid2.clone()),
                            include_item_types: vec!["Episode".into(), "Movie".into(), "Video".into(), "MusicVideo".into()],
                            sort_by: if shuffle { vec!["Random".into()] } else { vec!["ParentIndexNumber".into(), "IndexNumber".into(), "ProductionYear".into(), "SortName".into()] },
                            fields: vec!["MediaSources".into()],
                            ..Default::default()
                        };
                        c2.items(&q, 0, 1000).await?.items
                    };
                    anyhow::Ok((container, list))
                })
                .await?;
                if list.is_empty() {
                    return Err(Message(t("Nothing to play here").into()).into());
                }
                let ids: Vec<String> = list.iter().map(|i| i.id.clone()).collect();
                let mut idx = 0;
                if !shuffle && container.kind() == "Series" {
                    let c3 = c.clone();
                    let next = rt::run(async move { c3.next_up(1, Some(&cid)).await.ok().and_then(|l| l.into_iter().next()).map(|i| i.id) }).await;
                    idx = next.and_then(|n| ids.iter().position(|i| *i == n)).unwrap_or(0);
                }
                self.queue.replace(ids.clone());
                self.queue_index.set(idx);
                if in_group {
                    self.start_in_group(ids, idx, None).await?;
                } else {
                    self.play_index(idx, None, None, None, None);
                }
            } else {
                let ids: Vec<String> = args.item_id.clone().into_iter().collect();
                self.queue.replace(ids.clone());
                if in_group && !ids.is_empty() {
                    self.start_in_group(ids, 0, args.start_ms).await?;
                } else {
                    self.play_index(0, args.start_ms, args.media_source_id.clone(), args.audio_index, args.subtitle_index);
                }
            }
            Ok(())
        }
        .await;
        if let Err(e) = r {
            self.error.replace(Some(humanize(&e)));
            self.loading.set(false);
            self.changed();
        }
    }

    /// In a SyncPlay group the group gets the queue; the server then tells everyone what to load.
    async fn start_in_group(self: &Rc<Self>, ids: Vec<String>, index: usize, start_ms: Option<i64>) -> anyhow::Result<()> {
        let c = self.client().ok_or_else(|| Message(t("Not signed in").into()))?;
        self.sync_active.set(true);
        self.loading.set(true);
        self.changed();
        let first_id = ids[index].clone();
        let (list, at, start_ticks) = rt::run(async move {
            let first = c.item(&first_id).await?;
            let mut list = ids.clone();
            let mut at = index;
            if ids.len() == 1 && first.kind() == "Episode" {
                if let Some(sid) = &first.series_id {
                    let all = c.episodes(sid, None).await.unwrap_or_default();
                    if let Some(i) = all.iter().position(|e| e.id == first.id) {
                        list = all[i..].iter().take(MAX_SYNC_QUEUE).map(|e| e.id.clone()).collect();
                        at = 0;
                    }
                }
            }
            let resume = first.position_ticks();
            let runtime = first.run_time_ticks.unwrap_or(0);
            let start = start_ms.map(ms_to_ticks).unwrap_or(if resume > 0 && (runtime == 0 || (resume as f64) < runtime as f64 * 0.95) { resume } else { 0 });
            anyhow::Ok((list, at, start))
        })
        .await?;
        syncplay::set_ignore_wait(false).await;
        syncplay::set_queue(list, at, start_ticks).await?;
        let w = Rc::downgrade(self);
        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(12), move || {
            if let Some(p) = w.upgrade() {
                if p.sync_active.get() && p.sync_item.borrow().is_none() && p.playback.borrow().is_none() && p.error.borrow().is_none() {
                    p.error.replace(Some(t("The group didn't answer. Check the connection and try again.").into()));
                    p.loading.set(false);
                    p.changed();
                }
            }
        });
        Ok(())
    }

    /// The group's queue changed: load its current item (paused; the group says when to play).
    pub fn sync_load(self: &Rc<Self>, q: &syncplay::SyncQueue) {
        let Some(current) = q.current() else { return };
        self.queue.replace(q.playlist.iter().map(|i| i.item_id.clone()).collect());
        let same = syncplay::same_id(Some(&current.playlist_item_id), self.sync_item.borrow().as_deref());
        if same && (self.playback.borrow().is_some() || self.loading.get()) {
            self.queue_index.set(q.playing_item_index.max(0) as usize);
            if q.reason == "NewPlaylist" || q.reason == "SetCurrentItem" {
                self.sync_ready_owed.set(true);
            }
            return;
        }
        self.sync_item.replace(Some(current.playlist_item_id.clone()));
        self.sync_timed.set(self.sync_timed.get() + 1);
        self.sync_ready_owed.set(true);
        self.sync_ready_not_before.set(0);
        self.sync_stall_reported.set(false);
        self.stall_since.set(0);
        self.play_index(q.playing_item_index.max(0) as usize, Some(ticks_to_ms(syncplay::position_now_ticks(q))), None, None, None);
    }

    fn sync_send(&self, buffering: bool) {
        let Some(id) = self.sync_item.borrow().clone() else { return };
        let st = self.engine().state();
        let ticks = ms_to_ticks(st.position_ms);
        let playing = st.play_when_ready;
        rt::spawn_local(async move {
            let _ = syncplay::report_state(buffering, ticks, playing, id).await;
        });
    }

    fn sync_report_stall(&self) {
        if !self.sync_active.get() || self.sync_ready_owed.get() || self.sync_stall_reported.get() {
            return;
        }
        self.sync_stall_reported.set(true);
        self.sync_send(true);
    }

    fn sync_tick(&self, st: &EngineState) {
        let ready = !st.buffering && (st.duration_ms > 0 || st.position_ms > 0);
        let now = now_ms();
        if self.sync_ready_owed.get() {
            if ready && now >= self.sync_ready_not_before.get() {
                self.sync_ready_owed.set(false);
                self.sync_stall_reported.set(false);
                self.stall_since.set(0);
                self.sync_send(false);
            }
            return;
        }
        if st.play_when_ready && st.buffering && !st.ended {
            if self.stall_since.get() == 0 {
                self.stall_since.set(now);
            } else if !self.sync_stall_reported.get() && now - self.stall_since.get() > SYNC_STALL_MS {
                self.sync_stall_reported.set(true);
                self.sync_send(true);
            }
        } else {
            self.stall_since.set(0);
            if self.sync_stall_reported.get() && ready {
                self.sync_stall_reported.set(false);
                self.sync_send(false);
            }
        }
    }

    /// A command for everyone in the group, carried out at the moment the server names.
    pub fn on_sync_command(self: &Rc<Self>, cmd: &syncplay::SyncCommand) {
        if !self.sync_active.get() || !syncplay::same_id(Some(&cmd.playlist_item_id), self.sync_item.borrow().as_deref()) {
            return;
        }
        let at = syncplay::local_time_of(cmd.when.as_deref()).unwrap_or_else(wall_ms);
        let target = cmd.position_ticks.map(ticks_to_ms);
        let generation = self.sync_timed.get() + 1;
        self.sync_timed.set(generation);
        let e = self.engine().clone();
        let w = Rc::downgrade(self);
        let later = move |wait: i64, f: Box<dyn FnOnce()>| {
            let w = w.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(wait.clamp(0, 10_000) as u64), move || {
                if w.upgrade().is_some_and(|p| p.sync_timed.get() == generation) {
                    f();
                }
            });
        };
        match cmd.command.as_str() {
            "Unpause" => {
                let wait = at - wall_ms();
                if wait > 0 {
                    if let Some(t) = target {
                        if (e.state().position_ms - t).abs() > SYNC_TOLERANCE_MS {
                            e.seek_to(t);
                        }
                    }
                    let e2 = e.clone();
                    later(wait, Box::new(move || e2.play()));
                } else {
                    if let Some(t) = target {
                        let now_at = t - wait;
                        if (e.state().position_ms - now_at).abs() > SYNC_TOLERANCE_MS {
                            e.seek_to(now_at);
                        }
                    }
                    e.play();
                }
            }
            "Pause" => {
                let wait = at - wall_ms();
                let e2 = e.clone();
                later(
                    wait,
                    Box::new(move || {
                        e2.pause();
                        if let Some(t) = target {
                            if (e2.state().position_ms - t).abs() > SYNC_TOLERANCE_MS {
                                e2.seek_to(t);
                            }
                        }
                    }),
                );
            }
            "Seek" => {
                e.pause();
                if let Some(t) = target {
                    e.seek_to(t);
                }
                self.sync_ready_owed.set(true);
                self.sync_ready_not_before.set(now_ms() + 700);
            }
            "Stop" => e.pause(),
            _ => {}
        }
    }

    /// The group is gone (left, or it ended): what's loaded keeps playing on its own.
    pub fn on_sync_left(&self) {
        if self.sync_active.get() {
            self.sync_active.set(false);
            self.sync_timed.set(self.sync_timed.get() + 1);
            self.set_notice(t("You left the group. This video carries on by itself."));
        }
    }

    fn sync_request<F, Fut>(self: &Rc<Self>, f: F)
    where
        F: FnOnce() -> Fut + 'static,
        Fut: std::future::Future<Output = anyhow::Result<()>> + 'static,
    {
        let me = self.clone();
        rt::spawn_local(async move {
            if let Err(e) = f().await {
                me.set_notice(humanize(&e));
            }
        });
    }

    /// The player left the screen: the group stops waiting for this phone.
    pub fn left_screen(&self) {
        if !self.sync_active.get() {
            return;
        }
        self.stop_following();
        self.set_notice(t("No longer in step with the group. Open it again from Watch together."));
    }

    fn stop_following(&self) {
        if !self.sync_active.get() {
            return;
        }
        self.sync_active.set(false);
        self.sync_timed.set(self.sync_timed.get() + 1);
        rt::spawn_local(async { syncplay::set_ignore_wait(true).await });
    }

    fn play_index(self: &Rc<Self>, index: usize, start_ms: Option<i64>, media_source_id: Option<String>, audio_index: Option<i32>, subtitle_index: Option<i32>) {
        let Some(id) = self.queue.borrow().get(index).cloned() else { return };
        self.queue_index.set(index);
        self.report_stop();
        self.stall_pos.set(None);
        self.stall_speed.set(None);
        let other_video = self.software_for.borrow().as_deref().is_some_and(|v| hardware_again(self.hangs.get(), v, &id));
        if other_video {
            self.software_for.replace(None);
            self.software_only.set(false);
            diag::log("decoder", "another video: hardware again");
        }
        if other_video || self.engine().stuck_ms() > STUCK_MS {
            self.replace_engine();
        }
        let generation = self.load_gen.get() + 1;
        self.load_gen.set(generation);
        self.loading.set(true);
        self.error.replace(None);
        self.show_up_next.set(false);
        self.up_next_dismissed.set(false);
        self.next_item.replace(None);
        self.active_segment.replace(None);
        self.skipped.borrow_mut().clear();
        self.tried_fallback.set(false);
        self.recoveries.set(0);
        self.subtitle_delay_ms.set(0);
        self.changed();
        let me = self.clone();
        rt::spawn_local(async move {
            let r: anyhow::Result<()> = async {
                let local = downloads::local_file(&id);
                let client = me.client();
                let online = net::is_online();
                let item = match &client {
                    Some(c) if online => {
                        let c = c.clone();
                        let id2 = id.clone();
                        rt::run(async move { c.item(&id2).await }).await?
                    }
                    _ => return Err(Message(t("You're offline and this isn't downloaded").into()).into()),
                };
                if me.load_gen.get() != generation {
                    return Ok(());
                }
                me.item.replace(Some(item.clone()));
                // (A place that was kept here and hasn't reached the server yet counts, if it's the newest.)
                let start = start_ms.unwrap_or_else(|| {
                    let account = accounts::active().map(|s| s.account.key()).unwrap_or_default();
                    resume_ms(&downloads::with_kept_place(&item, &account))
                });
                let resolved = match (local, media_source_id.is_none()) {
                    (Some(path), true) => resolver::offline(&item, &path, downloads::local_subtitles(&id)),
                    _ => {
                        let c = client.clone().ok_or_else(|| Message(t("Not signed in").into()))?;
                        let mb = me.current_max_bitrate();
                        let id2 = id.clone();
                        rt::run(async move { resolver::resolve(&c, &id2, mb, start, media_source_id, audio_index, subtitle_index, false).await }).await?
                    }
                };
                if me.load_gen.get() != generation {
                    return Ok(());
                }
                me.start_engine(resolved.clone(), start);
                me.load_extras(&item, &resolved, generation).await;
                Ok(())
            }
            .await;
            // The server can't be reached: the downloaded copy, if there is one.
            if let Err(e) = r {
                if me.load_gen.get() == generation {
                    if let Some(path) = downloads::local_file(&id) {
                        // (What the player has may be the one before it.)
                        let had = me.item.borrow().clone().filter(|i| Item::same_id(&i.id, &id));
                        let here = downloads::find(&id).map(|e| downloads::with_kept_place(&e.item(), &e.account_key));
                        let start = start_ms.unwrap_or_else(|| here.as_ref().map_or(0, resume_ms));
                        let item = had.or(here).unwrap_or(Item { id: id.clone(), ..Default::default() });
                        me.item.replace(Some(item.clone()));
                        let resolved = resolver::offline(&item, &path, downloads::local_subtitles(&id));
                        me.start_engine(resolved, start);
                        return;
                    }
                    me.error.replace(Some(humanize(&e)));
                    me.loading.set(false);
                    me.changed();
                }
            }
        });
    }

    fn current_max_bitrate(&self) -> i64 {
        self.max_bitrate_override.get().unwrap_or_else(|| prefs::load().max_bitrate_bps(net::is_on_cellular()))
    }

    /// GStreamer gets addresses on the server through the local relay (header authentication).
    fn engine_url(&self, url: &str) -> String {
        match self.client() {
            Some(c) => proxy::local_url(&c, url),
            None => url.to_string(),
        }
    }

    fn start_engine(&self, mut resolved: Resolved, start_ms: i64) {
        // For checking on a device: JELLYCTRL_TEST_SUB=/path/file.srt side-loads that subtitle file.
        if let Some(path) = crate::hook!("JELLYCTRL_TEST_SUB").ok().filter(|_| resolved.external_subs.is_empty()) {
            let url = gtk::glib::filename_to_uri(&path, None).map(|u| u.to_string()).unwrap_or_default();
            resolved.source.media_streams.push(MediaStream { kind: Some("Subtitle".into()), index: 999, codec: Some("srt".into()), display_title: Some("Test".into()), is_external: true, delivery_method: Some("External".into()), ..Default::default() });
            resolved.external_subs.push(ExternalSub { jellyfin_index: 999, url, codec: path.rsplit_once('.').map(|(_, e)| e.to_string()), language: None, title: Some("Test".into()) });
            resolved.subtitle = SubSelection::External(999);
            resolved.subtitle_index = Some(999);
        }
        self.sync_report_stall();
        let paused = self.sync_active.get();
        diag::log("load", &diag::describe(&resolved, start_ms));
        self.diag_sample.set((now_ms(), diag::cpu_ms(), proxy::BYTES.load(std::sync::atomic::Ordering::Relaxed)));
        self.playback.replace(Some(resolved.clone()));
        self.reported_start.set(false);
        let subs: Vec<ExternalSub> = resolved.external_subs.iter().map(|s| ExternalSub { url: if resolved.offline { s.url.clone() } else { self.engine_url(&s.url) }, ..s.clone() }).collect();
        self.engine().load(LoadRequest {
            url: if resolved.offline { resolved.url.clone() } else { self.engine_url(&resolved.url) },
            start_ms,
            external_subs: subs,
            audio_ordinal: resolved.audio_ordinal,
            subtitle: resolved.subtitle,
            paused,
            speed: self.stall_speed.take().filter(|_| !paused).unwrap_or(1.0),
        });
        self.apply_subtitle_style();
        self.engine().set_subtitle_delay(self.subtitle_delay_ms.get());
        self.loading.set(false);
        self.changed();
    }

    async fn load_extras(self: &Rc<Self>, item: &Item, resolved: &Resolved, generation: u64) {
        let Some(c) = self.client() else { return };
        if !resolved.offline {
            let c2 = c.clone();
            let id = item.id.clone();
            let segs = rt::run(async move { c2.media_segments(&id).await }).await;
            self.segments.replace(segs);
        } else {
            self.segments.replace(vec![]);
        }
        // For checking on a device: JELLYCTRL_TEST_SEGMENT=Intro marks 0:00–1:00 as that segment.
        if let Ok(kind) = crate::hook!("JELLYCTRL_TEST_SEGMENT") {
            self.segments.borrow_mut().push(MediaSegment { id: Some("test".into()), item_id: None, kind, start_ticks: 0, end_ticks: ms_to_ticks(60_000) });
        }
        let key = resolved.source.id.clone().unwrap_or(item.id.clone());
        let trick = item
            .trickplay
            .get(&key)
            .and_then(|m| {
                let mut v: Vec<&TrickplayInfo> = m.values().collect();
                v.sort_by_key(|t| t.width);
                v.iter().find(|t| t.width >= 240).map(|t| (*t).clone())
            })
            .or_else(|| item.trickplay.values().next().and_then(|m| m.values().min_by_key(|t| t.width).cloned()));
        self.trickplay.replace(trick);
        let next = self.find_next(item).await;
        if self.load_gen.get() == generation {
            self.next_item.replace(next);
            self.changed();
        }
    }

    async fn find_next(&self, current: &Item) -> Option<Item> {
        let c = self.client()?;
        let next_id = self.queue.borrow().get(self.queue_index.get() + 1).cloned();
        if let Some(id) = next_id {
            return rt::run(async move { c.item(&id).await.ok() }).await;
        }
        if self.sync_active.get() || current.kind() != "Episode" {
            return None;
        }
        let sid = current.series_id.clone()?;
        let cur = current.id.clone();
        rt::run(async move {
            let all = c.episodes(&sid, None).await.ok()?;
            let i = all.iter().position(|e| e.id == cur)?;
            all.get(i + 1).cloned()
        })
        .await
    }

    // ---------------------------------------------------------------- controls

    pub fn toggle_play(self: &Rc<Self>) {
        let st = self.engine().state();
        if self.sync_active.get() {
            let playing = st.play_when_ready;
            self.sync_request(move || async move { if playing { syncplay::request_pause().await } else { syncplay::request_unpause().await } });
            return;
        }
        if st.ended {
            self.engine().seek_to(0);
            self.engine().play();
        } else if st.play_when_ready {
            self.engine().pause();
        } else {
            self.engine().play();
        }
    }

    pub fn seek_to(self: &Rc<Self>, ms: i64) {
        tracing::debug!("player: seek to {ms} ms");
        if self.sync_active.get() {
            let ticks = ms_to_ticks(ms.max(0));
            self.sync_request(move || async move { syncplay::request_seek(ticks).await });
            return;
        }
        self.engine().seek_to(ms);
        self.send_progress();
    }

    /// Play or pause as asked (another device); nothing happens when it already is.
    pub fn set_playing(self: &Rc<Self>, playing: bool) {
        let st = self.engine().state();
        if st.play_when_ready != playing || (playing && st.ended) {
            self.toggle_play();
        }
    }

    pub fn seek_by(self: &Rc<Self>, delta_ms: i64) {
        let st = self.engine().state();
        let mut target = (st.position_ms + delta_ms).max(0);
        if st.duration_ms > 0 {
            target = target.min(st.duration_ms - 1000).max(0);
        }
        self.seek_to(target);
    }

    pub fn set_speed(&self, speed: f64) {
        if self.sync_active.get() {
            return;
        }
        self.engine().set_speed(speed);
    }

    /// More videos for the queue (another device asked): next or at the end.
    pub fn add_to_queue(self: &Rc<Self>, ids: Vec<String>, next: bool) {
        if self.sync_active.get() || ids.is_empty() {
            return;
        }
        {
            let mut q = self.queue.borrow_mut();
            let at = (self.queue_index.get() + 1).min(q.len());
            if next {
                for (i, id) in ids.into_iter().enumerate() {
                    q.insert(at + i, id);
                }
            } else {
                q.extend(ids);
            }
        }
        let Some(cur) = self.item.borrow().clone() else { return };
        let me = self.clone();
        rt::spawn_local(async move {
            let n = me.find_next(&cur).await;
            me.next_item.replace(n);
            me.changed();
        });
    }

    // ---------- chapters

    /// The chapters of what's playing; empty for live TV and files with fewer than two.
    pub fn chapters(&self) -> Vec<ChapterInfo> {
        let Some(it) = self.item.borrow().clone() else { return vec![] };
        if self.playback.borrow().as_ref().is_some_and(|p| p.source.is_infinite_stream) || matches!(it.kind(), "TvChannel" | "Program") {
            return vec![];
        }
        if it.chapters.len() > 1 { it.chapters } else { vec![] }
    }

    pub fn seek_to_chapter(self: &Rc<Self>, i: usize) {
        if let Some(ch) = self.chapters().get(i) {
            self.seek_to(ticks_to_ms(ch.start_position_ticks));
        }
    }

    pub fn next_chapter(self: &Rc<Self>) {
        let pos = self.engine().state().position_ms;
        let starts: Vec<i64> = self.chapters().iter().map(|c| ticks_to_ms(c.start_position_ticks)).collect();
        if let Some(i) = chapter_after(&starts, pos) {
            self.seek_to_chapter(i);
        }
    }

    pub fn previous_chapter(self: &Rc<Self>) {
        let pos = self.engine().state().position_ms;
        let starts: Vec<i64> = self.chapters().iter().map(|c| ticks_to_ms(c.start_position_ticks)).collect();
        if let Some(i) = chapter_before(&starts, pos) {
            self.seek_to_chapter(i);
        }
    }

    // ---------- sleep timer

    /// `minutes` > 0: pause after that long; SLEEP_AT_END: nothing plays after this video; None: off.
    pub fn set_sleep_timer(&self, minutes: Option<i32>) {
        self.sleep_at.set(minutes.filter(|m| *m > 0).map(|m| now_ms() + m as i64 * 60_000));
        self.sleep_at_end.set(minutes == Some(SLEEP_AT_END));
        self.changed();
    }

    /// Milliseconds until the sleep timer pauses.
    pub fn sleep_left_ms(&self) -> Option<i64> {
        self.sleep_at.get().map(|a| (a - now_ms()).max(0))
    }

    fn sleep_now(&self) {
        self.sleep_at.set(None);
        self.sleep_at_end.set(false);
        self.stop_following();
        self.engine().pause();
        self.sleep_paused.set(true);
        self.keep_awake(false);
        self.set_notice(t("Sleep timer: paused"));
    }

    // ---------- subtitles and tracks

    pub fn set_subtitle_delay(&self, ms: i64) {
        if !self.engine().supports_subtitle_delay() {
            return;
        }
        let v = ms.clamp(-MAX_SUBTITLE_DELAY_MS, MAX_SUBTITLE_DELAY_MS);
        self.subtitle_delay_ms.set(v);
        self.engine().set_subtitle_delay(v);
        self.changed();
    }

    /// Applies the subtitle size and colour from the settings.
    pub fn apply_subtitle_style(&self) {
        let st = prefs::load();
        self.engine().set_subtitle_style(st.subtitle_size_percent as f64 / 100.0, st.subtitle_rgb());
    }

    /// `auto`: skipped by the "skip automatically" setting, not by a tap.
    pub fn skip_segment(self: &Rc<Self>, auto: bool) {
        let Some(seg) = self.active_segment.take() else { return };
        self.skipped.borrow_mut().insert(seg_key(&seg));
        let end = ticks_to_ms(seg.end_ticks);
        let dur = self.engine().state().duration_ms;
        if seg.kind == "Outro" && self.next_item.borrow().is_some() && (dur == 0 || end >= dur - 5_000) {
            if auto && self.sleep_at_end.get() {
                self.sleep_now()
            } else {
                self.play_next()
            }
        } else {
            self.seek_to(end);
        }
        self.changed();
    }

    pub fn play_next(self: &Rc<Self>) {
        if self.sync_active.get() {
            let Some(id) = self.sync_item.borrow().clone() else { return };
            if self.queue.borrow().get(self.queue_index.get() + 1).is_some() {
                self.sync_request(move || async move { syncplay::next_item(id).await });
            }
            return;
        }
        let Some(next) = self.next_item.borrow().clone() else { return };
        let i = self.queue_index.get();
        {
            let mut q = self.queue.borrow_mut();
            if q.get(i + 1) != Some(&next.id) {
                q.truncate(i + 1);
                q.push(next.id.clone());
            }
        }
        self.play_index(i + 1, None, None, None, None);
    }

    pub fn play_previous(self: &Rc<Self>) {
        if self.sync_active.get() {
            let Some(id) = self.sync_item.borrow().clone() else { return };
            if self.queue_index.get() > 0 {
                self.sync_request(move || async move { syncplay::previous_item(id).await });
            }
            return;
        }
        if self.queue_index.get() > 0 {
            self.play_index(self.queue_index.get() - 1, None, None, None, None);
        }
    }

    pub fn dismiss_up_next(&self) {
        self.show_up_next.set(false);
        self.up_next_dismissed.set(true);
        self.changed();
    }

    pub fn select_audio(self: &Rc<Self>, index: i32) {
        let Some(pb) = self.playback.borrow().clone() else { return };
        if pb.audio_index == Some(index) {
            return;
        }
        if !pb.is_transcoding() {
            let ord = pb.audio_streams().iter().filter(|s| !s.is_external).position(|s| s.index == index);
            if let Some(o) = ord {
                self.engine().select_audio(o as i32);
                if let Some(p) = self.playback.borrow_mut().as_mut() {
                    p.audio_index = Some(index);
                    p.audio_ordinal = Some(o as i32);
                }
                self.send_progress();
                self.changed();
                return;
            }
        }
        self.reload(Some(index), Some(pb.subtitle_index.unwrap_or(-1)), false);
    }

    /// `index` = MediaStream index, or -1 for off.
    pub fn select_subtitle(self: &Rc<Self>, index: i32) {
        let Some(pb) = self.playback.borrow().clone() else { return };
        let set = |me: &Rc<Self>, idx: Option<i32>, sel: SubSelection| {
            me.engine().select_subtitle(sel);
            if let Some(p) = me.playback.borrow_mut().as_mut() {
                p.subtitle_index = idx;
                p.subtitle = sel;
            }
            me.send_progress();
            me.changed();
        };
        if index == -1 {
            if pb.is_transcoding() && pb.subtitle_index.is_some() && !pb.external_subs.iter().any(|e| Some(e.jellyfin_index) == pb.subtitle_index) {
                self.reload(pb.audio_index, Some(-1), false);
            } else {
                set(self, None, SubSelection::Off);
            }
            return;
        }
        if pb.external_subs.iter().any(|e| e.jellyfin_index == index) {
            set(self, Some(index), SubSelection::External(index));
            return;
        }
        if !pb.is_transcoding() {
            if let Some(o) = pb.subtitle_streams().iter().filter(|s| !s.is_external).position(|s| s.index == index) {
                set(self, Some(index), SubSelection::Embedded(o as i32));
                return;
            }
        }
        self.reload(pb.audio_index, Some(index), false);
    }

    /// Subtitle search needs the server: not for downloads played offline or live TV.
    pub fn can_search_subtitles(&self) -> bool {
        let (Some(pb), Some(it)) = (self.playback.borrow().clone(), self.item.borrow().clone()) else { return false };
        !pb.offline && self.client().is_some() && !pb.source.is_infinite_stream && !matches!(it.kind(), "TvChannel" | "Program")
    }

    /// A subtitle was just downloaded to the server: switch to it (side-loaded, or by reloading).
    pub fn on_subtitle_downloaded(self: &Rc<Self>, stream: Option<MediaStream>) {
        let Some(pb) = self.playback.borrow().clone() else { return };
        let Some(id) = self.item.borrow().as_ref().map(|i| i.id.clone()) else { return };
        let Some(c) = self.client() else { return };
        let me = self.clone();
        rt::spawn_local(async move {
            let c2 = c.clone();
            let id2 = id.clone();
            let fresh = match rt::run(async move { c2.item(&id2).await }).await {
                Ok(f) => f,
                Err(e) => return me.set_notice(humanize(&e)),
            };
            me.item.replace(Some(fresh.clone()));
            let fresh_source = fresh.media_sources.iter().find(|s| s.id == pb.source.id).or(fresh.media_sources.first()).cloned();
            let target = stream.as_ref().and_then(|s| fresh_source.as_ref().and_then(|fs| fs.media_streams.iter().find(|m| m.is("Subtitle") && m.index == s.index).cloned()));
            let Some(target) = target else {
                return me.set_notice(t("Subtitles downloaded. The server is still adding them; they'll be in the subtitle list in a moment."));
            };
            let fresh_streams = fresh_source.map(|s| s.media_streams).unwrap_or_default();
            let unchanged = pb.source.media_streams.iter().all(|o| fresh_streams.iter().any(|f| f.index == o.index && f.kind == o.kind && f.codec == o.codec && f.language == o.language && f.is_external == o.is_external));
            let label = target.display_title.clone().or(target.language.clone()).unwrap_or_default();
            if pb.is_transcoding() || !unchanged {
                me.set_notice(f("Subtitles downloaded: {a0}", &[("a0", &label)]));
                me.reload(pb.audio_index, Some(target.index), false);
                return;
            }
            let format = match target.codec.as_deref().map(|c| c.to_lowercase()).as_deref() {
                Some("vtt") | Some("webvtt") => "vtt",
                Some("ass") => "ass",
                Some("ssa") => "ssa",
                _ => "srt",
            };
            let src = pb.source.id.clone().unwrap_or(id.clone());
            let url = c.url(&format!("Videos/{id}/{src}/Subtitles/{}/0/Stream.{format}", target.index), &crate::api::Q::new());
            let sub = ExternalSub { jellyfin_index: target.index, url: me.engine_url(&url), codec: Some(format.into()), language: target.language.clone(), title: target.display_title.clone().or(target.title.clone()) };
            if let Some(p) = me.playback.borrow_mut().as_mut() {
                p.source.media_streams = fresh_streams.clone();
                p.external_subs.retain(|e| e.jellyfin_index != sub.jellyfin_index);
                p.external_subs.push(ExternalSub { url: url.clone(), ..sub.clone() });
                p.subtitle_index = Some(target.index);
                p.subtitle = SubSelection::External(target.index);
            }
            me.engine().add_external_subtitle(sub);
            me.set_notice(f("Subtitles downloaded: {a0}", &[("a0", &label)]));
            me.send_progress();
        });
    }

    pub fn set_max_bitrate(self: &Rc<Self>, bps: Option<i64>) {
        self.max_bitrate_override.set(bps);
        let Some(pb) = self.playback.borrow().clone() else { return };
        self.reload(pb.audio_index, Some(pb.subtitle_index.unwrap_or(-1)), false);
    }

    /// The server converts this video (in place of Android's "use the other player").
    pub fn force_transcode(self: &Rc<Self>) {
        let pb = self.playback.borrow().clone();
        self.reload(pb.as_ref().and_then(|p| p.audio_index), pb.as_ref().map(|p| p.subtitle_index.unwrap_or(-1)), true);
    }

    pub fn retry(self: &Rc<Self>) {
        let pb = self.playback.borrow().clone();
        if pb.is_none() {
            let i = self.queue_index.get();
            if !self.queue.borrow().is_empty() {
                self.play_index(i, None, None, None, None);
            }
            return;
        }
        self.tried_fallback.set(false);
        if self.engine().stuck_ms() > 0 {
            self.stall_pos.set(Some(self.engine().state().position_ms));
            self.replace_engine();
        }
        self.reload(pb.as_ref().and_then(|p| p.audio_index), pb.as_ref().and_then(|p| p.subtitle_index), false);
    }

    /// Resolves the current item again at the current position (track, quality or conversion change).
    fn reload(self: &Rc<Self>, audio: Option<i32>, subtitle: Option<i32>, force_transcode: bool) {
        let pos = self.stall_pos.take().unwrap_or_else(|| self.engine().state().position_ms);
        let Some(id) = self.queue.borrow().get(self.queue_index.get()).cloned() else { return };
        let source_id = self.playback.borrow().as_ref().filter(|p| !p.offline).and_then(|p| p.source.id.clone());
        self.report_stop();
        let generation = self.load_gen.get() + 1;
        self.load_gen.set(generation);
        self.loading.set(true);
        self.error.replace(None);
        self.changed();
        let me = self.clone();
        rt::spawn_local(async move {
            let r: anyhow::Result<Resolved> = async {
                let c = me.client().ok_or_else(|| Message(t("Not signed in").into()))?;
                let mb = me.current_max_bitrate();
                rt::run(async move { resolver::resolve(&c, &id, mb, pos, source_id, audio, subtitle, force_transcode).await }).await
            }
            .await;
            if me.load_gen.get() != generation {
                return;
            }
            match r {
                Ok(res) => me.start_engine(res, pos),
                Err(e) => {
                    me.error.replace(Some(humanize(&e)));
                    me.loading.set(false);
                    me.changed();
                }
            }
        });
    }

    // ---------------------------------------------------------------- engine events, tick

    fn on_engine_change(self: &Rc<Self>) {
        let st = self.engine().state();
        if self.engine().take_subtitles_missing() {
            // Off in the list too: choosing them there tries once more.
            if let Some(p) = self.playback.borrow_mut().as_mut() {
                p.subtitle_index = None;
                p.subtitle = SubSelection::Off;
            }
            self.set_notice(t("The subtitles couldn't be loaded. Choose them again to try once more."));
        }
        if st.play_when_ready && !st.ended && self.sleep_paused.get() {
            self.sleep_paused.set(false);
            self.keep_awake(true);
        }
        if let Some(err) = st.error.clone() {
            self.on_engine_error(err);
        } else if st.ended {
            if !self.finished.get() && self.playback.borrow().is_some() && !self.loading.get() {
                self.on_ended();
            }
        } else if self.was_playing.replace(Some(st.play_when_ready)) != Some(st.play_when_ready) {
            // (As on Android: not with every other thing the engine says, a jump alone brings a dozen.)
            self.send_progress();
        }
        self.changed();
    }

    fn on_engine_error(self: &Rc<Self>, message: String) {
        let Some(pb) = self.playback.borrow().clone() else { return };
        diag::log("error", &format!("pos={}s {}", self.engine().state().position_ms / 1000, self.engine().diag_stats()));
        if self.loading.get() {
            return;
        }
        if !can_fall_back(self.tried_fallback.get(), pb.offline, pb.is_transcoding()) {
            if self.error.borrow().is_none() {
                self.error.replace(Some(message));
                self.changed();
            }
            return;
        }
        // Direct play failed: let the server convert it.
        self.tried_fallback.set(true);
        self.set_notice(t("Direct play failed - transcoding"));
        self.reload(pb.audio_index, Some(pb.subtitle_index.unwrap_or(-1)), true);
    }

    fn on_ended(self: &Rc<Self>) {
        self.report_stop();
        if self.sleep_at_end.get() {
            self.sleep_at_end.set(false);
            self.sleep_at.set(None);
            self.sleep_paused.set(true);
            self.close();
            return;
        }
        let autoplay = prefs::load().autoplay_next;
        if self.sync_active.get() {
            let id = self.sync_item.borrow().clone();
            let has_next = self.queue.borrow().get(self.queue_index.get() + 1).is_some();
            match id {
                Some(id) if has_next && autoplay => self.sync_request(move || async move { syncplay::next_item(id).await }),
                _ => self.close(),
            }
            return;
        }
        if self.next_item.borrow().is_some() && autoplay {
            self.play_next();
        } else {
            self.close();
        }
    }

    fn tick(self: &Rc<Self>) {
        if self.playback.borrow().is_none() || self.loading.get() {
            return;
        }
        let st = self.engine().state();
        self.diag_tick(&st);
        if let Some(at) = self.sleep_at.get() {
            if now_ms() >= at {
                self.sleep_now();
            }
        }
        if self.sync_active.get() {
            self.sync_tick(&st);
        }
        if !self.reported_start.get() && ((!st.buffering && st.duration_ms > 0) || st.position_ms > 0) {
            self.reported_start.set(true);
            self.report(Report::Start);
        }
        let p = prefs::load();
        let pos_ticks = ms_to_ticks(st.position_ms);
        let seg = self
            .segments
            .borrow()
            .iter()
            .find(|s| matches!(s.kind.as_str(), "Intro" | "Outro" | "Recap" | "Preview" | "Commercial") && pos_ticks >= s.start_ticks && pos_ticks < s.end_ticks - 20_000_000 && !self.skipped.borrow().contains(&seg_key(s)))
            .cloned();
        let mode = match seg.as_ref().map(|s| s.kind.as_str()) {
            Some("Intro") | Some("Recap") | Some("Preview") | Some("Commercial") => p.skip_intro.clone(),
            Some("Outro") => p.skip_outro.clone(),
            _ => "OFF".into(),
        };
        let before = self.active_segment.borrow().clone();
        match (&seg, mode.as_str()) {
            (None, _) => {
                self.active_segment.replace(None);
            }
            (Some(s), "AUTO") if !self.sync_active.get() => {
                self.active_segment.replace(Some(s.clone()));
                self.skip_segment(true);
            }
            (Some(s), "AUTO") | (Some(s), "ASK") => {
                self.active_segment.replace(Some(s.clone()));
            }
            _ => {
                self.active_segment.replace(None);
            }
        }
        let remaining = st.duration_ms - st.position_ms;
        let outro_started = self.segments.borrow().iter().any(|s| s.kind == "Outro" && pos_ticks >= s.start_ticks);
        let up = self.next_item.borrow().is_some() && !self.up_next_dismissed.get() && st.duration_ms > 0 && ((1..=30_000).contains(&remaining) || outro_started);
        let changed = before != *self.active_segment.borrow() || up != self.show_up_next.get();
        self.show_up_next.set(up);
        let now = wall_ms();
        if now - self.last_report.get() > 10_000 && st.play_when_ready {
            self.last_report.set(now);
            self.send_progress();
        }
        if changed {
            self.changed();
        }
    }

    /// Every 10 s: when the phone drops more than a third of the pictures for 30 s in a row while
    /// nothing else is wrong (it can't decode this video in time), the server converts it.
    fn check_decoding_speed(self: &Rc<Self>, st: &EngineState) {
        let (rendered, dropped) = self.engine().frame_counts();
        let (r0, d0) = self.frames_seen.replace((rendered, dropped));
        let playing = st.play_when_ready && !st.buffering && !st.ended && !self.sync_active.get();
        if !playing || rendered < r0 || dropped < d0 {
            self.slow_windows.set(0);
            return;
        }
        let (r, d) = (rendered - r0, dropped - d0);
        if r + d < 24 || d * 3 < r + d {
            self.slow_windows.set(0);
            return;
        }
        self.slow_windows.set(self.slow_windows.get() + 1);
        let Some(pb) = self.playback.borrow().clone() else { return };
        if self.slow_windows.get() < 3 || self.tried_fallback.get() || pb.offline || pb.is_transcoding() {
            return;
        }
        diag::log("too-slow", &format!("action=transcode pos={}s shown={r} dropped={d} {}", st.position_ms / 1000, self.engine().diag_stats()));
        self.tried_fallback.set(true);
        self.slow_windows.set(0);
        self.set_notice(t("This video is too heavy for this phone - transcoding"));
        self.reload(pb.audio_index, Some(pb.subtitle_index.unwrap_or(-1)), true);
    }

    /// Every 10 s while a video is loaded: a line in the diagnostics log.
    fn diag_tick(self: &Rc<Self>, st: &EngineState) {
        let now = now_ms();
        let (t0, cpu0, bytes0) = self.diag_sample.get();
        if now - t0 < 10_000 {
            return;
        }
        let cpu = diag::cpu_ms();
        let bytes = proxy::BYTES.load(std::sync::atomic::Ordering::Relaxed);
        self.diag_sample.set((now, cpu, bytes));
        self.check_decoding_speed(st);
        let dt = (now - t0).max(1);
        diag::log(
            "stats",
            &format!(
                "pos={}s playing={} buffering={} cpu={}% net={}kbit/s temp={}C {}",
                st.position_ms / 1000,
                st.play_when_ready,
                st.buffering,
                (cpu - cpu0) * 100 / dt,
                (bytes.saturating_sub(bytes0) as i64) * 8 / dt,
                diag::cpu_temp().unwrap_or(0),
                self.engine().diag_stats()
            ),
        );
    }

    // ---------------------------------------------------------------- reports

    /// When the film last went on: see [downloads::Moved].
    fn moved_at(&self) -> i64 {
        let Some(id) = self.item.borrow().as_ref().map(|i| i.id.clone()) else { return wall_ms() };
        let st = self.engine().state();
        self.moved.borrow_mut().see(&id, st.play_when_ready && !st.ended, st.position_ms, wall_ms())
    }

    fn current_report(&self) -> Option<ProgressReport> {
        let pb = self.playback.borrow().clone()?;
        let it = self.item.borrow().clone()?;
        let st = self.engine().state();
        Some(ProgressReport {
            item_id: it.id,
            media_source_id: pb.source.id.clone(),
            play_session_id: pb.play_session_id.clone(),
            position_ticks: ms_to_ticks(st.position_ms),
            is_paused: !st.play_when_ready,
            play_method: pb.play_method.clone(),
            audio_stream_index: pb.audio_index,
            subtitle_stream_index: Some(pb.subtitle_index.unwrap_or(-1)),
            live_stream_id: pb.source.live_stream_id.clone(),
            playback_rate: st.speed,
            is_muted: self.engine().muted(),
            volume_level: Some(self.engine().volume()),
        })
    }

    /// Sends a report. A download watched offline is noted on the phone instead and sent later.
    fn report(&self, kind: Report) {
        let Some(r) = self.current_report() else { return };
        let pb = self.playback.borrow().clone();
        let offline = pb.as_ref().is_some_and(|p| p.offline);
        let runtime = self.item.borrow().as_ref().and_then(|i| i.run_time_ticks).unwrap_or(0);
        let played = runtime > 0 && r.position_ticks as f64 >= runtime as f64 * 0.9;
        // ("Started" isn't a place yet.)
        let place = if kind == Report::Start { None } else { downloads::place(&r.item_id, r.position_ticks, played, self.moved_at()) };
        if let Some(p) = place.as_ref().filter(|_| offline && kind == Report::Stopped) {
            downloads::stopped_at(p);
        }
        if let Some(p) = place.as_ref().filter(|_| offline && kind == Report::Progress && !r.is_paused) {
            downloads::plays_at(p);
        }
        let client = self.client();
        let Some(c) = client.filter(|_| !offline || net::is_online()) else {
            if let Some(p) = place.filter(|_| offline) {
                downloads::keep(p);
            }
            return;
        };
        if let Some(p) = place.clone().filter(|_| offline && kind == Report::Stopped) {
            downloads::keep_quietly(p);
        }
        let transcode_session = pb.as_ref().filter(|p| p.is_transcoding()).and_then(|p| p.play_session_id.clone());
        let live = pb.as_ref().and_then(|p| p.source.live_stream_id.clone());
        let asked = std::time::Instant::now();
        let id = r.item_id.clone();
        reports::send(kind, &r.item_id.clone(), async move {
            let c2 = c.clone();
            let ok = rt::run(async move {
                let res = match kind {
                    Report::Start => reports::in_time(c.report_start(&r)).await,
                    Report::Progress => reports::in_time(c.report_progress(&r)).await,
                    Report::Stopped => c.report_stopped(&r).await,
                };
                if let Err(e) = &res {
                    tracing::warn!("playback report failed: {e}");
                }
                res.is_ok()
            })
            .await;
            // Not in line: the next film doesn't wait for this.
            if kind == Report::Stopped && (transcode_session.is_some() || live.is_some()) {
                reports::beside(rt::run(async move {
                    if let Some(s) = transcode_session {
                        c2.stop_encoding(&s).await;
                    }
                    if let Some(l) = live {
                        c2.close_live_stream(&l).await;
                    }
                }));
            }
            match place {
                Some(p) if ok => downloads::arrived(&p),
                Some(p) if offline => downloads::keep(p),
                _ => {}
            }
            // (It had to wait: the pages asked too early, see report_stop.)
            if kind == Report::Stopped && asked.elapsed() > PAGES_ASK {
                crate::ui::events::emit(&id, None, None);
            }
        });
    }

    fn send_progress(&self) {
        if self.reported_start.get() {
            self.report(Report::Progress);
        }
    }

    fn report_stop(&self) {
        if !self.reported_start.replace(false) {
            return;
        }
        self.report(Report::Stopped);
        // What was watched shows on Home and the item's page straight away.
        if let Some(id) = self.item.borrow().as_ref().map(|i| i.id.clone()) {
            gtk::glib::timeout_add_local_once(PAGES_ASK, move || crate::ui::events::emit(&id, None, None));
        }
    }

    /// Closes the player (Back, the end, a "stop" from another device).
    pub fn close(&self) {
        if self.closed.replace(true) {
            return;
        }
        tracing::debug!("player: closing");
        self.finished.set(true);
        if self.sync_active.get() {
            rt::spawn_local(async { syncplay::set_ignore_wait(true).await });
        }
        self.report_stop();
        if self.playback.borrow().is_some() {
            diag::log("close", &format!("pos={}s {}", self.engine().state().position_ms / 1000, self.engine().diag_stats()));
        }
        self.engine().release();
        self.keep_awake(false);
        ACTIVE.with(|a| {
            let mut a = a.borrow_mut();
            if a.as_ref().is_some_and(|p| std::ptr::eq(p.as_ref(), self)) {
                *a = None;
            }
        });
        screen::hide(self);
        crate::data::socket::poke();
        crate::data::accounts::media_stopped();
    }
}

fn seg_key(s: &MediaSegment) -> String {
    s.id.clone().unwrap_or_else(|| format!("{}-{}", s.kind, s.start_ticks))
}

/// Index of the first chapter that starts after `pos` (ms), or None at the last one.
pub fn chapter_after(starts: &[i64], pos: i64) -> Option<usize> {
    starts.iter().position(|s| *s > pos + 500)
}

/// The chapter "previous chapter" goes to: the start of this one, or the one before when this one
/// began less than three seconds ago.
pub fn chapter_before(starts: &[i64], pos: i64) -> Option<usize> {
    if starts.is_empty() {
        return None;
    }
    let current = starts.iter().rposition(|s| *s <= pos).unwrap_or(0);
    Some(if pos - starts[current] < 3_000 && current > 0 { current - 1 } else { current })
}

/// Playback stands still: the engine's thread has hung in a seek or state change, or it should be
/// playing and neither the position nor the buffer moved for longer than the limit (a stream the
/// server converts gets more time: it has to start converting first).
fn stalled(active: bool, waiting: bool, stuck_ms: i64, idle_ms: i64, transcoding: bool) -> bool {
    let limit = if transcoding { STALL_TRANSCODE_MS } else { STALL_MS };
    active && (stuck_ms > STUCK_MS || (waiting && idle_ms > limit))
}

/// Why, for the diagnostics log and the choice of decoder: a hung engine, the network (it was
/// buffering), or a picture that froze.
fn stall_reason(stuck_ms: i64, buffering: bool) -> &'static str {
    if stuck_ms > STUCK_MS {
        "engine-busy"
    } else if buffering {
        "network"
    } else {
        "frozen"
    }
}

/// The hardware decoder got stuck on `stuck_on`: does `next` try it again? Once; each time costs the wait until the
/// watchdog sees it, so after the second one it's software until the player is closed.
fn hardware_again(hangs: u32, stuck_on: &str, next: &str) -> bool {
    hangs < 2 && !Item::same_id(stuck_on, next)
}

/// "The server converts it" is still open: not tried yet, not a download, not converted already.
fn can_fall_back(tried_fallback: bool, offline: bool, transcoding: bool) -> bool {
    !(tried_fallback || offline || transcoding)
}

/// Where to go on with it: at the place it has, or from the start when that is (nearly) the end.
fn resume_ms(item: &Item) -> i64 {
    let (at, runtime) = (item.position_ticks(), item.run_time_ticks.unwrap_or(0));
    if at > 0 && (runtime == 0 || (at as f64) < runtime as f64 * 0.95) { ticks_to_ms(at) } else { 0 }
}

/// What a stall leads to: the first one starts again where it was; the next lets the server convert
/// it when that is still open; after that the error screen with "Try again".
fn stall_action(step: u32, can_fall_back: bool) -> &'static str {
    if step == 0 {
        "restart"
    } else if can_fall_back {
        "transcode"
    } else {
        "give-up"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chain the README promises: start again, then the server converts it, then the error screen.
    #[test]
    fn stall_chain() {
        // Direct play from the server.
        assert_eq!(stall_action(0, can_fall_back(false, false, false)), "restart");
        assert_eq!(stall_action(1, can_fall_back(false, false, false)), "transcode");
        // Stuck in the hardware decoder: that video in software, the next one tries once more.
        assert!(hardware_again(1, "a", "b") && !hardware_again(1, "a", "A"));
        assert!(!hardware_again(2, "b", "c") && !hardware_again(2, "b", "b"));
        // The converted stream stalls too (it counts as tried, and is converted already).
        assert_eq!(stall_action(2, can_fall_back(true, false, true)), "give-up");
        // A download can't be converted, nor a stream that already is: restart once, then stop.
        for (offline, transcoding) in [(true, false), (false, true)] {
            assert_eq!(stall_action(0, can_fall_back(false, offline, transcoding)), "restart");
            assert_eq!(stall_action(1, can_fall_back(false, offline, transcoding)), "give-up");
        }
        // A playback error (not a stall) goes straight to the server's conversion, once.
        assert!(can_fall_back(false, false, false));
        assert!(!can_fall_back(true, false, false) && !can_fall_back(false, true, false) && !can_fall_back(false, false, true));
    }

    #[test]
    fn when_playback_counts_as_stuck() {
        // Nothing playing, or an error already on screen: never.
        assert!(!stalled(false, false, STUCK_MS + 1, STALL_MS + 1, false));
        // Paused by the user (not waiting): standing still is fine, a hung engine is not.
        assert!(!stalled(true, false, 0, 10 * STALL_MS, false));
        assert!(stalled(true, false, STUCK_MS + 1, 0, false));
        assert!(!stalled(true, false, STUCK_MS, 0, false));
        // Should be playing: the limit, and the longer one while the server converts.
        assert!(!stalled(true, true, 0, STALL_MS, false));
        assert!(stalled(true, true, 0, STALL_MS + 1, false));
        assert!(STALL_TRANSCODE_MS > STALL_MS);
        assert!(!stalled(true, true, 0, STALL_MS + 1, true));
        assert!(stalled(true, true, 0, STALL_TRANSCODE_MS + 1, true));
        // The reason decides whether the hardware decoder is given up (never for the network).
        assert_eq!(stall_reason(STUCK_MS + 1, true), "engine-busy");
        assert_eq!(stall_reason(0, true), "network");
        assert_eq!(stall_reason(0, false), "frozen");
    }

    #[test]
    fn chapters() {
        let s = [0, 60_000, 120_000];
        assert_eq!(chapter_after(&s, 30_000), Some(1));
        assert_eq!(chapter_after(&s, 130_000), None);
        assert_eq!(chapter_before(&s, 61_000), Some(0));
        assert_eq!(chapter_before(&s, 70_000), Some(1));
    }
}
