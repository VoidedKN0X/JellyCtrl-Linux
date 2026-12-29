// SPDX-License-Identifier: GPL-3.0-only
//! The playback engine (PlayerEngine.kt, Media3Engine.kt, MpvEngine.kt): one GStreamer playbin
//! drawing into a gtk4paintablesink. gst-libav, the V4L2 stateless decoders and the parsers on the
//! phone play nearly every format, like mpv on Android; text subtitles are drawn by textoverlay
//! (size and colour from the settings), ASS by assrender, PGS/DVD as pictures.
//!
//! Video is decoded by the phone's hardware (V4L2 stateful decoders, Qualcomm iris: v4l2h264dec,
//! v4l2h265dec, v4l2vp9dec) when it can: an 18 Mbit/s 1080p HEVC film takes under a core that way
//! instead of one and a half. With seeks and resume points on the engine's own thread and the
//! first picture not shown before the resume seek, they seek reliably (41 random seeks in a row
//! on the phone, each done in under 2 s; 1.0.4 turned them off because they hung there). An engine that still gets stuck is replaced by one that decodes in software (gst-libav, dav1d,
//! libvpx) for the rest of that video. JELLYCTRL_HW_DECODE=0 always decodes in software.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gst::prelude::*;
use gtk::gdk;
use gtk::glib;

use crate::music::hand::Hand;
use crate::music::place::Jump;
use super::resolver::{ExternalSub, SubSelection};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineState {
    pub position_ms: i64,
    pub duration_ms: i64,
    pub play_when_ready: bool,
    pub buffering: bool,
    pub ended: bool,
    pub error: Option<String>,
    pub speed: f64,
    /// How full the network buffer is (0..=100).
    pub buffer_percent: i32,
}

/// What to load.
#[derive(Clone, Debug)]
pub struct LoadRequest {
    pub url: String,
    pub start_ms: i64,
    pub external_subs: Vec<ExternalSub>,
    pub audio_ordinal: Option<i32>,
    pub subtitle: SubSelection,
    pub paused: bool,
    pub speed: f64,
}

const FLAG_TEXT: u32 = 0x4;
const NET_BUFFER_NS: i64 = 30_000_000_000;
const NET_BUFFER_BYTES: i32 = 96 * 1024 * 1024;
/// Playback starts (and goes on after running dry) once this share of the buffer is filled (3 s),
/// and pauses to buffer only when it's nearly empty.
const NET_HIGH_WATERMARK: f64 = 0.10;
const NET_LOW_WATERMARK: f64 = 0.01;

/// A separate subtitle file, read here on the engine's thread and handed to GStreamer from memory: by itself it would
/// hold the film up until the server has sent it, however long that takes. `.ass` files come as .srt (ass.rs: GStreamer
/// reads no such files), all others as they are, so it tells formats and letters apart as it does from an address.
/// None when it can't be read (in time) or has nothing to show, and at once when another load took over.
fn subtitle_file(url: &str, ass: bool, generation: u64, mut newest: tokio::sync::watch::Receiver<u64>) -> Option<(std::fs::File, String)> {
    debug_assert!(!glib::MainContext::default().is_owner(), "not on the window's thread");
    let bytes = if url.starts_with("file:") {
        use std::io::Read;
        let mut b = vec![];
        std::fs::File::open(glib::filename_from_uri(url).ok()?.0).ok()?.take(super::ass::MAX_BYTES as u64 + 1).read_to_end(&mut b).ok()?;
        b
    } else {
        // (Through the relay, proxy.rs. Shorter than STUCK_MS: the engine isn't stuck meanwhile.)
        let read = async {
            let mut r = crate::api::http().get(url).send().await.ok()?.error_for_status().ok()?;
            let mut b = vec![];
            while let Some(c) = r.chunk().await.ok()? {
                b.extend_from_slice(&c);
                if b.len() > super::ass::MAX_BYTES {
                    return None;
                }
            }
            Some(b)
        };
        crate::rt::rt().block_on(async {
            tokio::select! {
                r = tokio::time::timeout(std::time::Duration::from_secs(8), read) => r.ok().flatten(),
                _ = newest.wait_for(|g| *g != generation) => None,
            }
        })?
    };
    let t = std::time::Instant::now();
    let text = if ass { super::ass::in_memory(&bytes) } else { has_times(&bytes).then(|| in_memory(&bytes)).flatten() };
    super::diag::log("subtitle-text", &format!("bytes={} shown={} ms={}", bytes.len(), text.is_some(), t.elapsed().as_millis()));
    text
}

/// Whether there is anything in it that can be a line with a time: the arrow of .srt and .vtt, or the start of a format
/// without one ("{25}{50}", "[25][50]", "<SAMI>", "0:00:01:text"). In any encoding: only the ASCII letters are looked at.
fn has_times(bytes: &[u8]) -> bool {
    let ascii: Vec<u8> = bytes.iter().copied().filter(|b| *b != 0).collect();
    let start = ascii.strip_prefix(b"\xef\xbb\xbf").or(ascii.strip_prefix(b"\xff\xfe")).or(ascii.strip_prefix(b"\xfe\xff")).unwrap_or(&ascii).trim_ascii_start();
    ascii.windows(3).any(|w| w == b"-->")
        || start.starts_with(b"{") || start.starts_with(b"[")
        || start.get(..5).is_some_and(|w| w.eq_ignore_ascii_case(b"<sami"))
        || start.first().is_some_and(u8::is_ascii_digit) && start.iter().take(12).filter(|b| **b == b':').count() >= 2
}

/// These bytes as a file that exists in memory only, with the address to play it from (as ass.rs does it).
fn in_memory(bytes: &[u8]) -> Option<(std::fs::File, String)> {
    use std::io::Write;
    use std::os::fd::{AsRawFd, FromRawFd};
    unsafe extern "C" {
        fn memfd_create(name: *const std::ffi::c_char, flags: std::ffi::c_uint) -> std::ffi::c_int;
    }
    // SAFETY: a constant name and MFD_CLOEXEC; the descriptor is checked and belongs to the File alone.
    let mut f = unsafe {
        let fd = memfd_create(c"subtitles".as_ptr(), 1);
        if fd < 0 {
            return None;
        }
        std::fs::File::from_raw_fd(fd)
    };
    f.write_all(bytes).ok()?;
    let at = format!("file:///proc/self/fd/{}", f.as_raw_fd());
    Some((f, at))
}

fn is_ass(codec: Option<&str>) -> bool {
    codec.is_some_and(|c| c.eq_ignore_ascii_case("ass") || c.eq_ignore_ascii_case("ssa"))
}

/// The engine's thread stopped what played before: the main loop starts the new address (going
/// from NULL needs the main loop: gtk4paintablesink waits for it there), then lets the thread go on.
struct Start {
    generation: u64,
    uri: String,
    suburi: Option<String>,
    /// The chosen subtitle file couldn't be read (in time).
    missing: bool,
    flags: Option<(u32, glib::Type)>,
    offset: i64,
    done: std::sync::mpsc::Sender<()>,
}

pub struct Engine {
    playbin: gst::Element,
    /// The engine's thread, and where it is in the film. State changes, seeks and track switches go there, never to
    /// the main loop: the V4L2 decoders can block until GTK hands back the frames it shows, which it can only do from
    /// the main loop (that was a frozen window for good). A seek waits for the one before it. None: closed.
    hand: RefCell<Option<Hand>>,
    /// The gtk4paintablesink (inside glsinkbin when there's GL).
    sink: gst::Element,
    paintable: gdk::Paintable,
    state: RefCell<EngineState>,
    on_change: RefCell<Option<Rc<dyn Fn()>>>,
    req: RefCell<Option<LoadRequest>>,
    /// Seek to this once the pipeline is ready (ms).
    pending_seek: Cell<Option<i64>>,
    /// The start seek (the gate's, which Hand doesn't know of) is on its way: until this goes, the place is where it leads.
    starting: RefCell<Option<(i64, Jump)>>,
    /// The load that the pipeline was started for; 0 until it is.
    started: Cell<u64>,
    pending_tracks: Cell<bool>,
    /// The tracks were chosen while it's paused: they are switched once it plays.
    tracks_wait: Cell<bool>,
    /// The sound and text tracks playbin was last told, by its own numbers.
    switched: Cell<(Option<i32>, Option<i32>)>,
    selection: Cell<SubSelection>,
    audio_ordinal: Cell<Option<i32>>,
    /// The external subtitle loaded as suburi (playbin takes one at a time).
    loaded_external: Cell<Option<i32>>,
    subtitles_missing: Cell<bool>,
    /// The subtitle file that plays now, in memory: it's gone when this is closed.
    sub_text: Arc<std::sync::Mutex<Option<std::fs::File>>>,
    overlays: RefCell<Vec<glib::WeakRef<gst::Element>>>,
    style: Cell<(f64, u32)>,
    delay_ms: Cell<i64>,
    is_live: Cell<bool>,
    buffering_pct: Cell<i32>,
    _bus: RefCell<Option<gst::bus::BusWatchGuard>>,
    starts: async_channel::Sender<Start>,
    load_gen: Cell<u64>,
    /// [load_gen] for the engine's thread while it reads a subtitle file; 0: closed.
    newest: tokio::sync::watch::Sender<u64>,
    /// For the diagnostics log: the decoders and converters playbin plugged in.
    elements: Arc<std::sync::Mutex<Vec<String>>>,
    /// Frames the sink reported late (QoS) since the load.
    qos_dropped: Cell<u64>,
    /// When buffering and the last seek started (monotonic ms, 0 = not), for the diagnostics log.
    buffering_since: Cell<i64>,
    seek_since: Cell<i64>,
    /// Whether it should be playing (read by queued state changes when they run).
    want_playing: Arc<std::sync::atomic::AtomicBool>,
    targets_queued: Arc<std::sync::atomic::AtomicUsize>,
    gate: Arc<super::hwgate::Gate>,
}

fn mono_ms() -> i64 {
    glib::monotonic_time() / 1000
}

/// Lets playbin pick the V4L2 hardware video decoders, or keeps it away from them (their rank,
/// read when the next video is plugged together; one video engine runs at a time).
fn set_hw_decoding(on: bool) {
    static RANKS: std::sync::OnceLock<Vec<(gst::ElementFactory, gst::Rank)>> = std::sync::OnceLock::new();
    let ranks = RANKS.get_or_init(|| {
        gst::Registry::get()
            .features_by_plugin("video4linux2")
            .into_iter()
            .filter_map(|f| f.downcast::<gst::ElementFactory>().ok())
            .filter(|ef| ef.klass().contains("Decoder") && ef.klass().contains("Video"))
            .map(|ef| {
                let r = ef.rank();
                (ef, r)
            })
            .collect()
    });
    for (ef, rank) in ranks {
        ef.set_rank(if on { *rank } else { gst::Rank::NONE });
    }
}

impl Engine {
    /// `hw`: the hardware video decoders may be used.
    pub fn new(hw: bool) -> anyhow::Result<Rc<Engine>> {
        // Set up with the first player, not with the app's first window (16 ms on the phone).
        gst::init()?;
        set_hw_decoding(hw);
        let playbin = gst::ElementFactory::make("playbin").build()?;
        let sink = gst::ElementFactory::make("gtk4paintablesink").build().map_err(|_| anyhow::anyhow!("gtk4paintablesink"))?;
        let paintable: gdk::Paintable = sink.property("paintable");
        // With a GL context the frames stay on the GPU.
        let gl = paintable.find_property("gl-context").is_some() && paintable.property::<Option<gdk::GLContext>>("gl-context").is_some();
        let video_sink = if gl {
            match gst::ElementFactory::make("glsinkbin").property("sink", &sink).build() {
                Ok(b) => b,
                Err(_) => sink.clone(),
            }
        } else {
            sink.clone()
        };
        playbin.set_property("video-sink", &video_sink);
        // (Every element: subtitles of their own have a source of their own.)
        playbin.connect("element-setup", false, |args| {
            crate::direct::source(&args[1].get::<gst::Element>().ok()?);
            None
        });
        // A deep network buffer: up to 30 s (at most 96 MB) of the stream is kept ahead, so a
        // Wi-Fi hiccup or a connection that has to be made again doesn't stop the picture. The
        // default (2 s, 2 MB: about 1 s of an 18 Mbit/s film) ran dry several times a minute.
        playbin.set_property("buffer-duration", NET_BUFFER_NS);
        playbin.set_property("buffer-size", NET_BUFFER_BYTES);
        let hand = Hand::new(&playbin).ok_or_else(|| anyhow::anyhow!("thread"))?;
        let (stx, srx) = async_channel::unbounded::<Start>();
        let e = Rc::new(Engine {
            playbin,
            hand: RefCell::new(Some(hand)),
            sink: sink.clone(),
            paintable,
            state: RefCell::new(EngineState { speed: 1.0, ..Default::default() }),
            on_change: RefCell::new(None),
            req: RefCell::new(None),
            pending_seek: Cell::new(None),
            starting: RefCell::new(None),
            started: Cell::new(0),
            pending_tracks: Cell::new(false),
            tracks_wait: Cell::new(false),
            switched: Cell::new((None, None)),
            selection: Cell::new(SubSelection::Off),
            audio_ordinal: Cell::new(None),
            loaded_external: Cell::new(None),
            subtitles_missing: Cell::new(false),
            sub_text: Arc::default(),
            overlays: RefCell::new(vec![]),
            style: Cell::new((1.0, 0xFFFFFF)),
            delay_ms: Cell::new(0),
            is_live: Cell::new(false),
            buffering_pct: Cell::new(100),
            _bus: RefCell::new(None),
            starts: stx,
            load_gen: Cell::new(0),
            newest: tokio::sync::watch::Sender::new(0),
            elements: Arc::new(std::sync::Mutex::new(vec![])),
            qos_dropped: Cell::new(0),
            buffering_since: Cell::new(0),
            seek_since: Cell::new(0),
            want_playing: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            targets_queued: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            gate: Arc::default(),
        });
        let weak = Rc::downgrade(&e);
        glib::MainContext::default().spawn_local(async move {
            while let Ok(st) = srx.recv().await {
                let Some(e) = weak.upgrade() else { break };
                // Only the newest load starts (an older one was replaced while it waited).
                if st.generation == e.load_gen.get() && e.hand.borrow().is_some() {
                    let pb = &e.playbin;
                    pb.set_property("uri", &st.uri);
                    pb.set_property("suburi", st.suburi);
                    // The film goes on without them, as with subtitles off, until they are chosen again.
                    if st.missing {
                        e.loaded_external.set(None);
                        if matches!(e.selection.get(), SubSelection::External(_)) {
                            e.selection.set(SubSelection::Off);
                            e.subtitles_missing.set(true);
                        }
                    }
                    set_flags(pb, if st.missing { e.text_flags() } else { st.flags });
                    if pb.find_property("text-offset").is_some() {
                        pb.set_property("text-offset", st.offset);
                    }
                    e.started.set(st.generation);
                    match pb.set_state(gst::State::Paused) {
                        Ok(gst::StateChangeSuccess::NoPreroll) => e.is_live.set(true),
                        Ok(_) => e.is_live.set(false),
                        Err(_) => e.state.borrow_mut().error = Some(crate::i18n::t("This file can't be played or transcoded for this device").into()),
                    }
                    e.changed();
                }
                let _ = st.done.send(());
            }
        });
        // Subtitle look: textoverlay elements appear inside playbin as it plugs things together.
        let (tx, rx) = async_channel::unbounded::<gst::Element>();
        if let Some(bin) = e.playbin.downcast_ref::<gst::Bin>() {
            let (elements, gate) = (e.elements.clone(), e.gate.clone());
            bin.connect_deep_element_added(move |_, _, el| {
                let name = el.factory().map(|f| f.name().to_string()).unwrap_or_default();
                let klass = el.factory().map(|f| f.klass().to_string()).unwrap_or_default();
                gate.added(el, &name, &klass);
                if name == "queue2" {
                    el.set_property("high-watermark", NET_HIGH_WATERMARK);
                    el.set_property("low-watermark", NET_LOW_WATERMARK);
                }
                if klass.contains("Decoder") || klass.contains("Demuxer") || name.contains("convert") || name == "queue2" || name.starts_with("v4l2") {
                    if let Ok(mut l) = elements.lock() {
                        if !l.contains(&name) {
                            l.push(name.clone());
                        }
                    }
                }
                if name == "textoverlay" || name == "subtitleoverlay" {
                    let _ = tx.try_send(el.clone());
                }
            });
        }
        let weak = Rc::downgrade(&e);
        glib::MainContext::default().spawn_local(async move {
            while let Ok(el) = rx.recv().await {
                let Some(e) = weak.upgrade() else { break };
                e.overlays.borrow_mut().push(el.downgrade());
                e.apply_style();
            }
        });
        let weak = Rc::downgrade(&e);
        let bus = e.playbin.bus().expect("bus");
        let guard = bus
            .add_watch_local(move |_, msg| {
                if let Some(e) = weak.upgrade() {
                    e.on_message(msg);
                }
                glib::ControlFlow::Continue
            })
            .ok();
        e._bus.replace(guard);
        Ok(e)
    }

    fn set_show_preroll(&self, on: bool) {
        if self.sink.find_property("show-preroll-frame").is_some() && self.sink.property::<bool>("show-preroll-frame") != on {
            self.sink.set_property("show-preroll-frame", on);
        }
    }

    /// Runs `job` on the engine's thread, after what was asked before.
    fn run(&self, job: impl FnOnce(&gst::Element) + Send + 'static) {
        if let Some(h) = self.hand.borrow().as_ref() {
            h.run(job);
        }
    }

    /// Goes to `ms` at `speed`, after the seek it's still at. ACCURATE: the position asked for, not the keyframe
    /// before it.
    fn seek(&self, speed: f64, ms: i64) {
        self.seek_since.set(mono_ms());
        if let Some(h) = self.hand.borrow().as_ref() {
            h.seek_with(ms, speed, gst::SeekFlags::ACCURATE);
        }
        // (Asked while it's still starting: this one takes the subtitle file along, which may not be sent to the start
        // any more.)
        self.starting.take();
    }

    /// Where it is, without waiting for the answer (place.rs).
    fn position(&self, playing: bool) -> Option<i64> {
        self.hand.borrow().as_ref().and_then(|h| h.place.position(playing))
    }

    /// How long the engine's thread has been stuck in one job (a state change or seek that
    /// doesn't come back), in ms; 0 when it isn't busy.
    pub fn stuck_ms(&self) -> i64 {
        self.hand.borrow().as_ref().map_or(0, |h| h.stuck_ms())
    }

    /// For the diagnostics log: the pipeline's state, the decoders in use, what reaches the
    /// screen (format and size) and the frames shown and dropped.
    pub fn diag_stats(&self) -> String {
        let (_, cur, pending) = self.playbin.state(gst::ClockTime::ZERO);
        let mut out = format!("state={cur:?}{} buffer={}%", if pending != gst::State::VoidPending { format!(">{pending:?}") } else { String::new() }, self.buffering_pct.get());
        if let Ok(l) = self.elements.lock() {
            out.push_str(&format!(" elements={}", l.join(",")));
        }
        if let Some(caps) = self.sink.static_pad("sink").and_then(|p| p.current_caps()) {
            if let Some(st) = caps.structure(0) {
                let fmt = st.get::<String>("format").unwrap_or_default();
                let mem = caps.features(0).map(|f| f.to_string().replace("memory:", "")).unwrap_or_default();
                out.push_str(&format!(" sinkcaps={fmt}/{}/{}x{}", mem, st.get::<i32>("width").unwrap_or(0), st.get::<i32>("height").unwrap_or(0)));
            }
        }
        if self.sink.find_property("stats").is_some() {
            let st: gst::Structure = self.sink.property("stats");
            out.push_str(&format!(" rendered={} dropped={}", st.get::<u64>("rendered").unwrap_or(0), st.get::<u64>("dropped").unwrap_or(0)));
        }
        out.push_str(&format!(" qos={}", self.qos_dropped.get()));
        out
    }

    /// Frames the video sink showed and dropped (late) since it last started.
    pub fn frame_counts(&self) -> (u64, u64) {
        if self.sink.find_property("stats").is_none() {
            return (0, 0);
        }
        let st: gst::Structure = self.sink.property("stats");
        (st.get::<u64>("rendered").unwrap_or(0), st.get::<u64>("dropped").unwrap_or(0))
    }

    /// A V4L2 hardware decoder is plugged in.
    pub fn uses_hw_decoder(&self) -> bool {
        self.elements.lock().map(|l| l.iter().any(|n| n.starts_with("v4l2"))).unwrap_or(false)
    }

    /// Standing in PAUSED although nothing is missing (buffer full, no seek on its way).
    pub fn paused_but_ready(&self) -> bool {
        let (_, cur, pending) = self.playbin.state(gst::ClockTime::ZERO);
        cur == gst::State::Paused && pending == gst::State::VoidPending && self.buffering_pct.get() >= 100 && self.pending_seek.get().is_none() && self.starting.borrow().is_none() && !self.is_live.get()
    }

    /// For tests: the engine's thread hangs for a minute, then the pipeline stops (as a hung
    /// decoder would leave it).
    pub fn test_hang(&self) {
        self.run(|pb| {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let _ = pb.set_state(gst::State::Null);
        });
        self.run(|_| {});
    }

    /// For tests: what Hand does when a seek doesn't end.
    pub fn test_again(&self) {
        // (There the seek that waits holds the place meanwhile.)
        let ms = self.state().position_ms;
        self.starting.replace(self.hand.borrow().as_ref().map(|h| (ms, h.place.jump(ms))));
        self.run(|pb| {
            let _ = pb.set_state(gst::State::Ready);
            let _ = pb.set_state(gst::State::Paused);
        });
    }

    /// For tests: what plays, as playbin says it.
    pub fn test_tracks(&self) -> String {
        let n = |p: &str| self.playbin.property::<i32>(p);
        let mut q = gst::query::Segment::new(gst::Format::Time);
        let rate = if self.playbin.query(&mut q) { q.result().0 } else { 0.0 };
        format!("sound {} of {}, text {} of {}, rate {rate}, {:?}", n("current-audio"), n("n-audio"), n("current-text"), n("n-text"), self.state())
    }

    /// For tests: a short buffering dip while the engine's thread is busy with something else
    /// for a moment (a state change, a track switch).
    pub fn test_dip(&self) {
        self.run(|_| std::thread::sleep(std::time::Duration::from_millis(300)));
        if let Some(bus) = self.playbin.bus() {
            let _ = bus.post(gst::message::Buffering::builder(5).src(&self.playbin).build());
            let _ = bus.post(gst::message::Buffering::builder(100).src(&self.playbin).build());
        }
    }

    pub fn paintable(&self) -> gdk::Paintable {
        self.paintable.clone()
    }

    pub fn set_on_change(&self, f: impl Fn() + 'static) {
        self.on_change.replace(Some(Rc::new(f)));
    }

    fn changed(&self) {
        let f = self.on_change.borrow().clone();
        if let Some(f) = f {
            f();
        }
    }

    pub fn state(&self) -> EngineState {
        let mut s = self.state.borrow().clone();
        if let Some(p) = self.position(s.play_when_ready && !s.buffering && !s.ended) {
            s.position_ms = p;
        }
        if let Some(d) = self.hand.borrow().as_ref().and_then(|h| h.place.duration()) {
            s.duration_ms = d;
        }
        if let Some(p) = self.pending_seek.get() {
            s.position_ms = p;
        }
        s.buffer_percent = self.buffering_pct.get();
        s
    }

    /// Loads `req` (stops what played before).
    pub fn load(&self, req: LoadRequest) {
        let generation = self.load_gen.get() + 1;
        self.load_gen.set(generation);
        self.newest.send_replace(generation);
        let newest = self.newest.subscribe();
        self.started.set(0);
        self.starting.take();
        self.overlays.borrow_mut().clear();
        let ext = match req.subtitle {
            SubSelection::External(i) => req.external_subs.iter().find(|s| s.jellyfin_index == i),
            _ => None,
        };
        let (uri, suburi) = (req.url.clone(), ext.map(|s| s.url.clone()));
        let ass = ext.is_some_and(|s| is_ass(s.codec.as_deref()));
        self.loaded_external.set(ext.map(|s| s.jellyfin_index));
        self.subtitles_missing.set(false);
        self.selection.set(req.subtitle);
        self.audio_ordinal.set(req.audio_ordinal);
        // (At another speed the very beginning goes through the gate too: its seek brings the speed.)
        let start_ms = if req.speed == 1.0 { req.start_ms } else { req.start_ms.max(1) };
        self.pending_seek.set(if start_ms > 0 { Some(start_ms) } else { None });
        // Starting further in: the first picture isn't shown before the seek there. GTK would hold
        // on to it, and the flush of a V4L2 decoder for that seek waits until it gets every picture
        // back, so the video stood still.
        self.set_show_preroll(start_ms <= 0);
        self.gate.want(start_ms > 0);
        self.pending_tracks.set(true);
        self.tracks_wait.set(false);
        self.switched.set((None, None));
        {
            let mut s = self.state.borrow_mut();
            *s = EngineState { play_when_ready: !req.paused, buffering: true, speed: req.speed, ..Default::default() };
        }
        self.buffering_pct.set(100);
        self.is_live.set(false);
        self.qos_dropped.set(0);
        self.buffering_since.set(0);
        self.seek_since.set(0);
        if let Ok(mut l) = self.elements.lock() {
            l.clear();
        }
        self.req.replace(Some(req));
        let flags = self.text_flags();
        let offset = self.delay_ms.get() * 1_000_000;
        let starts = self.starts.clone();
        let (gate, sub_text) = (self.gate.clone(), self.sub_text.clone());
        // (Stopping also forgets a seek that still waits.)
        if let Some(h) = self.hand.borrow().as_ref() {
            h.set_state(gst::State::Null);
        }
        self.run(move |_| {
            gate.stopped();
            // (A downloaded .srt is on this phone already: GStreamer reads it by itself.)
            let read = ass || suburi.as_deref().is_some_and(|u| !u.starts_with("file:"));
            let text = suburi.as_deref().filter(|_| read).and_then(|u| subtitle_file(u, ass, generation, newest));
            // (Not in time or not readable: the film without it. GStreamer would ask for the same file again, and hold
            // the film up until it comes.)
            let suburi = if read { text.as_ref().map(|(_, at)| at.clone()) } else { suburi };
            let missing = read && suburi.is_none();
            gate.with_file(suburi.is_some());
            if let Ok(mut t) = sub_text.lock() {
                *t = text.map(|(f, _)| f);
            }
            let (done, wait) = std::sync::mpsc::channel();
            if starts.send_blocking(Start { generation, uri, suburi, missing, flags, offset, done }).is_ok() {
                // Nothing else touches the pipeline until the main loop has started it.
                let _ = wait.recv();
            }
        });
        self.changed();
    }

    /// playbin's flags with text on or off for the current subtitle choice.
    fn text_flags(&self) -> Option<(u32, glib::Type)> {
        let flags = self.playbin.property_value("flags");
        let mut bits = flags.transform::<u32>().ok()?.get::<u32>().unwrap_or(0);
        if self.selection.get() == SubSelection::Off {
            bits &= !FLAG_TEXT;
        } else {
            bits |= FLAG_TEXT;
        }
        Some((bits, flags.type_()))
    }

    fn apply_tracks(&self) {
        let audio = self.audio_ordinal.get().filter(|a| *a >= 0 && *a < self.playbin.property::<i32>("n-audio"));
        let n_text: i32 = self.playbin.property("n-text");
        let text = text_track(self.selection.get(), self.file_text(), n_text);
        let flags = self.text_flags();
        // Not while it stays paused: GStreamer's switch waits for the next piece of the new track, and a jump before
        // that never comes back (seen with GStreamer 1.28.10, each time).
        let now = self.will_play();
        self.tracks_wait.set(!now);
        let (audio, text) = if now { (audio, text) } else { (None, None) };
        if now {
            self.switched.set((audio, text));
        }
        self.run(move |pb| {
            if let Some(a) = audio {
                pb.set_property("current-audio", a);
            }
            if let Some(t) = text {
                pb.set_property("current-text", t);
            }
            set_flags(pb, flags);
        });
    }

    /// Which text track is the subtitle file's. (playbin lists it with the film's own ones, as the first; the name of
    /// the stream tells what it came from.)
    fn file_text(&self) -> Option<i32> {
        self.loaded_external.get()?;
        let id = |signal: &str, i: i32| self.playbin.emit_by_name::<Option<gst::Pad>>(signal, &[&i]).and_then(|p| p.stream_id());
        let film = id("get-video-pad", 0).or_else(|| id("get-audio-pad", 0))?;
        (0..self.playbin.property::<i32>("n-text")).find(|i| id("get-text-pad", *i).is_some_and(|x| !same_source(&x, &film)))
    }

    /// A track was switched and playbin still says the one before, with the film paused by now (it comes with the next
    /// piece of the new one). A jump would never come back from there (seen with GStreamer 1.28.10, each time).
    fn between_tracks(&self) -> bool {
        let old = |name: &str, told: Option<i32>| told.is_some_and(|t| self.playbin.property::<i32>(name) != t);
        let (audio, text) = self.switched.get();
        let plays = self.will_play() && self.playbin.current_state() == gst::State::Playing;
        !plays && (old("current-audio", audio) || old("current-text", text))
    }

    fn on_message(&self, msg: &gst::Message) {
        use gst::MessageView;
        match msg.view() {
            MessageView::Eos(_) => {
                tracing::debug!("engine: end of stream at {} ms", self.state().position_ms);
                self.state.borrow_mut().ended = true;
                self.changed();
            }
            MessageView::Error(err) => {
                let text = crate::api::redact(&format!("{}", err.error()));
                tracing::warn!("playback error: {text} ({:?})", err.debug());
                self.state.borrow_mut().error = Some(text);
                self.changed();
            }
            MessageView::AsyncDone(_) => {
                let t = self.seek_since.replace(0);
                if t > 0 {
                    super::diag::log("seeked", &format!("to={}s took={}ms", self.state().position_ms / 1000, mono_ms() - t));
                }
                if let Some((ms, _)) = self.starting.take() {
                    let (gate, speed) = (self.gate.clone(), self.state.borrow().speed);
                    self.run(move |_| {
                        gate.seek_subtitles(speed, ms);
                    });
                }
                if self.pending_seek.get().is_none() {
                    self.set_show_preroll(true);
                }
                if self.pending_tracks.replace(false) {
                    self.apply_tracks();
                }
                if let Some(ms) = self.pending_seek.take() {
                    if self.restart_at(ms) {
                        return;
                    }
                    // (The picture from there is the first one to show, also when it stays paused.)
                    self.set_show_preroll(true);
                    let speed = self.state.borrow().speed;
                    self.seek(speed, ms);
                    return;
                }
                self.state.borrow_mut().buffering = false;
                self.update_target();
                self.changed();
            }
            MessageView::Application(m) if m.structure().is_some_and(|s| s.name() == super::hwgate::START) => {
                let Some(ms) = self.pending_seek.take() else {
                    self.gate.open();
                    return;
                };
                // Nothing from before the seek gets through the gate: the first picture is the right one, and is shown
                // also when it stays paused (setting this once it's there would be too late for it).
                self.set_show_preroll(true);
                self.starting.replace(self.hand.borrow().as_ref().map(|h| (ms, h.place.jump(ms))));
                self.seek_since.set(mono_ms());
                let (gate, speed) = (self.gate.clone(), self.state.borrow().speed);
                self.run(move |pb| {
                    let ok = gate.seek(pb, speed, ms);
                    super::diag::log("start-seek", &format!("to={}s accepted={ok}", ms / 1000));
                });
            }
            MessageView::Buffering(b) => {
                if self.is_live.get() {
                    return;
                }
                let pct = b.percent();
                if pct < 100 && self.buffering_since.get() == 0 {
                    self.buffering_since.set(mono_ms());
                } else if pct >= 100 && self.buffering_since.get() > 0 {
                    let mode = b.buffering_stats();
                    super::diag::log("buffered", &format!("took={}ms mode={:?} in={}kbit/s", mono_ms() - self.buffering_since.replace(0), mode.0, mode.1 / 1000 * 8));
                }
                self.buffering_pct.set(pct);
                self.state.borrow_mut().buffering = pct < 100;
                self.update_target();
                self.changed();
            }
            MessageView::StateChanged(sc) => {
                if sc.src().map(|s| s == &self.playbin).unwrap_or(false) {
                    if opened_again(sc.old(), sc.current()) && self.started.get() == self.load_gen.get() {
                        // Hand opened the film again because a seek didn't end. It knows nothing of the tracks and the
                        // gate: it's loaded here, at the place it was sent to.
                        super::diag::log("engine", "a seek didn't end: opened again");
                        self.load_at(self.state().position_ms);
                        return;
                    }
                    if sc.current() == gst::State::Playing {
                        self.state.borrow_mut().buffering = false;
                        if self.tracks_wait.get() {
                            self.apply_tracks();
                        }
                    }
                    // Settled somewhere else than wanted (a change raced with another): once more.
                    if sc.pending() == gst::State::VoidPending && sc.current() >= gst::State::Paused {
                        self.update_target();
                    }
                    self.changed();
                }
            }
            MessageView::Qos(_) => self.qos_dropped.set(self.qos_dropped.get() + 1),
            MessageView::StreamsSelected(_) | MessageView::StreamCollection(_) => {}
            _ => {}
        }
    }

    /// Nothing keeps it from playing now.
    fn will_play(&self) -> bool {
        let s = self.state.borrow();
        s.play_when_ready && self.pending_seek.get().is_none() && (self.buffering_pct.get() >= 100 || self.is_live.get()) && !s.ended
    }

    /// Playing or paused as wanted (paused while buffering).
    fn update_target(&self) {
        let s = self.state.borrow().clone();
        if s.error.is_some() {
            return;
        }
        // Not before the start position is reached: playing from 0 first would show (and hand GTK)
        // pictures from the wrong place.
        let playing = self.will_play();
        let want = if playing { gst::State::Playing } else { gst::State::Paused };
        self.want_playing.store(playing, Ordering::SeqCst);
        let (_, cur, pending) = self.playbin.state(gst::ClockTime::ZERO);
        let heading = if pending == gst::State::VoidPending { cur } else { pending };
        // A change that is still queued decides with the newest wish when it runs, so a quick
        // "pause" then "play" (a short buffering dip) can never leave it paused for good: the
        // pause used to be queued, the play skipped because the state hadn't changed yet.
        if heading == want && self.targets_queued.load(Ordering::SeqCst) == 0 {
            return;
        }
        self.targets_queued.fetch_add(1, Ordering::SeqCst);
        let wish = self.want_playing.clone();
        let queued = self.targets_queued.clone();
        self.run(move |pb| {
            queued.fetch_sub(1, Ordering::SeqCst);
            let want = if wish.load(Ordering::SeqCst) { gst::State::Playing } else { gst::State::Paused };
            let (_, cur, pending) = pb.state(gst::ClockTime::ZERO);
            let heading = if pending == gst::State::VoidPending { cur } else { pending };
            // Not while nothing is loaded (stopped, or the start failed).
            if heading != want && heading >= gst::State::Paused {
                let _ = pb.set_state(want);
            }
        });
    }

    pub fn play(&self) {
        {
            let mut s = self.state.borrow_mut();
            if s.ended {
                s.ended = false;
            }
            s.play_when_ready = true;
        }
        self.update_target();
        self.changed();
    }

    pub fn pause(&self) {
        self.state.borrow_mut().play_when_ready = false;
        self.update_target();
        self.changed();
    }

    pub fn seek_to(&self, ms: i64) {
        let ms = ms.max(0);
        self.state.borrow_mut().ended = false;
        let (_, cur, _) = self.playbin.state(gst::ClockTime::ZERO);
        if cur < gst::State::Paused || self.pending_seek.get().is_some() {
            self.gate.late();
            self.pending_seek.set(Some(ms));
            return;
        }
        if self.restart_at(ms) {
            return;
        }
        let speed = self.state.borrow().speed;
        self.seek(speed, ms);
        self.update_target();
        self.changed();
    }

    pub fn set_speed(&self, speed: f64) {
        self.state.borrow_mut().speed = speed;
        // Still starting: the start seek takes the speed along.
        if self.pending_seek.get().is_none() {
            // (While it plays, with the time since it was last heard; else it would go back a little.)
            let going = { let s = self.state.borrow(); s.play_when_ready && !s.buffering && !s.ended };
            if let Some(ms) = self.position(going).filter(|ms| !self.restart_at(*ms)) {
                self.seek(speed, ms);
            }
        }
        self.changed();
    }

    /// Goes to `ms` by starting this video again there, when a flushing seek could hang its decoder
    /// (hwgate.rs), or it's between two tracks; with the tracks and the speed as they are now.
    fn restart_at(&self, ms: i64) -> bool {
        if self.between_tracks() {
            self.load_at(ms);
            return true;
        }
        if !self.gate.risky() {
            return false;
        }
        if self.req.borrow().is_none() {
            return false;
        }
        // A small picture is decoded in software from here on (this video only: the next engine
        // sets the decoders' ranks again): its seeks are ordinary ones then, in a third of the time.
        if self.gate.small() {
            super::diag::log("decoder", "small picture: software from this seek on");
            set_hw_decoding(false);
        }
        self.load_at(ms);
        true
    }

    /// Loads this video again, to go on at `ms` with the tracks, the speed and playing or paused as they are now.
    fn load_at(&self, ms: i64) {
        let Some(req) = self.req.borrow().clone() else { return };
        let (paused, speed) = (!self.state.borrow().play_when_ready, self.state.borrow().speed);
        self.load(LoadRequest { start_ms: ms, paused, speed, audio_ordinal: self.audio_ordinal.get(), subtitle: self.selection.get(), ..req });
    }

    /// Whether the chosen subtitle file couldn't be read (said once).
    pub fn take_subtitles_missing(&self) -> bool {
        self.subtitles_missing.take()
    }

    pub fn select_audio(&self, ordinal: i32) {
        self.audio_ordinal.set(Some(ordinal));
        self.apply_tracks();
    }

    /// The film's own subtitles switch in place; to another file, or from a file to the film's own, it loads again at
    /// the same spot.
    pub fn select_subtitle(&self, sel: SubSelection) {
        self.selection.set(sel);
        match sel {
            SubSelection::External(i) if self.loaded_external.get() != Some(i) => self.load_at(self.state().position_ms),
            // (Next to a file the film's own ones may still show the file's lines, seen in 1 of 3 starts.)
            SubSelection::Embedded(_) if self.loaded_external.get().is_some() => self.load_at(self.state().position_ms),
            _ => self.apply_tracks(),
        }
    }

    /// Side-loads another subtitle file and switches to it.
    pub fn add_external_subtitle(&self, sub: ExternalSub) {
        let sel = SubSelection::External(sub.jellyfin_index);
        match self.req.borrow_mut().as_mut() {
            Some(req) => {
                req.external_subs.retain(|s| s.jellyfin_index != sub.jellyfin_index);
                req.external_subs.push(sub);
            }
            None => return,
        }
        self.selection.set(sel);
        self.load_at(self.state().position_ms);
    }

    /// Size (1 = normal) and colour (RGB) of text subtitles.
    pub fn set_subtitle_style(&self, scale: f64, rgb: u32) {
        self.style.set((scale, rgb));
        self.apply_style();
    }

    fn apply_style(&self) {
        let (scale, rgb) = self.style.get();
        let desc = format!("Sans Bold {}", (18.0 * scale).round().max(6.0));
        if self.playbin.find_property("subtitle-font-desc").is_some() {
            self.playbin.set_property("subtitle-font-desc", &desc);
        }
        let mut list = self.overlays.borrow_mut();
        list.retain(|w| w.upgrade().is_some());
        for w in list.iter() {
            if let Some(el) = w.upgrade() {
                if el.find_property("font-desc").is_some() {
                    el.set_property("font-desc", &desc);
                }
                if el.find_property("color").is_some() {
                    el.set_property("color", 0xFF00_0000u32 | rgb);
                }
                if el.find_property("draw-outline").is_some() {
                    el.set_property("draw-outline", true);
                }
            }
        }
    }

    /// Subtitles `ms` later (positive) or earlier.
    pub fn set_subtitle_delay(&self, ms: i64) {
        self.delay_ms.set(ms);
        if self.playbin.find_property("text-offset").is_some() {
            self.playbin.set_property("text-offset", ms * 1_000_000);
        }
    }

    pub fn supports_subtitle_delay(&self) -> bool {
        self.playbin.find_property("text-offset").is_some()
    }

    /// 0..=100.
    pub fn volume(&self) -> i32 {
        let v: f64 = self.playbin.property("volume");
        (v.clamp(0.0, 1.0) * 100.0).round() as i32
    }
    pub fn set_volume(&self, v: i32) {
        self.playbin.set_property("volume", (v.clamp(0, 100) as f64) / 100.0);
    }
    pub fn muted(&self) -> bool {
        self.playbin.property("mute")
    }
    pub fn set_muted(&self, m: bool) {
        self.playbin.set_property("mute", m);
    }

    /// Stops for good: the engine's thread shuts the pipeline down once it's done with what was
    /// asked before, so a decoder that takes its time to stop never holds up the window.
    pub fn release(&self) {
        self._bus.replace(None);
        self.on_change.replace(None);
        self.starting.take();
        self.newest.send_replace(0);
        self.hand.replace(None);
    }
}

/// The player went back to READY. A load of ours goes on to NULL at once, where the bus forgets that; so when it's
/// heard, Hand did it.
fn opened_again(old: gst::State, now: gst::State) -> bool {
    old == gst::State::Paused && now == gst::State::Ready
}

/// Whether two streams come from the same file: "<file>/<stream>".
fn same_source(a: &str, b: &str) -> bool {
    a.split('/').next() == b.split('/').next()
}

/// playbin's number for the chosen subtitles, with the subtitle file's own track at `file` between the film's.
fn text_track(sel: SubSelection, file: Option<i32>, count: i32) -> Option<i32> {
    match sel {
        SubSelection::Off => None,
        SubSelection::Embedded(i) => Some(if file.is_some_and(|f| f <= i) { i + 1 } else { i }).filter(|i| *i < count),
        SubSelection::External(_) => file,
    }
}

fn set_flags(pb: &gst::Element, flags: Option<(u32, glib::Type)>) {
    if let Some(v) = flags.and_then(|(bits, ty)| glib::Value::from(bits).transform_with_type(ty).ok()) {
        pb.set_property_from_value("flags", &v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_with_times_counts() {
        let srt = "1\n00:00:00,000 --> 00:00:01,000\n\u{c9}\u{e9}n\n\n";
        let u16 = |le: bool| srt.encode_utf16().flat_map(|c| if le { c.to_le_bytes() } else { c.to_be_bytes() }).collect::<Vec<u8>>();
        for (name, b) in [("srt", srt.as_bytes().to_vec()), ("cp1252", b"1\n00:00:00,000 --> 00:00:01,000\n\xc9\n".to_vec()), ("le", u16(true)), ("be", u16(false)), ("bom le", [vec![0xff, 0xfe], u16(true)].concat()),
            ("vtt", b"WEBVTT\n\n00:01.000 --> 00:02.000\nx\n".to_vec()), ("sub", b"\xef\xbb\xbf{1}{25}first|second\n".to_vec()), ("mpl2", b"[10][20]x\n".to_vec()), ("smi", b"\n<SAMI><BODY></BODY></SAMI>".to_vec()), ("tmplayer", b"00:00:01:text\n".to_vec())] {
            assert!(super::has_times(&b), "{name}");
        }
        let junk: Vec<u8> = (0..=255u8).cycle().take(10_240).collect();
        for b in [&b""[..], b"\n\n", b"404 page not found", b"<html><body>Bad gateway</body></html>", &junk] {
            assert!(!super::has_times(b), "{b:?}");
        }
    }

    #[test]
    fn a_file_in_memory_is_unchanged() {
        let b: Vec<u8> = (0..=255u8).cycle().take(100_000).collect();
        let (f, at) = super::in_memory(&b).unwrap();
        assert_eq!(std::fs::read(at.strip_prefix("file://").unwrap()).unwrap(), b);
        // Gone afterwards. (Another test that runs at the same time may get its number, so it's the file that counts.)
        use std::os::unix::fs::MetadataExt;
        let id = |m: std::fs::Metadata| (m.dev(), m.ino());
        let ours = f.metadata().map(id).unwrap();
        drop(f);
        assert!(std::fs::metadata(at.strip_prefix("file://").unwrap()).map_or(true, |m| id(m) != ours));
    }

    #[test]
    fn subtitles_by_playbins_numbers() {
        use SubSelection::*;
        // The film's own two, without a file.
        assert_eq!([Off, Embedded(0), Embedded(1), Embedded(2), External(7)].map(|s| text_track(s, None, 2)), [None, Some(0), Some(1), None, None]);
        // The file is listed first.
        assert_eq!([Off, Embedded(0), Embedded(1), Embedded(2), External(7)].map(|s| text_track(s, Some(0), 3)), [None, Some(1), Some(2), None, Some(0)]);
        // Or last, or between them.
        assert_eq!([Embedded(0), Embedded(1), External(7)].map(|s| text_track(s, Some(2), 3)), [Some(0), Some(1), Some(2)]);
        assert_eq!([Embedded(0), Embedded(1), External(7)].map(|s| text_track(s, Some(1), 3)), [Some(0), Some(2), Some(1)]);
        // As GStreamer 1.28 names them.
        assert!(same_source("d8d5/001:21", "d8d5/004:16") && !same_source("01b3", "d8d5/001:21"));
    }

    #[test]
    fn only_a_reopening_is_heard_as_one() {
        let parts = || {
            gst::init().ok()?;
            let line = gst::Pipeline::new();
            let (src, out) = (gst::ElementFactory::make("fakesrc").build().ok()?, gst::ElementFactory::make("fakesink").build().ok()?);
            line.add_many([&src, &out]).ok()?;
            src.link(&out).ok()?;
            Some(line)
        };
        let Some(line) = parts() else {
            eprintln!("not run: no fakesrc here");
            return;
        };
        let bus = line.bus().unwrap();
        let heard = || {
            let mut n = 0;
            while let Some(m) = bus.pop() {
                if let gst::MessageView::StateChanged(s) = m.view() {
                    n += (s.src().is_some_and(|x| x == &line) && opened_again(s.old(), s.current())) as u32;
                }
            }
            n
        };
        let to = |s: gst::State| {
            line.set_state(s).unwrap();
            line.state(gst::ClockTime::from_seconds(5)).0.unwrap();
        };
        // Started, played, stopped for the next load, started again.
        for s in [gst::State::Paused, gst::State::Playing, gst::State::Null, gst::State::Paused, gst::State::Playing] {
            to(s);
        }
        assert_eq!(heard(), 0);
        // Hand's way.
        to(gst::State::Ready);
        to(gst::State::Paused);
        assert_eq!(heard(), 1);
        // The load that follows leaves nothing behind.
        to(gst::State::Ready);
        to(gst::State::Null);
        assert_eq!(heard(), 0);
        to(gst::State::Null);
    }
}
