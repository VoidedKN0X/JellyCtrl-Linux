// SPDX-License-Identifier: GPL-3.0-only
//! The playback engine (PlayerEngine.kt, Media3Engine.kt, MpvEngine.kt): one GStreamer playbin
//! drawing into a gtk4paintablesink. gst-libav, the V4L2 stateless decoders and the parsers on the
//! phone play nearly every format, like mpv on Android; text subtitles are drawn by textoverlay
//! (size and colour from the settings), ASS by assrender, PGS/DVD as pictures.
//!
//! Video is decoded in software (gst-libav, dav1d, libvpx): the phone's V4L2 stateful decoders
//! (Qualcomm iris: v4l2h264dec, v4l2h265dec, v4l2vp9dec) never come back from a flushing seek
//! there, so every resume point and every seek left the picture standing still with the spinner
//! for good. JELLYCTRL_HW_DECODE=1 lets playbin pick them again (for testing).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use gst::prelude::*;
use gtk::gdk;
use gtk::glib;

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
}

const FLAG_TEXT: u32 = 0x4;

/// Work on the pipeline, done in order on the engine's own thread.
type Job = Box<dyn FnOnce(&gst::Element) + Send>;

/// The engine's thread stopped what played before: the main loop starts the new address (going
/// from NULL needs the main loop: gtk4paintablesink waits for it there), then lets the thread go on.
struct Start {
    generation: u64,
    uri: String,
    suburi: Option<String>,
    flags: Option<(u32, glib::Type)>,
    offset: i64,
    done: std::sync::mpsc::Sender<()>,
}

pub struct Engine {
    playbin: gst::Element,
    /// The gtk4paintablesink (inside glsinkbin when there's GL).
    sink: gst::Element,
    paintable: gdk::Paintable,
    state: RefCell<EngineState>,
    on_change: RefCell<Option<Rc<dyn Fn()>>>,
    req: RefCell<Option<LoadRequest>>,
    /// Seek to this once the pipeline is ready (ms).
    pending_seek: Cell<Option<i64>>,
    /// A seek on its way (ms): the position until it lands.
    seeking_to: Cell<Option<i64>>,
    pending_tracks: Cell<bool>,
    selection: Cell<SubSelection>,
    audio_ordinal: Cell<Option<i32>>,
    /// The external subtitle loaded as suburi (playbin takes one at a time).
    loaded_external: Cell<Option<i32>>,
    overlays: RefCell<Vec<glib::WeakRef<gst::Element>>>,
    style: Cell<(f64, u32)>,
    delay_ms: Cell<i64>,
    is_live: Cell<bool>,
    buffering_pct: Cell<i32>,
    _bus: RefCell<Option<gst::bus::BusWatchGuard>>,
    /// State changes, seeks and track switches go to the engine's thread, never the main loop:
    /// the V4L2 decoders can block there until GTK hands back the frames it shows, which it can
    /// only do from the main loop (that was a frozen window for good).
    jobs: RefCell<Option<std::sync::mpsc::Sender<Job>>>,
    starts: async_channel::Sender<Start>,
    load_gen: Cell<u64>,
    /// When the job the engine's thread is busy with started (monotonic ms; 0 = idle).
    job_since: Arc<AtomicI64>,
}

fn mono_ms() -> i64 {
    glib::monotonic_time() / 1000
}

/// Keeps playbin away from the V4L2 stateful video decoders (see the top of this file).
fn prefer_software_decoders() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if std::env::var_os("JELLYCTRL_HW_DECODE").is_some() {
            return;
        }
        let reg = gst::Registry::get();
        for f in reg.features_by_plugin("video4linux2") {
            if let Ok(ef) = f.downcast::<gst::ElementFactory>() {
                if ef.klass().contains("Decoder") && ef.klass().contains("Video") {
                    tracing::debug!("engine: not using {}", ef.name());
                    ef.set_rank(gst::Rank::NONE);
                }
            }
        }
    });
}

impl Engine {
    pub fn new() -> anyhow::Result<Rc<Engine>> {
        prefer_software_decoders();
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
        let (jtx, jrx) = std::sync::mpsc::channel::<Job>();
        let pb = playbin.clone();
        let job_since = Arc::new(AtomicI64::new(0));
        let busy = job_since.clone();
        std::thread::Builder::new().name("jellyctrl-player".into()).spawn(move || {
            while let Ok(job) = jrx.recv() {
                busy.store(mono_ms(), Ordering::SeqCst);
                job(&pb);
                busy.store(0, Ordering::SeqCst);
            }
            // Closed: stop for good (off the main loop too).
            let _ = pb.set_state(gst::State::Null);
        })?;
        let (stx, srx) = async_channel::unbounded::<Start>();
        let e = Rc::new(Engine {
            playbin,
            sink: sink.clone(),
            paintable,
            state: RefCell::new(EngineState { speed: 1.0, ..Default::default() }),
            on_change: RefCell::new(None),
            req: RefCell::new(None),
            pending_seek: Cell::new(None),
            seeking_to: Cell::new(None),
            pending_tracks: Cell::new(false),
            selection: Cell::new(SubSelection::Off),
            audio_ordinal: Cell::new(None),
            loaded_external: Cell::new(None),
            overlays: RefCell::new(vec![]),
            style: Cell::new((1.0, 0xFFFFFF)),
            delay_ms: Cell::new(0),
            is_live: Cell::new(false),
            buffering_pct: Cell::new(100),
            _bus: RefCell::new(None),
            jobs: RefCell::new(Some(jtx)),
            starts: stx,
            load_gen: Cell::new(0),
            job_since,
        });
        let weak = Rc::downgrade(&e);
        glib::MainContext::default().spawn_local(async move {
            while let Ok(st) = srx.recv().await {
                let Some(e) = weak.upgrade() else { break };
                // Only the newest load starts (an older one was replaced while it waited).
                if st.generation == e.load_gen.get() && e.jobs.borrow().is_some() {
                    let pb = &e.playbin;
                    pb.set_property("uri", &st.uri);
                    pb.set_property("suburi", st.suburi);
                    set_flags(pb, st.flags);
                    if pb.find_property("text-offset").is_some() {
                        pb.set_property("text-offset", st.offset);
                    }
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
            bin.connect_deep_element_added(move |_, _, el| {
                let name = el.factory().map(|f| f.name().to_string()).unwrap_or_default();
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
        if let Some(tx) = self.jobs.borrow().as_ref() {
            let _ = tx.send(Box::new(job));
        }
    }

    /// How long the engine's thread has been stuck in one job (a state change or seek that
    /// doesn't come back), in ms; 0 when it isn't busy.
    pub fn stuck_ms(&self) -> i64 {
        match self.job_since.load(Ordering::SeqCst) {
            0 => 0,
            t => (mono_ms() - t).max(0),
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
        if let Some(p) = self.playbin.query_position::<gst::ClockTime>() {
            s.position_ms = p.mseconds() as i64;
        }
        if let Some(d) = self.playbin.query_duration::<gst::ClockTime>() {
            s.duration_ms = d.mseconds() as i64;
        }
        if let Some(p) = self.pending_seek.get().or(self.seeking_to.get()) {
            s.position_ms = p;
        }
        s.buffer_percent = self.buffering_pct.get();
        s
    }

    /// Loads `req` (stops what played before).
    pub fn load(&self, req: LoadRequest) {
        let generation = self.load_gen.get() + 1;
        self.load_gen.set(generation);
        self.seeking_to.set(None);
        self.overlays.borrow_mut().clear();
        let ext = match req.subtitle {
            SubSelection::External(i) => req.external_subs.iter().find(|s| s.jellyfin_index == i),
            _ => None,
        };
        let (uri, suburi) = (req.url.clone(), ext.map(|s| s.url.clone()));
        self.loaded_external.set(ext.map(|s| s.jellyfin_index));
        self.selection.set(req.subtitle);
        self.audio_ordinal.set(req.audio_ordinal);
        self.pending_seek.set(if req.start_ms > 0 { Some(req.start_ms) } else { None });
        // Starting further in: the first picture isn't shown before the seek there. GTK would hold
        // on to it, and the flush of a V4L2 decoder for that seek waits until it gets every picture
        // back, so the video stood still.
        self.set_show_preroll(req.start_ms <= 0);
        self.pending_tracks.set(true);
        {
            let mut s = self.state.borrow_mut();
            *s = EngineState { play_when_ready: !req.paused, buffering: true, speed: 1.0, ..Default::default() };
        }
        self.buffering_pct.set(100);
        self.is_live.set(false);
        self.req.replace(Some(req));
        let flags = self.text_flags();
        let offset = self.delay_ms.get() * 1_000_000;
        let starts = self.starts.clone();
        self.run(move |pb| {
            let _ = pb.set_state(gst::State::Null);
            let (done, wait) = std::sync::mpsc::channel();
            if starts.send_blocking(Start { generation, uri, suburi, flags, offset, done }).is_ok() {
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
        let text = match self.selection.get() {
            SubSelection::Off => None,
            SubSelection::Embedded(i) => Some(i).filter(|i| *i < n_text),
            SubSelection::External(_) => Some(n_text - 1).filter(|i| *i >= 0),
        };
        let flags = self.text_flags();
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
                self.seeking_to.set(None);
                if self.pending_seek.get().is_none() {
                    self.set_show_preroll(true);
                }
                if self.pending_tracks.replace(false) {
                    self.apply_tracks();
                }
                if let Some(ms) = self.pending_seek.take() {
                    self.seeking_to.set(Some(ms));
                    // ACCURATE like every other seek: the resume point, not the keyframe before it.
                    self.run(move |pb| {
                        let _ = pb.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::ClockTime::from_mseconds(ms.max(0) as u64));
                    });
                    return;
                }
                self.state.borrow_mut().buffering = false;
                self.update_target();
                self.changed();
            }
            MessageView::Buffering(b) => {
                if self.is_live.get() {
                    return;
                }
                let pct = b.percent();
                self.buffering_pct.set(pct);
                self.state.borrow_mut().buffering = pct < 100;
                self.update_target();
                self.changed();
            }
            MessageView::StateChanged(sc) => {
                if sc.src().map(|s| s == &self.playbin).unwrap_or(false) {
                    if sc.current() == gst::State::Playing {
                        self.state.borrow_mut().buffering = false;
                    }
                    self.changed();
                }
            }
            MessageView::StreamsSelected(_) | MessageView::StreamCollection(_) => {}
            _ => {}
        }
    }

    /// Playing or paused as wanted (paused while buffering).
    fn update_target(&self) {
        let s = self.state.borrow().clone();
        if s.error.is_some() {
            return;
        }
        // Not before the start position is reached: playing from 0 first would show (and hand GTK)
        // pictures from the wrong place.
        let want = if s.play_when_ready && self.pending_seek.get().is_none() && (self.buffering_pct.get() >= 100 || self.is_live.get()) && !s.ended { gst::State::Playing } else { gst::State::Paused };
        let (_, cur, pending) = self.playbin.state(gst::ClockTime::ZERO);
        if cur != want && pending != want {
            self.run(move |pb| {
                let _ = pb.set_state(want);
            });
        }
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
            self.pending_seek.set(Some(ms));
            return;
        }
        let speed = self.state.borrow().speed;
        let pos = gst::ClockTime::from_mseconds(ms as u64);
        self.seeking_to.set(Some(ms));
        self.run(move |pb| {
            if (speed - 1.0).abs() < 0.001 {
                let _ = pb.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, pos);
            } else {
                let _ = pb.seek(speed, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::SeekType::Set, pos, gst::SeekType::None, gst::ClockTime::NONE);
            }
        });
        self.update_target();
        self.changed();
    }

    pub fn set_speed(&self, speed: f64) {
        self.state.borrow_mut().speed = speed;
        if let Some(p) = self.playbin.query_position::<gst::ClockTime>() {
            self.run(move |pb| {
                let _ = pb.seek(speed, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::SeekType::Set, p, gst::SeekType::None, gst::ClockTime::NONE);
            });
        }
        self.changed();
    }

    pub fn select_audio(&self, ordinal: i32) {
        self.audio_ordinal.set(Some(ordinal));
        self.run(move |pb| pb.set_property("current-audio", ordinal));
    }

    /// Embedded subtitles switch in place; another external file reloads at the same spot.
    pub fn select_subtitle(&self, sel: SubSelection) {
        if let SubSelection::External(i) = sel {
            if self.loaded_external.get() != Some(i) {
                let pos = self.state().position_ms;
                let req = self.req.borrow().clone();
                if let Some(mut req) = req {
                    req.subtitle = sel;
                    req.start_ms = pos;
                    req.paused = !self.state.borrow().play_when_ready;
                    req.audio_ordinal = self.audio_ordinal.get();
                    self.load(req);
                }
                return;
            }
        }
        self.selection.set(sel);
        self.apply_tracks();
    }

    /// Side-loads another subtitle file and switches to it.
    pub fn add_external_subtitle(&self, sub: ExternalSub) {
        let pos = self.state().position_ms;
        let req = self.req.borrow().clone();
        if let Some(mut req) = req {
            req.external_subs.retain(|s| s.jellyfin_index != sub.jellyfin_index);
            let idx = sub.jellyfin_index;
            req.external_subs.push(sub);
            req.subtitle = SubSelection::External(idx);
            req.start_ms = pos;
            req.paused = !self.state.borrow().play_when_ready;
            req.audio_ordinal = self.audio_ordinal.get();
            self.load(req);
        }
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
        self.jobs.replace(None);
    }
}

fn set_flags(pb: &gst::Element, flags: Option<(u32, glib::Type)>) {
    if let Some(v) = flags.and_then(|(bits, ty)| glib::Value::from(bits).transform_with_type(ty).ok()) {
        pb.set_property_from_value("flags", &v);
    }
}
