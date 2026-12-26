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
    /// A subtitle file is loaded with it.
    file: AtomicBool,
    /// Its lines from before the start position are held back.
    early: AtomicBool,
    /// Reads that file.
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
        for f in [&self.closed, &self.early] {
            f.store(self.wanted.load(SeqCst), SeqCst);
        }
    }

    /// Whether a subtitle file is loaded with it (after [Gate::stopped]).
    pub fn with_file(&self, on: bool) {
        self.file.store(on, SeqCst);
    }

    /// A start position was chosen while it's still starting.
    pub fn late(&self) {
        self.wanted.store(true, SeqCst);
        if !self.decoding.load(SeqCst) {
            self.closed.store(true, SeqCst);
            self.early.store(true, SeqCst);
        }
    }

    /// It starts from the beginning after all.
    pub fn open(&self) {
        self.closed.store(false, SeqCst);
        self.early.store(false, SeqCst);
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
        self.closed.store(false, SeqCst);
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
        // (Only the file's: a stream's own subtitles come through the demuxer, and go along with it.)
        if name == "subparse" && self.file.load(SeqCst) {
            if let Ok(mut s) = self.subtitles.lock() {
                *s = Some(el.clone());
            }
            // Asked to go somewhere it asks its source first, and only when that says no it goes back in the file by
            // itself. But playbin's track selector asks the film's own subtitles too, and the film says yes: the lines
            // went on from where they were, late by the whole jump. Asked in a unit that nothing has, all say no. (With a
            // number of its own: the film says yes to the number of the jump it just made, whatever the unit.)
            if let Some(pad) = el.static_pad("sink") {
                pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, |_, info| {
                    if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                        if let gst::EventView::Seek(seek) = ev.view() {
                            let (rate, flags, _, start, _, _) = seek.get();
                            if start.format() == gst::Format::Time {
                                let none = gst::event::Seek::builder(rate, flags, gst::SeekType::Set, gst::format::Default::from_u64(0), gst::SeekType::None, gst::format::Default::NONE).build();
                                info.data = Some(gst::PadProbeData::Event(none));
                            }
                        }
                    }
                    gst::PadProbeReturn::Ok
                });
            }
            // What it reads before it's sent to the start position is from the beginning: paused there, the first line
            // stood in the picture until it played.
            if let Some(pad) = el.static_pad("src") {
                let gate = self.clone();
                pad.add_probe(gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_FLUSH, move |_, info| match &info.data {
                    Some(gst::PadProbeData::Buffer(_)) if gate.early.load(SeqCst) => gst::PadProbeReturn::Drop,
                    Some(gst::PadProbeData::Event(ev)) if ev.type_() == gst::EventType::FlushStop => {
                        gate.early.store(false, SeqCst);
                        gst::PadProbeReturn::Ok
                    }
                    _ => gst::PadProbeReturn::Ok,
                });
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
                    gate.closed.store(false, SeqCst);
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

#[cfg(test)]
mod tests {
    use super::*;

    const LINES: &str = "1\n00:00:00,000 --> 00:00:02,000\nfirst\n\n2\n00:00:24,000 --> 00:00:27,000\nthere\n\n3\n00:00:28,000 --> 00:00:30,000\nlater\n";

    /// The film next to the subtitle file says yes to every place it's asked to go to.
    #[test]
    fn a_subtitle_file_goes_along_next_to_a_film_that_says_yes() {
        gst::init().unwrap();
        let file = std::env::temp_dir().join(format!("gate-{}.srt", std::process::id()));
        std::fs::write(&file, LINES).unwrap();
        let Ok(p) = gst::parse::launch(&format!("filesrc name=f location={} ! subparse name=s ! fakesink name=k sync=false", file.display())) else {
            eprintln!("no subparse here: not tested");
            return;
        };
        let p = p.downcast::<gst::Bin>().unwrap();
        let (source, reader, sink) = (p.by_name("f").unwrap(), p.by_name("s").unwrap(), p.by_name("k").unwrap());
        // (An event that is dropped counts as done.)
        let asked = Arc::new(Mutex::new(None));
        let known = asked.clone();
        reader.static_pad("src").unwrap().add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
            if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                *known.lock().unwrap() = Some(ev.seqnum());
            }
            gst::PadProbeReturn::Ok
        });
        source.static_pad("src").unwrap().add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| match &info.data {
            Some(gst::PadProbeData::Event(ev)) => match ev.view() {
                gst::EventView::Seek(s) if s.get().3.format() == gst::Format::Time || (s.get().3.format() != gst::Format::Bytes && *asked.lock().unwrap() == Some(ev.seqnum())) => gst::PadProbeReturn::Drop,
                _ => gst::PadProbeReturn::Ok,
            },
            _ => gst::PadProbeReturn::Ok,
        });
        let gate = Arc::new(Gate::default());
        gate.want(true);
        gate.stopped();
        gate.with_file(true);
        gate.added(&reader, "subparse", "Codec/Parser/Subtitle");
        let shown = sink.static_pad("sink").unwrap();
        let lines = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = lines.clone();
        shown.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            seen.fetch_add(1, SeqCst);
            gst::PadProbeReturn::Ok
        });
        p.set_state(gst::State::Paused).unwrap();
        let _ = p.state(gst::ClockTime::from_seconds(5));
        assert_eq!(lines.load(SeqCst), 0, "a line from the beginning");
        assert!(gate.seek_subtitles(1.5, 25_000));
        let _ = p.state(gst::ClockTime::from_seconds(5));
        let segment = sink.static_pad("sink").unwrap().sticky_event::<gst::event::Segment>(0).map(|e| e.segment().clone());
        let line = sink.property::<Option<gst::Sample>>("last-sample").and_then(|s| s.buffer_owned()).and_then(|b| b.map_readable().ok().map(|m| m.to_vec()));
        p.set_state(gst::State::Null).unwrap();
        let _ = std::fs::remove_file(&file);
        let segment = segment.unwrap();
        assert_eq!((segment.rate(), segment.start()), (1.5, gst::GenericFormattedValue::from(gst::ClockTime::from_seconds(25))));
        assert_eq!(line.as_deref(), Some(&b"there"[..]));
    }

    /// Subtitles that come with the stream (WebVTT in HLS) are behind its demuxer: that has to be asked.
    #[test]
    fn a_streams_own_subtitles_ask_the_stream() {
        gst::init().unwrap();
        let file = std::env::temp_dir().join(format!("gate-own-{}.srt", std::process::id()));
        std::fs::write(&file, LINES).unwrap();
        let Ok(p) = gst::parse::launch(&format!("filesrc name=f location={} ! subparse name=s ! fakesink sync=false", file.display())) else {
            eprintln!("no subparse here: not tested");
            return;
        };
        let p = p.downcast::<gst::Bin>().unwrap();
        let (source, reader) = (p.by_name("f").unwrap(), p.by_name("s").unwrap());
        let asked = Arc::new(Mutex::new(vec![]));
        let heard = asked.clone();
        source.static_pad("src").unwrap().add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
            if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                if let gst::EventView::Seek(s) = ev.view() {
                    heard.lock().unwrap().push((s.get().3, ev.seqnum()));
                    return gst::PadProbeReturn::Drop;
                }
            }
            gst::PadProbeReturn::Ok
        });
        let gate = Arc::new(Gate::default());
        gate.added(&reader, "subparse", "Codec/Parser/Subtitle");
        p.set_state(gst::State::Paused).unwrap();
        let _ = p.state(gst::ClockTime::from_seconds(5));
        let there = gst::ClockTime::from_seconds(25);
        let seek = gst::event::Seek::new(1.0, gst::SeekFlags::FLUSH, gst::SeekType::Set, there, gst::SeekType::None, gst::ClockTime::NONE);
        let number = seek.seqnum();
        assert!(reader.send_event(seek));
        // As it was, and once; and the start's own one for a file isn't sent.
        assert_eq!(*asked.lock().unwrap(), [(gst::GenericFormattedValue::from(there), number)]);
        assert!(!gate.seek_subtitles(1.0, 25_000));
        p.set_state(gst::State::Null).unwrap();
        let _ = std::fs::remove_file(&file);
    }
}
