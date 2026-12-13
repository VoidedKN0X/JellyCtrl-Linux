// SPDX-License-Identifier: GPL-3.0-only
//! The playback engine (PlayerEngine.kt, Media3Engine.kt, MpvEngine.kt): one GStreamer playbin
//! drawing into a gtk4paintablesink. gst-libav, the V4L2 stateless decoders and the parsers on the
//! phone play nearly every format, like mpv on Android; text subtitles are drawn by textoverlay
//! (size and colour from the settings), ASS by assrender, PGS/DVD as pictures.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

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

pub struct Engine {
    playbin: gst::Element,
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
}

impl Engine {
    pub fn new() -> anyhow::Result<Rc<Engine>> {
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
        let e = Rc::new(Engine {
            playbin,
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
        s
    }

    /// Loads `req` (stops what played before).
    pub fn load(&self, req: LoadRequest) {
        let _ = self.playbin.set_state(gst::State::Null);
        self.seeking_to.set(None);
        self.overlays.borrow_mut().clear();
        self.playbin.set_property("uri", &req.url);
        let ext = match req.subtitle {
            SubSelection::External(i) => req.external_subs.iter().find(|s| s.jellyfin_index == i),
            _ => None,
        };
        self.playbin.set_property("suburi", ext.map(|s| s.url.clone()));
        self.loaded_external.set(ext.map(|s| s.jellyfin_index));
        self.selection.set(req.subtitle);
        self.audio_ordinal.set(req.audio_ordinal);
        self.pending_seek.set(if req.start_ms > 0 { Some(req.start_ms) } else { None });
        self.pending_tracks.set(true);
        {
            let mut s = self.state.borrow_mut();
            *s = EngineState { play_when_ready: !req.paused, buffering: true, speed: 1.0, ..Default::default() };
        }
        self.buffering_pct.set(100);
        self.apply_text_flag();
        let _ = self.playbin.set_property("text-offset", self.delay_ms.get() * 1_000_000);
        self.req.replace(Some(req));
        match self.playbin.set_state(gst::State::Paused) {
            Ok(gst::StateChangeSuccess::NoPreroll) => self.is_live.set(true),
            Ok(_) => self.is_live.set(false),
            Err(_) => {
                self.state.borrow_mut().error = Some(crate::i18n::t("This file can't be played or transcoded for this device").into());
            }
        }
        self.changed();
    }

    fn apply_text_flag(&self) {
        let flags = self.playbin.property_value("flags");
        if let Ok(v) = flags.transform::<u32>() {
            let mut bits = v.get::<u32>().unwrap_or(0);
            if self.selection.get() == SubSelection::Off {
                bits &= !FLAG_TEXT;
            } else {
                bits |= FLAG_TEXT;
            }
            if let Ok(nv) = glib::Value::from(bits).transform_with_type(flags.type_()) {
                self.playbin.set_property_from_value("flags", &nv);
            }
        }
    }

    fn apply_tracks(&self) {
        if let Some(a) = self.audio_ordinal.get() {
            let n: i32 = self.playbin.property("n-audio");
            if a >= 0 && a < n {
                self.playbin.set_property("current-audio", a);
            }
        }
        let n_text: i32 = self.playbin.property("n-text");
        match self.selection.get() {
            SubSelection::Off => {}
            SubSelection::Embedded(i) => {
                if i < n_text {
                    self.playbin.set_property("current-text", i);
                }
            }
            SubSelection::External(_) => {
                if n_text > 0 {
                    self.playbin.set_property("current-text", n_text - 1);
                }
            }
        }
        self.apply_text_flag();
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
                if self.pending_tracks.replace(false) {
                    self.apply_tracks();
                }
                if let Some(ms) = self.pending_seek.take() {
                    self.seeking_to.set(Some(ms));
                    let _ = self.playbin.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, gst::ClockTime::from_mseconds(ms.max(0) as u64));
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
        let want = if s.play_when_ready && (self.buffering_pct.get() >= 100 || self.is_live.get()) && !s.ended { gst::State::Playing } else { gst::State::Paused };
        let (_, cur, pending) = self.playbin.state(gst::ClockTime::ZERO);
        if cur != want && pending != want {
            let _ = self.playbin.set_state(want);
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
        if (speed - 1.0).abs() < 0.001 {
            let _ = self.playbin.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, pos);
        } else {
            let _ = self.playbin.seek(speed, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::SeekType::Set, pos, gst::SeekType::None, gst::ClockTime::NONE);
        }
        self.update_target();
        self.changed();
    }

    pub fn set_speed(&self, speed: f64) {
        self.state.borrow_mut().speed = speed;
        if let Some(p) = self.playbin.query_position::<gst::ClockTime>() {
            let _ = self.playbin.seek(speed, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::SeekType::Set, p, gst::SeekType::None, gst::ClockTime::NONE);
        }
        self.changed();
    }

    pub fn select_audio(&self, ordinal: i32) {
        self.audio_ordinal.set(Some(ordinal));
        self.playbin.set_property("current-audio", ordinal);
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

    pub fn release(&self) {
        let _ = self.playbin.set_state(gst::State::Null);
        self._bus.replace(None);
        self.on_change.replace(None);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.playbin.set_state(gst::State::Null);
    }
}
