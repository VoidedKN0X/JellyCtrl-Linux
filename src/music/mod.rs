// SPDX-License-Identifier: GPL-3.0-only
//! Music (MusicController.kt, MusicService.kt, NowPlaying.kt): background playback with a queue,
//! shuffle and repeat, synced lyrics, the mini player and the Now playing screen, and media
//! controls for Phosh's lock screen, quick settings and Bluetooth through MPRIS.
//!
//! One GStreamer playbin (audio only) plays the queue; the next song is handed over just before the
//! current one ends, so albums play without gaps. Songs come from the server's universal audio
//! address (direct or converted to the music bitrate you chose) or from a download. The access
//! token goes in a request header, and only to the signed-in server. Music keeps its own copy of
//! the sign-in, so it carries on while JellyCtrl is locked.

pub mod hand;
pub mod place;
mod finger;
mod mpris;
mod ui;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use gst::prelude::*;
use gtk::glib;

use crate::api::Client;
use crate::api::library::ItemQuery;
use crate::api::models::{Item, ms_to_ticks, ticks_to_ms};
use crate::api::playback::ProgressReport;
use crate::data::reports::{self, Report};
use crate::data::{accounts, downloads, prefs};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::window::Window;
use hand::Hand;

pub use ui::{mini_height, mini_player, open_now_playing, open_panel};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

/// One song in the queue.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Unique in this queue (the same song can be in it twice).
    pub key: u64,
    pub item: Item,
    pub uri: String,
    pub art: Option<String>,
}

impl Entry {
    pub fn title(&self) -> String {
        self.item.name().to_string()
    }
    pub fn artist(&self) -> Option<String> {
        let a = self.item.artists.join(", ");
        if a.is_empty() { self.item.album_artist.clone() } else { Some(a) }
    }
}

/// What the screens show (MusicState).
#[derive(Clone, Debug, Default)]
pub struct State {
    pub item_id: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub art: Option<String>,
    pub playing: bool,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub queue: Vec<Entry>,
    pub index: usize,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub volume: i32,
    pub muted: bool,
}

impl State {
    pub fn has_media(&self) -> bool {
        self.item_id.is_some()
    }
}

struct Music {
    /// Only to ask for the position; everything it's told goes through `hand`.
    playbin: gst::Element,
    hand: Hand,
    _bus: gst::bus::BusWatchGuard,
    queue: Vec<Entry>,
    /// The order before shuffling, to go back to.
    original: Option<Vec<Entry>>,
    index: usize,
    repeat: Repeat,
    client: Client,
    /// Wanted: playing (vs paused).
    playing: bool,
    buffering: bool,
    ended: bool,
    reported: Option<String>,
    /// Where the reported song was when last looked at: once another one plays, the player only knows that one's place.
    last_place: i64,
    moved: downloads::Moved,
    /// Songs that couldn't be played one after the other: the first one's place in the queue, and how many.
    failed: Option<(usize, u32)>,
    last_report: i64,
    tick: Option<glib::SourceId>,
}

type Watcher = (glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn(&State)>);

thread_local! {
    static M: RefCell<Option<Music>> = const { RefCell::new(None) };
    static WATCHERS: RefCell<Vec<Watcher>> = const { RefCell::new(Vec::new()) };
}

/// Music is loaded and not finished (playing, or paused with a queue).
static RUNNING: AtomicBool = AtomicBool::new(false);
/// The client the source-setup signal adds the Authorization header for (streaming threads).
static AUTH: Mutex<Option<Client>> = Mutex::new(None);
/// The next song's address, handed to playbin just before the current one ends.
static NEXT_URI: Mutex<Option<String>> = Mutex::new(None);
/// playbin moved on to NEXT_URI by itself.
static ADVANCED: AtomicBool = AtomicBool::new(false);
static KEYS: AtomicU64 = AtomicU64::new(1);

fn now_ms() -> i64 {
    glib::monotonic_time() / 1000
}

fn toast(text: &str) {
    if let Some(w) = Window::current() {
        w.toast(text);
    }
}

fn with<T>(f: impl FnOnce(&mut Music) -> T) -> Option<T> {
    M.with(|m| m.borrow_mut().as_mut().map(f))
}

fn set_running(on: bool) {
    let was = RUNNING.swap(on, Ordering::SeqCst);
    if was && !on {
        // With the app locked, the sign-in was only kept in memory for playback.
        accounts::media_stopped();
    }
}

// ---------------------------------------------------------------- the pipeline

fn new_playbin() -> Option<gst::Element> {
    gst::init().ok()?;
    let pb = gst::ElementFactory::make("playbin").name("jellyctrl-music").build().ok()?;
    // Audio only: no video window, no subtitles.
    let _ = pb.set_property_from_str("flags", "audio+soft-volume");
    // The token as a header (never in the address), and only for the signed-in server.
    pb.connect("source-setup", false, |args| {
        let src = args[1].get::<gst::Element>().ok()?;
        crate::direct::source(&src);
        if src.find_property("extra-headers").is_some() && src.find_property("location").is_some() {
            let uri: Option<String> = src.property("location");
            if let (Some(u), Some(c)) = (uri, AUTH.lock().ok().and_then(|a| a.clone())) {
                let allowed = url::Url::parse(&u).map(|x| crate::api::cleartext_allowed(&x)).unwrap_or(false);
                if c.owns_url(&u) && allowed {
                    let s = gst::Structure::builder("extra-headers").field("Authorization", c.auth_header()).build();
                    src.set_property("extra-headers", &s);
                }
            }
        }
        if src.find_property("user-agent").is_some() {
            src.set_property("user-agent", format!("JellyCtrl/{} (Linux)", crate::api::VERSION));
        }
        None
    });
    // Gapless: the next song goes in just before this one ends.
    pb.connect("about-to-finish", false, |args| {
        let pb = args[0].get::<gst::Element>().ok()?;
        if let Some(u) = NEXT_URI.lock().ok().and_then(|mut n| n.take()) {
            pb.set_property("uri", &u);
            ADVANCED.store(true, Ordering::SeqCst);
        }
        None
    });
    Some(pb)
}

fn ensure() -> bool {
    if M.with(|m| m.borrow().is_some()) {
        return true;
    }
    let Some(client) = accounts::client() else {
        toast(t("Not signed in"));
        return false;
    };
    let Some(pb) = new_playbin() else {
        toast(t("This item can't be played"));
        return false;
    };
    let Some(hand) = Hand::new(&pb) else { return false };
    let bus = pb.bus().expect("bus");
    let Ok(guard) = bus.add_watch_local(|_, msg| {
        on_message(msg);
        glib::ControlFlow::Continue
    }) else {
        return false;
    };
    *AUTH.lock().unwrap() = Some(client.clone());
    M.with(|m| {
        m.replace(Some(Music {
            playbin: pb,
            hand,
            _bus: guard,
            queue: vec![],
            original: None,
            index: 0,
            repeat: Repeat::Off,
            client,
            playing: false,
            buffering: false,
            ended: false,
            reported: None,
            last_place: 0,
            moved: Default::default(),
            failed: None,
            last_report: 0,
            tick: None,
        }))
    });
    mpris::start();
    true
}

fn on_message(msg: &gst::Message) {
    use gst::MessageView;
    // Another song was asked for: what is still said is about the one before.
    if with(|m| m.hand.between()).unwrap_or(true) {
        return;
    }
    let ours = M.with(|x| x.borrow().as_ref().is_some_and(|mm| msg.src().is_some_and(|s| s == mm.playbin.upcast_ref::<gst::Object>())));
    match msg.view() {
        MessageView::StreamStart(_) => {
            if ADVANCED.swap(false, Ordering::SeqCst) {
                with(|m| {
                    m.hand.follows();
                    if let Some(n) = next_index(m.index, m.queue.len(), m.repeat) {
                        m.index = n;
                    }
                });
            }
            track_started();
        }
        MessageView::Eos(_) => {
            // The end of the queue.
            report_stop();
            with(|m| {
                m.ended = true;
                m.playing = false;
                m.hand.set_state(gst::State::Paused);
            });
            set_running(false);
            notify();
        }
        MessageView::Buffering(b) => {
            let pct = b.percent();
            with(|m| {
                if pct < 100 {
                    if !m.buffering && m.playing {
                        m.hand.set_state(gst::State::Paused);
                    }
                    m.buffering = true;
                } else {
                    m.buffering = false;
                    if m.playing {
                        m.hand.set_state(gst::State::Playing);
                    }
                }
            });
            notify();
        }
        MessageView::StateChanged(s) if ours => {
            if s.current() == gst::State::Playing || s.old() == gst::State::Playing {
                progress(true);
                notify();
            }
        }
        // A jump is done: the position shown is the new one, also while paused.
        MessageView::AsyncDone(_) if ours => {
            // (It plays.)
            with(|m| m.failed = None);
            notify();
        }
        MessageView::Error(e) => {
            tracing::warn!("music: {}", e.error());
            toast(t("This item can't be played"));
            // Skip a song that can't be played; stop at the end of the queue.
            let cur = with(|m| m.index).unwrap_or(0);
            let next = with(|m| next_index(m.index, m.queue.len(), if m.repeat == Repeat::One { Repeat::Off } else { m.repeat })).flatten();
            // (It was about the song that would have followed.)
            let ahead = ADVANCED.swap(false, Ordering::SeqCst);
            let (first, n) = with(|m| {
                let (first, n) = m.failed.unwrap_or((next.filter(|_| ahead).unwrap_or(cur), 0));
                m.failed = Some((first, n + 1));
                (first, n + 1)
            })
            .unwrap_or((cur, 1));
            match next {
                Some(i) if i != cur && n < FAILS => load(i, true),
                _ if n < FAILS => stop(),
                // One after the other: it isn't the songs, it's the server or the connection. The queue stays, and
                // playing goes on where it stopped.
                _ => {
                    report_stop();
                    with(|m| {
                        m.failed = None;
                        m.index = first.min(m.queue.len().saturating_sub(1));
                        m.playing = false;
                        m.ended = true;
                        m.hand.set_state(gst::State::Ready);
                    });
                    set_running(false);
                    notify();
                }
            }
        }
        _ => {}
    }
}

/// After this many songs in a row that can't be played it stops instead of trying the next.
const FAILS: u32 = 3;

fn next_index(index: usize, len: usize, repeat: Repeat) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match repeat {
        Repeat::One => Some(index),
        _ if index + 1 < len => Some(index + 1),
        Repeat::All => Some(0),
        Repeat::Off => None,
    }
}

/// What playbin gets after the current song (gapless), from the queue, index and repeat mode.
fn update_next() {
    let next = with(|m| next_index(m.index, m.queue.len(), m.repeat).and_then(|i| m.queue.get(i)).map(|e| e.uri.clone())).flatten();
    *NEXT_URI.lock().unwrap() = next;
}

/// Plays the queue's song at `index` from the start.
fn load(index: usize, play: bool) {
    let ok = with(|m| {
        let Some(e) = m.queue.get(index) else { return false };
        m.index = index;
        m.ended = false;
        m.playing = play;
        m.buffering = false;
        m.hand.load(e.uri.clone(), if play { gst::State::Playing } else { gst::State::Paused });
        true
    })
    .unwrap_or(false);
    ADVANCED.store(false, Ordering::SeqCst);
    if ok {
        set_running(true);
        update_next();
        start_tick();
    }
    notify();
}

/// A new song started: report the old one stopped and this one started.
fn track_started() {
    let current = with(|m| m.queue.get(m.index).map(|e| e.item.id.clone())).flatten();
    let reported = with(|m| m.reported.clone()).flatten();
    if current != reported {
        report_stop();
        if let Some(id) = current {
            with(|m| {
                m.reported = Some(id.clone());
                m.last_place = 0;
            });
            report(Report::Start, &id);
        }
    }
    update_next();
    notify();
}

/// The current play position in milliseconds. (Never asked of the player here: a sound service that hangs would hold
/// the whole app.)
pub fn position_ms() -> i64 {
    with(|m| m.hand.place.position(m.playing && !m.buffering && !m.ended)).flatten().unwrap_or(0)
}

fn duration_ms() -> i64 {
    with(|m| {
        m.hand
            .place
            .duration()
            .or_else(|| m.queue.get(m.index).and_then(|e| e.item.run_time_ticks).map(ticks_to_ms))
    })
    .flatten()
    .unwrap_or(0)
}

/// Where the song that is stopped now got to. [now] is the player's place, [last] the reported song's half a second ago
/// at most; [same]: the player still has that song. It ended by itself when it was that close to its end.
fn stopped_place(same: bool, now: i64, last: i64, runtime: Option<i64>) -> i64 {
    let at = if same { now.max(0) } else { last };
    match runtime {
        Some(end) if !same && end > 0 && at + 1500 >= end => end,
        _ => at,
    }
}

/// Sends a start / progress / stopped report for `item_id` to the server. A downloaded song played
/// offline keeps its position on the phone until the server can be reached.
fn report(kind: Report, item_id: &str) {
    let Some((client, paused, runtime, same, last)) = with(|m| {
        let same = m.queue.get(m.index).is_some_and(|e| e.item.id == item_id) && !m.hand.between();
        (m.client.clone(), !m.playing || m.ended, m.queue.iter().find(|e| e.item.id == item_id).and_then(|e| e.item.run_time_ticks), same, m.last_place)
    }) else {
        return;
    };
    let place = if kind == Report::Stopped { stopped_place(same, position_ms(), last, runtime.map(ticks_to_ms)) } else { position_ms().max(0) };
    // (A song that gave way to the next one played until now.)
    let at = with(|m| m.moved.see(item_id, !paused || !same, place, now_ms())).unwrap_or_else(now_ms);
    let r = ProgressReport {
        item_id: item_id.to_string(),
        media_source_id: Some(item_id.to_string()),
        play_method: "DirectPlay".into(),
        position_ticks: ms_to_ticks(place),
        is_paused: paused,
        playback_rate: 1.0,
        ..Default::default()
    };
    with(|m| m.last_report = now_ms());
    let id = item_id.to_string();
    let played = runtime.is_some_and(|rt| rt > 0 && r.position_ticks * 10 >= rt * 9);
    // ("Started" isn't a place yet.)
    let place = if kind == Report::Start { None } else { downloads::place(&id, r.position_ticks, played, at) };
    if let Some(p) = place.clone().filter(|_| kind == Report::Stopped && downloads::local_file(&id).is_some()) {
        downloads::stopped_at(&p);
        downloads::keep_quietly(p);
    }
    if let Some(p) = place.as_ref().filter(|_| kind == Report::Progress && !paused && downloads::local_file(&id).is_some()) {
        downloads::plays_at(p);
    }
    reports::send(kind, item_id, async move {
        let res = rt::run(async move {
            match kind {
                Report::Start => reports::in_time(client.report_start(&r)).await,
                Report::Progress => reports::in_time(client.report_progress(&r)).await,
                Report::Stopped => client.report_stopped(&r).await,
            }
        })
        .await;
        match &res {
            Ok(()) => tracing::debug!("music: {kind:?} report sent"),
            Err(e) => tracing::info!("music: {kind:?} report failed: {}", crate::ui::util::humanize(e)),
        }
        match place {
            Some(p) if res.is_ok() => downloads::arrived(&p),
            Some(p) if downloads::local_file(&id).is_some() => downloads::keep(p),
            _ => {}
        }
    });
}

fn progress(force: bool) {
    let id = with(|m| m.reported.clone()).flatten();
    if let Some(id) = id {
        let due = with(|m| now_ms() - m.last_report >= 10_000).unwrap_or(false);
        if force || due {
            report(Report::Progress, &id);
        }
    }
}

fn report_stop() {
    let id = with(|m| m.reported.clone()).flatten();
    if let Some(id) = id {
        report(Report::Stopped, &id);
        with(|m| m.reported = None);
    }
}

/// Twice a second while music is loaded: the position for the screens, a progress report every 10 s.
fn start_tick() {
    if with(|m| m.tick.is_some()).unwrap_or(true) {
        return;
    }
    let id = glib::timeout_add_local(std::time::Duration::from_millis(500), || {
        // Paused or stopped: no ticking (twice a second for nothing while paused); playing again
        // starts it again.
        if !RUNNING.load(Ordering::SeqCst) || !with(|m| m.playing).unwrap_or(false) {
            with(|m| m.tick = None);
            return glib::ControlFlow::Break;
        }
        {
            let now = position_ms();
            with(|m| {
                if !m.hand.between() && m.queue.get(m.index).is_some_and(|e| Some(&e.item.id) == m.reported.as_ref()) {
                    m.last_place = now;
                }
            });
            progress(false);
            // Nobody looks at the position while the window is closed.
            if crate::is_foreground() {
                notify();
            }
        }
        glib::ControlFlow::Continue
    });
    with(|m| m.tick = Some(id));
}

// ---------------------------------------------------------------- state for the screens

/// The current state.
pub fn state() -> State {
    let pos = position_ms();
    let dur = duration_ms();
    M.with(|m| {
        let m = m.borrow();
        let Some(m) = m.as_ref() else { return State::default() };
        let e = m.queue.get(m.index);
        State {
            item_id: e.map(|e| e.item.id.clone()),
            title: e.map(|e| e.title()),
            artist: e.and_then(|e| e.artist()),
            album: e.and_then(|e| e.item.album.clone()),
            art: e.and_then(|e| e.art.clone()),
            playing: m.playing && !m.ended,
            position_ms: pos,
            duration_ms: dur,
            queue: m.queue.clone(),
            index: m.index,
            shuffle: m.original.is_some(),
            repeat: m.repeat,
            volume: m.hand.volume().0,
            muted: m.hand.volume().1,
        }
    })
}

/// Calls `f` after every change (and twice a second while playing) while `owner` is alive.
pub fn watch(owner: &impl glib::prelude::IsA<gtk::Widget>, f: impl Fn(&State) + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    // The owner keeps `f` (it goes with the owner's screen, release.rs); the list only a weak reference.
    let f: Rc<dyn Fn(&State)> = Rc::new(f);
    let f = crate::ui::release::tie(owner, f);
    WATCHERS.with(|w| w.borrow_mut().push((weak, f)));
}

fn notify() {
    let s = state();
    let list: Vec<_> = WATCHERS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
        w.iter().filter_map(|(_, f)| f.upgrade()).collect()
    });
    for f in list {
        f(&s);
    }
    mpris::update(&s);
    crate::data::socket::poke();
}

// ---------------------------------------------------------------- building queues

fn entry(client: &Client, item: &Item) -> Entry {
    let uri = match crate::data::downloads::local_file(&item.id) {
        Some(p) => glib::filename_to_uri(&p, None).map(|u| u.to_string()).unwrap_or_default(),
        None => client.universal_audio_url(&item.id, prefs::load().music_bitrate_kbps as i64 * 1000),
    };
    Entry { key: KEYS.fetch_add(1, Ordering::SeqCst), item: item.clone(), uri, art: client.primary_image(item, 600) }
}

fn is_audio(i: &Item) -> bool {
    i.media_type.as_deref() == Some("Audio") || i.kind() == "Audio"
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// Albums, artists, playlists and genres as their songs.
async fn tracks_of(client: Client, item: Item, shuffle: bool) -> anyhow::Result<Vec<Item>> {
    let sort = if shuffle { strings(&["Random"]) } else { strings(&["Album", "ParentIndexNumber", "IndexNumber", "SortName"]) };
    let audio = strings(&["Audio"]);
    Ok(match item.kind() {
        "Audio" => vec![item],
        "Playlist" => client.playlist_items(&item.id).await?,
        "MusicArtist" => client.items(&ItemQuery { artist_ids: vec![item.id.clone()], include_item_types: audio, sort_by: sort, ..Default::default() }, 0, 1000).await?.items,
        "MusicGenre" => client.items(&ItemQuery { genres: item.name.clone().into_iter().collect(), include_item_types: audio, sort_by: sort, ..Default::default() }, 0, 1000).await?.items,
        _ => {
            let sort = if shuffle { sort } else { strings(&["ParentIndexNumber", "IndexNumber", "SortName"]) };
            client.items(&ItemQuery { parent_id: Some(item.id.clone()), include_item_types: audio, recursive: true, sort_by: sort, ..Default::default() }, 0, 2000).await?.items
        }
    })
}

/// Fetches on Tokio, then runs `then` on the main loop; errors become a toast.
fn fetch<T: Send + 'static>(fut: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static, then: impl FnOnce(T) + 'static) {
    rt::spawn_local(async move {
        match rt::run(fut).await {
            Ok(v) => then(v),
            Err(e) => toast(&crate::ui::util::humanize(&e)),
        }
    });
}

fn shuffled(mut v: Vec<Entry>) -> Vec<Entry> {
    use rand::seq::SliceRandom;
    v.shuffle(&mut rand::thread_rng());
    v
}

/// Whether starting `items` at `index` is something else than the song `now` or the `queue` it plays in.
fn is_something_else(now: Option<&str>, queue: &[&str], items: &[&str], index: usize) -> bool {
    items.get(index).copied() != now && items != queue
}

/// Something to play was chosen: a new queue. "Repeat one" was for the song before; it ends with it, unless that same
/// song or queue is started again.
fn start_queue(items: Vec<Item>, start: usize, shuffle: bool) {
    with(|m| {
        let ids = |q: &[Entry]| q.iter().map(|e| e.item.id.clone()).collect::<Vec<_>>();
        // (Shuffled: the order it was started in.)
        let queue = ids(m.original.as_deref().unwrap_or(&m.queue));
        let queue: Vec<&str> = queue.iter().map(String::as_str).collect();
        let new: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        let now = m.queue.get(m.index).map(|e| e.item.id.as_str());
        if m.repeat == Repeat::One && !new.is_empty() && is_something_else(now, &queue, &new, start) {
            m.repeat = Repeat::Off;
        }
    });
    set_queue(items, start, shuffle);
}

/// Replaces the queue and plays from `start`.
fn set_queue(items: Vec<Item>, start: usize, shuffle: bool) {
    if items.is_empty() || !ensure() {
        return;
    }
    report_stop();
    with(|m| {
        // A queue started now uses the sign-in in use now.
        if let Some(c) = accounts::client() {
            m.client = c.clone();
            *AUTH.lock().unwrap() = Some(c);
        }
        let list: Vec<Entry> = items.iter().map(|i| entry(&m.client, i)).collect();
        let start = start.min(list.len() - 1);
        if shuffle {
            let mut rest = list.clone();
            let first = rest.remove(start);
            let mut q = vec![first];
            q.extend(shuffled(rest));
            m.original = Some(list);
            m.queue = q;
            m.index = 0;
        } else {
            m.original = None;
            m.queue = list;
            m.index = start;
        }
    });
    let i = with(|m| m.index).unwrap_or(0);
    load(i, true);
}

/// Adds songs after the current one (`next`) or at the end; starts playing if nothing was loaded.
fn insert(items: Vec<Item>, next: bool) -> usize {
    let items: Vec<Item> = items.into_iter().filter(is_audio).collect();
    if items.is_empty() || !ensure() {
        return 0;
    }
    let n = items.len();
    let was_empty = with(|m| m.queue.is_empty() || m.ended).unwrap_or(true);
    if was_empty {
        set_queue(items, 0, false);
        return n;
    }
    with(|m| {
        let new: Vec<Entry> = items.iter().map(|i| entry(&m.client, i)).collect();
        let at = if next { (m.index + 1).min(m.queue.len()) } else { m.queue.len() };
        for (k, e) in new.iter().enumerate() {
            m.queue.insert(at + k, e.clone());
        }
        if let Some(o) = m.original.as_mut() {
            o.extend(new);
        }
    });
    update_next();
    notify();
    n
}

// ---------------------------------------------------------------- the interface the app uses

/// Music is loaded (playing, or paused with a queue).
pub fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

/// Stops and clears the queue (the mini player goes).
pub fn stop() {
    report_stop();
    let m = M.with(|m| m.borrow_mut().take());
    if let Some(m) = m {
        // (Dropping `m` ends the sound, on its own thread.)
        if let Some(id) = m.tick {
            id.remove();
        }
    }
    *NEXT_URI.lock().unwrap() = None;
    *AUTH.lock().unwrap() = None;
    set_running(false);
    notify();
    mpris::stop();
}

/// Plays one song, an album, an artist, a playlist… (Navigator.play for audio).
pub fn play_item(win: &Window, item: &Item) {
    play_container(win, item, false);
}

/// Plays `items` from `index`.
pub fn play_items(_win: &Window, items: Vec<Item>, index: usize, shuffle: bool) {
    let playable: Vec<Item> = items.iter().filter(|i| is_audio(i)).cloned().collect();
    // The index counted in the playable songs.
    let start = items.get(index).and_then(|it| playable.iter().position(|p| p.id == it.id)).unwrap_or(0);
    start_queue(playable, start, shuffle);
}

/// Plays an album, artist, playlist or music library (optionally shuffled).
pub fn play_container(_win: &Window, item: &Item, shuffle: bool) {
    let Some(client) = accounts::client() else { return toast(t("Not signed in")) };
    fetch(tracks_of(client, item.clone(), shuffle), move |tracks| {
        if tracks.is_empty() {
            toast(t("No tracks found"));
        } else {
            start_queue(tracks, 0, false);
        }
    });
}

/// Adds songs to the queue: right after the current one (`next`) or at the end.
pub fn add_to_queue(items: Vec<Item>, next: bool) {
    insert(items, next);
}

/// Adds a container's songs (album, artist, playlist) next or at the end.
pub fn enqueue_container(_win: &Window, item: &Item, next: bool) {
    let Some(client) = accounts::client() else { return toast(t("Not signed in")) };
    fetch(tracks_of(client, item.clone(), false), move |tracks| {
        let n = insert(tracks, next);
        if !next && n > 0 {
            toast(&f("Added {a0} to queue", &[("a0", &n)]));
        }
    });
}

/// An instant mix based on `item`.
pub fn instant_mix(_win: &Window, item: &Item) {
    let Some(client) = accounts::client() else { return toast(t("Not signed in")) };
    let id = item.id.clone();
    fetch(async move { client.instant_mix(&id, 100).await }, |mix| {
        if mix.is_empty() {
            toast(t("No instant mix available"));
        } else {
            start_queue(mix, 0, false);
        }
    });
}

pub fn set_playing(playing: bool) {
    let Some(ended) = with(|m| m.ended) else { return };
    if playing && ended {
        // Ended: the last song again from the start.
        let i = with(|m| m.index).unwrap_or(0);
        load(i, true);
        return;
    }
    with(|m| {
        m.playing = playing;
        if !m.buffering || !playing {
            m.hand.set_state(if playing { gst::State::Playing } else { gst::State::Paused });
        }
    });
    if playing {
        set_running(true);
        start_tick();
    }
    progress(true);
    notify();
}

pub fn toggle() {
    if let Some(p) = with(|m| m.playing && !m.ended) {
        set_playing(!p);
    }
}

pub fn seek_to(ms: i64) {
    let ok = with(|m| m.hand.seek(ms));
    if ok.is_some() {
        progress(true);
        notify();
        mpris::seeked(ms.max(0));
    }
}

pub fn next() {
    let n = with(|m| {
        if m.index + 1 < m.queue.len() {
            Some(m.index + 1)
        } else if m.repeat != Repeat::Off && !m.queue.is_empty() {
            Some(0)
        } else {
            None
        }
    })
    .flatten();
    if let Some(i) = n {
        report_stop();
        let playing = with(|m| m.playing || m.ended).unwrap_or(true);
        load(i, playing);
    }
}

pub fn previous() {
    if position_ms() > 3000 {
        seek_to(0);
        return;
    }
    let p = with(|m| if m.index > 0 { Some(m.index - 1) } else if m.repeat == Repeat::All && !m.queue.is_empty() { Some(m.queue.len() - 1) } else { None }).flatten();
    match p {
        Some(i) => {
            report_stop();
            let playing = with(|m| m.playing).unwrap_or(true);
            load(i, playing);
        }
        None => seek_to(0),
    }
}

/// Plays the queue's song at `index`.
pub fn skip_to(index: usize) {
    report_stop();
    load(index, true);
}

/// Removes the queue's song at `index` (not the one playing).
pub fn remove_at(index: usize) {
    with(|m| {
        if index >= m.queue.len() || index == m.index {
            return;
        }
        let e = m.queue.remove(index);
        if index < m.index {
            m.index -= 1;
        }
        if let Some(o) = m.original.as_mut() {
            o.retain(|x| x.key != e.key);
        }
    });
    update_next();
    notify();
}

/// Moves a song in the queue.
pub fn move_item(from: usize, to: usize) {
    with(|m| {
        if from >= m.queue.len() || to >= m.queue.len() || from == to {
            return;
        }
        let current = m.queue[m.index].key;
        let e = m.queue.remove(from);
        m.queue.insert(to, e);
        m.index = m.queue.iter().position(|x| x.key == current).unwrap_or(0);
    });
    update_next();
    notify();
}

pub fn set_shuffle(on: bool) {
    with(|m| {
        if on == m.original.is_some() || m.queue.is_empty() {
            return;
        }
        let current = m.queue[m.index].clone();
        if on {
            m.original = Some(m.queue.clone());
            let rest: Vec<Entry> = m.queue.iter().filter(|e| e.key != current.key).cloned().collect();
            let mut q = vec![current];
            q.extend(shuffled(rest));
            m.queue = q;
            m.index = 0;
        } else if let Some(o) = m.original.take() {
            m.index = o.iter().position(|e| e.key == current.key).unwrap_or(0);
            m.queue = o;
        }
    });
    update_next();
    notify();
}

pub fn toggle_shuffle() {
    let on = with(|m| m.original.is_some()).unwrap_or(false);
    set_shuffle(!on);
}

pub fn set_repeat(r: Repeat) {
    with(|m| m.repeat = r);
    update_next();
    notify();
}

/// Off → all → one → off (as Android).
pub fn cycle_repeat() {
    let r = with(|m| m.repeat).unwrap_or(Repeat::Off);
    set_repeat(match r {
        Repeat::Off => Repeat::All,
        Repeat::All => Repeat::One,
        Repeat::One => Repeat::Off,
    });
}

/// 0..=100.
pub fn set_volume(v: i32) {
    with(|m| m.hand.set_volume((v.clamp(0, 100) as f64) / 100.0));
    notify();
}

pub fn volume() -> i32 {
    with(|m| m.hand.volume().0).unwrap_or(100)
}

pub fn set_muted(on: bool) {
    with(|m| m.hand.set_muted(on));
    notify();
}

pub fn muted() -> bool {
    with(|m| m.hand.volume().1).unwrap_or(false)
}

/// The id of the song playing, if any.
pub fn current_item_id() -> Option<String> {
    with(|m| m.queue.get(m.index).map(|e| e.item.id.clone())).flatten()
}

#[cfg(test)]
mod tests {
    use super::{is_something_else, stopped_place};

    #[test]
    fn repeat_one_ends_when_something_else_is_started() {
        let album = ["a", "b", "c"];
        for (now, queue, items, index) in [
            (Some("b"), &album[..], &["x"][..], 0),
            (Some("b"), &album[..], &["x", "y"][..], 1),
            // One song of the album by itself is another queue.
            (Some("b"), &album[..], &["c"][..], 0),
            (None, &[][..], &album[..], 0),
        ] {
            assert!(is_something_else(now, queue, items, index), "{items:?}");
        }
        // The same song again, or another one of the same queue.
        assert!(!is_something_else(Some("b"), &album, &["b"], 0));
        assert!(!is_something_else(Some("b"), &album, &["x", "b"], 1));
        assert!(!is_something_else(Some("b"), &album, &album, 2));
    }

    #[test]
    fn a_song_that_ends_by_itself_stops_at_its_end() {
        // The next one plays already (place 0): the last place of the one that ended counts.
        assert_eq!(stopped_place(false, 40, 29_600, Some(30_000)), 30_000);
        assert_eq!(stopped_place(false, 0, 12_000, Some(30_000)), 12_000);
        assert_eq!(stopped_place(false, 0, 12_000, None), 12_000);
        // Stopped or skipped by hand: the player's own place.
        assert_eq!(stopped_place(true, 7_000, 6_600, Some(30_000)), 7_000);
    }
}
