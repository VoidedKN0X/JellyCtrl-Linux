// SPDX-License-Identifier: GPL-3.0-only
//! Keeps GStreamer's V4L2 decoders from hanging on a seek (the same file in JellyCtrl and ReelCtrl).
//!
//! GStreamer (seen with 1.28.9) flushes a V4L2 decoder with its buffer pool locked. A buffer whose
//! size isn't the pool's is thrown away during that, which asks for the same lock again: the seek
//! never comes back. It happens when the driver's picture size isn't a whole number of memory pages:
//! 854x480 (645120 bytes announced, 647168 handed out), 640x480, 1920x800 and more. The first decoded
//! picture tells. Such a video is started again at the new position instead, and at a start further in
//! nothing from the beginning reaches the decoder: its first buffer asks for the seek, which goes to
//! the demuxer before anything is decoded.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use gst::prelude::*;

/// The application message (on the pipeline's bus) that the decoder is there and the seek can go.
pub const START: &str = "start-position";

#[derive(Default)]
pub struct Gate {
    /// The video decoder gets nothing.
    closed: AtomicBool,
    /// Closed from the next start on.
    wanted: AtomicBool,
    told: AtomicBool,
    demuxer: Mutex<Option<gst::Element>>,
    /// Reads a subtitle file of its own.
    subtitles: Mutex<Option<gst::Element>>,
    hangs: AtomicBool,
    /// A V4L2 decoder is there, its first picture isn't.
    unknown: AtomicBool,
    decoding: AtomicBool,
    /// The picture is small (up to 854x480): decoding it in software costs little.
    small: AtomicBool,
}

impl Gate {
    /// The next start is further in (or not).
    pub fn want(&self, on: bool) {
        self.wanted.store(on, SeqCst);
    }

    /// The pipeline stands still: ready for the next start.
    pub fn stopped(&self) {
        for e in [&self.demuxer, &self.subtitles] {
            if let Ok(mut e) = e.lock() {
                *e = None;
            }
        }
        for f in [&self.told, &self.hangs, &self.unknown, &self.decoding, &self.small] {
            f.store(false, SeqCst);
        }
        self.closed.store(self.wanted.load(SeqCst), SeqCst);
    }

    /// A start position was chosen while it's still starting.
    pub fn late(&self) {
        self.wanted.store(true, SeqCst);
        if !self.decoding.load(SeqCst) {
            self.closed.store(true, SeqCst);
        }
    }

    pub fn open(&self) {
        self.closed.store(false, SeqCst);
    }

    /// A flushing seek could hang the decoder: start again at the new position instead.
    pub fn risky(&self) -> bool {
        self.hangs.load(SeqCst) || self.unknown.load(SeqCst)
    }

    /// The risky video is small enough to decode in software instead (then every seek is an ordinary
    /// one again, which is quicker than starting over, above all from a server).
    pub fn small(&self) -> bool {
        self.hangs.load(SeqCst) && self.small.load(SeqCst)
    }

    /// The seek to the start position (answer to [START]), straight to the demuxer: the sinks aren't
    /// there yet.
    pub fn seek(&self, pb: &gst::Element, speed: f64, ms: i64) -> bool {
        let pos = gst::ClockTime::from_mseconds(ms.max(0) as u64);
        let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE;
        let demuxer = self.demuxer.lock().ok().and_then(|d| d.clone());
        if demuxer.is_some_and(|d| d.send_event(gst::event::Seek::new(speed, flags, gst::SeekType::Set, pos, gst::SeekType::None, gst::ClockTime::NONE))) {
            return true;
        }
        // (Open only after it: nothing from before may reach the decoder. Its flush opens the gate as well.)
        let ok = pb.seek(speed, flags, gst::SeekType::Set, pos, gst::SeekType::None, gst::ClockTime::NONE).is_ok();
        self.open();
        ok
    }

    /// A subtitle file doesn't come through the demuxer: once the start position is reached it's sent there too. (It
    /// would go on from its beginning, every line late by the start position.)
    pub fn seek_subtitles(&self, speed: f64, ms: i64) -> bool {
        let pos = gst::ClockTime::from_mseconds(ms.max(0) as u64);
        let subtitles = self.subtitles.lock().ok().and_then(|s| s.clone());
        subtitles.is_some_and(|s| s.send_event(gst::event::Seek::new(speed, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::SeekType::Set, pos, gst::SeekType::None, gst::ClockTime::NONE)))
    }

    /// Call for every element the pipeline plugs in.
    pub fn added(self: &Arc<Self>, el: &gst::Element, name: &str, klass: &str) {
        if klass.contains("Demuxer") {
            if let Ok(mut d) = self.demuxer.lock() {
                // The outermost one (an HLS demuxer has a transport stream demuxer inside).
                d.get_or_insert_with(|| el.clone());
            }
        }
        if name == "subparse" {
            if let Ok(mut s) = self.subtitles.lock() {
                *s = Some(el.clone());
            }
        }
        if !(klass.contains("Decoder") && klass.contains("Video")) {
            return;
        }
        self.decoding.store(true, SeqCst);
        if name.starts_with("v4l2") {
            self.unknown.store(true, SeqCst);
            self.watch_size(el);
        }
        let Some(pad) = el.static_pad("sink") else { return };
        let (gate, el) = (self.clone(), el.downgrade());
        pad.add_probe(gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_FLUSH, move |_, info| match &info.data {
            Some(gst::PadProbeData::Event(ev)) => {
                if ev.type_() == gst::EventType::FlushStop && gate.told.load(SeqCst) {
                    gate.open();
                }
                gst::PadProbeReturn::Ok
            }
            Some(gst::PadProbeData::Buffer(_)) if gate.closed.load(SeqCst) => {
                if !gate.told.swap(true, SeqCst) {
                    if let Some(el) = el.upgrade() {
                        let _ = el.post_message(gst::message::Application::new(gst::Structure::new_empty(START)));
                    }
                }
                gst::PadProbeReturn::Drop
            }
            _ => gst::PadProbeReturn::Ok,
        });
    }

    fn watch_size(self: &Arc<Self>, el: &gst::Element) {
        let Some(pad) = el.static_pad("src") else { return };
        let gate = self.clone();
        pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            let pad_size = |_: &gst::Buffer, _: &gst::PadProbeInfo| {
                let caps = pad.current_caps()?;
                let st = caps.structure(0)?;
                Some((st.get::<i32>("width").ok()?, st.get::<i32>("height").ok()?))
            };
            if let Some(gst::PadProbeData::Buffer(b)) = &info.data {
                // SAFETY: the buffer is borrowed for this call, and its pool (when it has one) lives as
                // long as it does; from_glib_none takes its own reference.
                let pool: Option<gst::BufferPool> = unsafe { gst::glib::translate::from_glib_none((*b.as_ptr()).pool) };
                let size = pool.and_then(|p| p.config().params()).map(|(_, size, _, _)| size as usize).unwrap_or(0);
                let dims = pad_size(b, info);
                gate.small.store(dims.is_some_and(|(w, h)| w * h <= 854 * 480), SeqCst);
                gate.unknown.store(false, SeqCst);
                // Its size is trimmed now; on the way back to the pool it gets all of its memory again.
                gate.hangs.store(size > 0 && size != b.maxsize(), SeqCst);
            }
            gst::PadProbeReturn::Remove
        });
    }
}
