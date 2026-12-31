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
//!
//! A second fault of the phone's decoder ([jump_fails]): after a jump in some films it gives an error, or no picture
//! comes any more. Those are started again at the new position as well.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;
use std::time::Duration;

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
    /// It hangs or fails at a jump.
    hangs: AtomicBool,
    /// A V4L2 decoder is there, its first picture isn't.
    unknown: AtomicBool,
    decoding: AtomicBool,
    /// The picture is small (up to 854x480): decoding it in software costs little.
    small: AtomicBool,
}

/// A jump of the subtitle file's reader, and its file that waits for it. Only the file's own reading thread ever
/// waits, never the one that jumps: that one has to come back for the wait to end.
/// A stop has no sign of its own here: the wait ends when the jump that runs comes back, or after [Jump::LONGEST].
#[derive(Default)]
struct Jump {
    /// The threads that jump just now, and whether the file is on its way back: what it reads until then is old, and
    /// the jump needs its thread. Nobody waits then.
    now: Mutex<(Vec<ThreadId>, bool)>,
    done: Condvar,
    /// The wait took too long. The lines could be at the wrong time: none until the next jump.
    lost: AtomicBool,
}

impl Jump {
    /// Not much: the reader notes the place right after the file went back.
    const LONGEST: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 2 });

    /// False: this thread is at it already.
    fn begin(&self) -> bool {
        let me = std::thread::current().id();
        let Ok(mut n) = self.now.lock() else { return false };
        if n.0.contains(&me) {
            return false;
        }
        n.0.push(me);
        true
    }

    fn done(&self) {
        if let Ok(mut n) = self.now.lock() {
            let me = std::thread::current().id();
            n.0.retain(|t| *t != me);
        }
        self.done.notify_all();
    }

    /// The file goes back (once more): whoever still waits, or is just about to, is about something old.
    fn release(&self) {
        if let Ok(mut n) = self.now.lock() {
            n.1 = true;
        }
        self.done.notify_all();
    }

    /// It's back at the beginning. Only now the old lines are gone, so a jump that fails doesn't bring them back.
    fn back(&self) {
        if let Ok(mut n) = self.now.lock() {
            n.1 = false;
        }
        self.lost.store(false, SeqCst);
    }

    fn wait(&self) {
        let Ok(n) = self.now.lock() else { return };
        if n.0.contains(&std::thread::current().id()) {
            return;
        }
        if let Ok((n, _)) = self.done.wait_timeout_while(n, Self::LONGEST, |n| !n.0.is_empty() && !n.1)
            && !n.0.is_empty()
            && !n.1
        {
            self.lost.store(true, SeqCst);
        }
    }
}

/// Whether nothing comes from the phone's decoder after a jump in a film of this kind and size (seen on the Fairphone 6):
/// any VP9 film, an HEVC film bigger than Full HD with a side that isn't a multiple of 32, like 3840 x 2160, and an H.264
/// film of the baseline or constrained baseline profile that says level 3, of any size (as many small films from the web
/// are; other levels don't, and neither do main and high).
fn jump_fails(film: &gst::StructureRef, width: i32, height: i32) -> bool {
    let is = |field: &str, what: &[&str]| film.get::<&str>(field).is_ok_and(|v| what.contains(&v));
    let big = i64::from(width) * i64::from(height) > 1920 * 1088 || width.max(height) > 1920;
    match film.name().as_str() {
        "video/x-vp9" => true,
        "video/x-h265" => big && (width % 32 != 0 || height % 32 != 0),
        "video/x-h264" => is("level", &["3"]) && is("profile", &["baseline", "constrained-baseline"]),
        _ => false,
    }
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
            // It sends its file back to the beginning first, and notes the new place only after that. A quick file was
            // read with the old place by then: every line late by the whole jump, until the next one. So the file waits
            // until the jump is done ([Jump]).
            if let (Some(pad), Some(from)) = (el.static_pad("src"), el.static_pad("sink")) {
                let jump = Arc::new(Jump::default());
                let (asked, read) = (jump.clone(), jump.clone());
                pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |pad, info| match &info.data {
                    // (Sent on from here, it comes by once more: that one goes to the reader.)
                    Some(gst::PadProbeData::Event(ev)) if ev.type_() == gst::EventType::Seek && asked.begin() => {
                        let ok = pad.send_event(ev.clone());
                        asked.done();
                        // (Dropped counts as done.)
                        if ok { gst::PadProbeReturn::Drop } else { gst::PadProbeReturn::Ok }
                    }
                    _ => gst::PadProbeReturn::Ok,
                });
                from.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM | gst::PadProbeType::EVENT_FLUSH, move |_, info| {
                    if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                        match ev.type_() {
                            gst::EventType::FlushStart => read.release(),
                            gst::EventType::FlushStop => read.back(),
                            gst::EventType::Segment => read.wait(),
                            _ => {}
                        }
                    }
                    gst::PadProbeReturn::Ok
                });
                pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| if jump.lost.load(SeqCst) { gst::PadProbeReturn::Drop } else { gst::PadProbeReturn::Ok });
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
        let (gate, from) = (self.clone(), el.static_pad("sink").map(|p| p.downgrade()));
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
                let film = from.as_ref().and_then(|p| p.upgrade()?.current_caps());
                let fails = film.is_some_and(|c| c.structure(0).zip(dims).is_some_and(|(s, (w, h))| jump_fails(s, w, h)));
                // Its size is trimmed now; on the way back to the pool it gets all of its memory again.
                gate.hangs.store(fails || size > 0 && size != b.maxsize(), SeqCst);
            }
            gst::PadProbeReturn::Remove
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn films_that_start_again_at_a_jump() {
        gst::init().unwrap();
        let film = |kind: &str, profile: &str, level: &str| gst::Structure::builder(kind).field("profile", profile).field("level", level).build();
        for (kind, profile, level, w, h) in [
            ("video/x-vp9", "0", "3", 1280, 720),
            ("video/x-vp9", "0", "2.1", 640, 360),
            ("video/x-h264", "constrained-baseline", "3", 640, 360),
            ("video/x-h264", "baseline", "3", 1280, 720),
            ("video/x-h265", "main", "5", 3840, 2160),
            ("video/x-h265", "main-10", "5", 3840, 1680),
        ] {
            assert!(jump_fails(&film(kind, profile, level), w, h), "{kind} {profile} {level} {w} x {h}");
        }
        for (kind, profile, level, w, h) in [
            ("video/x-h265", "main", "4", 1920, 1080),
            ("video/x-h265", "main", "5", 3840, 1600),
            ("video/x-h265", "main", "5", 2560, 1440),
            ("video/x-h264", "constrained-baseline", "2.2", 640, 360),
            ("video/x-h264", "constrained-baseline", "3.1", 1280, 720),
            ("video/x-h264", "baseline", "4", 1920, 1080),
            ("video/x-h264", "high", "5.1", 3840, 2160),
            ("video/x-h264", "high", "3", 640, 360),
            ("video/x-h264", "main", "3", 640, 360),
        ] {
            assert!(!jump_fails(&film(kind, profile, level), w, h), "{kind} {profile} {level} {w} x {h}");
        }
        assert!(!jump_fails(&gst::Structure::new_empty("video/x-h264"), 640, 360));
    }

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

    /// A file with its reader behind the gate, where the reader hears `slow` ms late that its file went back.
    struct Slow {
        p: gst::Bin,
        gate: Arc<Gate>,
        slow: Arc<std::sync::atomic::AtomicU64>,
        lines: Arc<Mutex<Vec<Vec<u8>>>>,
        file: std::path::PathBuf,
    }

    impl Slow {
        fn new(name: &str) -> Option<Slow> {
            gst::init().unwrap();
            let file = std::env::temp_dir().join(format!("gate-{name}-{}.srt", std::process::id()));
            std::fs::write(&file, LINES).unwrap();
            let Ok(p) = gst::parse::launch(&format!("filesrc name=f location={} ! subparse name=s ! fakesink name=k sync=false", file.display())) else {
                eprintln!("no subparse here: not tested");
                return None;
            };
            let p = p.downcast::<gst::Bin>().unwrap();
            let (slow, within) = (Arc::new(std::sync::atomic::AtomicU64::new(300)), AtomicBool::new(false));
            let ms = slow.clone();
            p.by_name("f").unwrap().static_pad("src").unwrap().add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |pad, info| match &info.data {
                Some(gst::PadProbeData::Event(ev)) if matches!(ev.view(), gst::EventView::Seek(s) if s.get().3.format() == gst::Format::Bytes) && !within.swap(true, SeqCst) => {
                    pad.send_event(ev.clone());
                    within.store(false, SeqCst);
                    std::thread::sleep(Duration::from_millis(ms.load(SeqCst)));
                    gst::PadProbeReturn::Drop
                }
                _ => gst::PadProbeReturn::Ok,
            });
            let gate = Arc::new(Gate::default());
            gate.stopped();
            gate.with_file(true);
            gate.added(&p.by_name("s").unwrap(), "subparse", "Codec/Parser/Subtitle");
            let lines = Arc::new(Mutex::new(vec![]));
            let seen = lines.clone();
            p.by_name("k").unwrap().static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_FLUSH, move |_, info| {
                match &info.data {
                    Some(gst::PadProbeData::Buffer(b)) => seen.lock().unwrap().push(b.map_readable().unwrap().to_vec()),
                    _ => seen.lock().unwrap().clear(),
                }
                gst::PadProbeReturn::Ok
            });
            let s = Slow { p, gate, slow, lines, file };
            s.p.set_state(gst::State::Paused).unwrap();
            s.settle();
            Some(s)
        }
        fn settle(&self) {
            let _ = self.p.state(gst::ClockTime::from_seconds(5));
        }
        /// Jumps, and what the first line is and where the lines are counted from then.
        fn jump(&self, ms: i64) {
            assert!(self.gate.seek_subtitles(1.0, ms));
            self.settle();
            let from = self.p.by_name("k").unwrap().static_pad("sink").unwrap().sticky_event::<gst::event::Segment>(0).map(|e| e.segment().start());
            assert_eq!(from, Some(gst::GenericFormattedValue::from(gst::ClockTime::from_mseconds(ms as u64))));
            assert_eq!(self.lines.lock().unwrap().first().map(Vec::as_slice), Some(if ms < 2000 { &b"first"[..] } else { &b"there"[..] }));
        }
    }

    impl Drop for Slow {
        fn drop(&mut self) {
            let _ = self.p.set_state(gst::State::Null);
            let _ = std::fs::remove_file(&self.file);
        }
    }

    /// The reader sends its file back to the beginning first and notes the new place after that. A file that is
    /// quicker than that was read with the old place: every line late by the whole jump.
    #[test]
    fn a_quick_file_doesnt_overtake_the_jump() {
        let Some(s) = Slow::new("quick") else { return };
        for to in [25_000, 1_000, 25_000] {
            s.jump(to);
        }
    }

    /// Two jumps close together, a stop in the middle of one, and one after the end of the file: none of them waits
    /// for longer than the jump itself takes.
    #[test]
    fn whoever_waits_for_a_jump_goes_on_at_once() {
        let Some(s) = Slow::new("on") else { return };
        let t = std::time::Instant::now();
        std::thread::scope(|x| {
            x.spawn(|| s.gate.seek_subtitles(1.0, 1_000));
            std::thread::sleep(Duration::from_millis(100));
            s.gate.seek_subtitles(1.0, 25_000);
        });
        s.settle();
        assert!(t.elapsed() < Duration::from_millis(900), "two jumps: {:?}", t.elapsed());
        s.jump(1_000);
        // To the end of the file, and back.
        s.p.set_state(gst::State::Playing).unwrap();
        s.p.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(5), &[gst::MessageType::Eos]).unwrap();
        s.p.set_state(gst::State::Paused).unwrap();
        let t = std::time::Instant::now();
        s.jump(25_000);
        assert!(t.elapsed() < Duration::from_millis(900), "after the end: {:?}", t.elapsed());
        let t = std::time::Instant::now();
        std::thread::scope(|x| {
            x.spawn(|| s.gate.seek_subtitles(1.0, 1_000));
            std::thread::sleep(Duration::from_millis(100));
            s.p.set_state(gst::State::Null).unwrap();
        });
        assert!(t.elapsed() < Duration::from_millis(900), "a stop: {:?}", t.elapsed());
    }

    /// What was read before the file went back comes to the wait only after that: it goes on at once, or the jump, that
    /// needs its thread, would wait for it in turn. And only a file that did go back has its lines again.
    #[test]
    fn what_is_old_already_doesnt_wait() {
        let j = Jump::default();
        let took = |j: &Jump| {
            let t = std::time::Instant::now();
            std::thread::scope(|x| x.spawn(|| j.wait()).join()).unwrap();
            t.elapsed()
        };
        assert!(j.begin());
        j.release();
        assert!(took(&j) < Duration::from_millis(500));
        assert!(!j.lost.load(SeqCst));
        j.back();
        assert!(took(&j) >= Jump::LONGEST);
        assert!(j.lost.load(SeqCst));
        // The next one fails: nothing went back, still no lines.
        j.done();
        assert!(j.begin());
        j.done();
        assert!(j.lost.load(SeqCst));
        j.release();
        j.back();
        assert!(!j.lost.load(SeqCst));
        assert!(took(&j) < Duration::from_millis(500));
    }

    /// The wait ends by itself. No line is better than one at the wrong time, until the next jump.
    #[test]
    fn a_jump_that_takes_too_long_shows_no_lines() {
        let Some(s) = Slow::new("long") else { return };
        s.slow.store(1500, SeqCst);
        assert!(s.gate.seek_subtitles(1.0, 25_000));
        std::thread::sleep(Duration::from_millis(300));
        assert!(s.lines.lock().unwrap().is_empty());
        s.slow.store(0, SeqCst);
        s.jump(25_000);
        s.jump(1_000);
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
