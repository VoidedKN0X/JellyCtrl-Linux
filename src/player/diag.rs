// SPDX-License-Identifier: GPL-3.0-only
//! A small playback diagnostics log, so a report like "it got stuck" can be looked into:
//! ~/.local/state/jellyctrl/playback.log (the previous one in playback.log.1). Only technical
//! facts go in: how it plays (direct or converted), codecs, picture size, bit rates, the decoder
//! GStreamer picked, frames shown and dropped, the buffer, CPU use, network speed and what the
//! watchdog did. Never addresses, tokens, titles, names or other user data.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use super::resolver::Resolved;

const MAX_BYTES: u64 = 256 * 1024;

static LOCK: Mutex<()> = Mutex::new(());

pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| gtk::glib::home_dir().join(".local").join("state"));
    base.join("jellyctrl").join("playback.log")
}

/// Appends one line (`event` and `key=value` pairs), starting a new file when this one is full.
pub fn log(event: &str, fields: &str) {
    tracing::debug!("diag: {event} {fields}");
    // Only when "Save playback diagnostics" is on: no log file by default.
    if !crate::data::prefs::load().playback_diagnostics {
        return;
    }
    let _g = LOCK.lock();
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&p).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(&p, p.with_extension("log.1"));
    }
    let now = gtk::glib::DateTime::now_local().ok().and_then(|d| d.format("%Y-%m-%d %H:%M:%S").ok()).map(|s| s.to_string()).unwrap_or_default();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{now} {event} {fields}");
    }
}

/// What is about to play: method, container and the chosen streams (no names, no addresses).
pub fn describe(r: &Resolved, start_ms: i64) -> String {
    let s = &r.source;
    let mut out = format!(
        "method={} container={} bitrate={}k start={}s",
        r.play_method,
        s.container.as_deref().unwrap_or("?"),
        s.bitrate.unwrap_or(0) / 1000,
        start_ms / 1000
    );
    if let Some(v) = s.media_streams.iter().find(|m| m.is("Video")) {
        out.push_str(&format!(
            " video={}/{}/{}x{}/{}bit/{}/{}k",
            v.codec.as_deref().unwrap_or("?"),
            v.profile.as_deref().unwrap_or("?").replace(' ', "_"),
            v.width.unwrap_or(0),
            v.height.unwrap_or(0),
            v.bit_depth.unwrap_or(8),
            v.video_range_type.as_deref().or(v.video_range.as_deref()).unwrap_or("SDR"),
            v.bit_rate.unwrap_or(0) / 1000
        ));
        if let Some(fps) = v.real_frame_rate.or(v.average_frame_rate) {
            out.push_str(&format!("@{fps:.3}"));
        }
    }
    let audio: Vec<_> = s.media_streams.iter().filter(|m| m.is("Audio")).collect();
    let chosen = audio.iter().find(|m| Some(m.index) == r.audio_index).or(audio.first());
    if let Some(a) = chosen {
        out.push_str(&format!(" audio={}/{}ch", a.codec.as_deref().unwrap_or("?"), a.channels.unwrap_or(0)));
    }
    let subs = s.media_streams.iter().filter(|m| m.is("Subtitle")).count();
    let sub = match r.subtitle_index.and_then(|i| s.media_streams.iter().find(|m| m.index == i)) {
        Some(m) => format!("{}{}", m.codec.as_deref().unwrap_or("?"), if m.is_external { "/ext" } else { "" }),
        None => "off".into(),
    };
    out.push_str(&format!(" subs={subs} sub={sub} offline={}", r.offline));
    out
}

/// CPU time this process used so far (ms), from /proc.
pub fn cpu_ms() -> i64 {
    let Ok(s) = std::fs::read_to_string("/proc/self/stat") else { return 0 };
    // Fields after the command name (which is in parentheses): utime is the 14th, stime the 15th.
    let Some(rest) = s.rfind(')').map(|i| &s[i + 2..]) else { return 0 };
    let f: Vec<&str> = rest.split(' ').collect();
    let ticks: i64 = f.get(11).and_then(|v| v.parse().ok()).unwrap_or(0) + f.get(12).and_then(|v| v.parse().ok()).unwrap_or(0);
    ticks * 10
}

/// The hottest CPU temperature (°C), when the kernel tells.
pub fn cpu_temp() -> Option<i32> {
    let mut best: Option<i32> = None;
    for e in std::fs::read_dir("/sys/class/thermal").ok()?.flatten() {
        let kind = std::fs::read_to_string(e.path().join("type")).unwrap_or_default();
        if !kind.starts_with("cpu") {
            continue;
        }
        if let Some(t) = std::fs::read_to_string(e.path().join("temp")).ok().and_then(|t| t.trim().parse::<i32>().ok()) {
            best = Some(best.map_or(t / 1000, |b| b.max(t / 1000)));
        }
    }
    best
}
