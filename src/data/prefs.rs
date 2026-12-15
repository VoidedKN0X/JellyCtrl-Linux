// SPDX-License-Identifier: GPL-3.0-only
//! The app's settings (AppSettings.kt): a JSON file in ~/.config/jellyctrl. Not secret: the
//! sign-ins live in accounts.rs, the lock's keys in lock.rs.

use std::cell::RefCell;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The Home screen's rows, in their default order (HomeSection). The names are stored.
pub const HOME_SECTIONS: [&str; 8] = ["CONTINUE_CARD", "FEATURED", "CONTINUE_WATCHING", "NEXT_UP", "UPCOMING", "LIVE_TV", "CONTINUE_LISTENING", "LATEST"];

/// Subtitle sizes offered, in percent of the normal size.
pub const SUBTITLE_SIZES: [u32; 6] = [50, 75, 100, 125, 150, 200];

/// Subtitle colours: name and RGB.
pub const SUBTITLE_COLORS: [(&str, u32); 5] = [("WHITE", 0xFFFFFF), ("YELLOW", 0xFFE600), ("GREEN", 0x7CFC6A), ("CYAN", 0x7FE9FF), ("GREY", 0xBDBDBD)];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    /// "system", "light", "dark" or "black".
    pub theme: String,
    /// "Colour from wallpaper" (on by default since Ctrl Island): the tones come from the phone's
    /// accent colour instead of JellyCtrl's teal. A new key, so the old switch (off by default
    /// before) doesn't carry over.
    pub wallpaper_colour: bool,
    /// Solid panels instead of glass.
    pub reduce_transparency: bool,
    /// Player: "AUTO", "MEDIA3" or "MPV" on Android. Here one GStreamer engine; kept for backups.
    pub engine: String,
    /// Mbps; 0 = no limit (direct play whenever possible).
    pub max_bitrate_mbps: u32,
    /// Mbps on mobile data; 0 = same as above.
    pub cellular_bitrate_mbps: u32,
    /// "ASK", "AUTO" or "OFF".
    pub skip_intro: String,
    pub skip_outro: String,
    pub autoplay_next: bool,
    pub seek_step_seconds: u32,
    pub gestures: bool,
    pub auto_pip: bool,
    pub download_wifi_only: bool,
    /// Mbps for video downloads; 0 = the original file.
    pub download_video_mbps: u32,
    /// kbps for music downloads; 0 = the original file.
    pub download_music_kbps: u32,
    /// GB downloads may take up; 0 = no limit.
    pub download_limit_gb: u32,
    pub music_bitrate_kbps: u32,
    pub hw_decoding: bool,
    pub subtitle_size_percent: u32,
    /// One of SUBTITLE_COLORS' names.
    pub subtitle_color: String,
    pub audio_passthrough: bool,
    /// Other Jellyfin devices may control playback here while JellyCtrl is open.
    pub remote_control: bool,
    /// The Home screen's rows from top to bottom.
    pub home_order: Vec<String>,
    /// Rows switched off.
    pub home_hidden: Vec<String>,
    /// App lock: "IMMEDIATELY", "MINUTE_1", "MINUTES_5", "MINUTES_15", "HOUR_1" or "RESTART".
    pub lock_timeout: String,
    /// Kept for backups from Android; nothing on Phosh can hide a window from screenshots.
    pub hide_screenshots: bool,
    pub hide_recents: bool,
    /// Asked once whether notifications may be shown (Android's permission question).
    pub notifications_asked: bool,
    /// You allowed download notifications when asked (or in Settings).
    pub notifications_allowed: bool,
    /// "Run in the background": music and downloads go on with the window closed, and unfinished
    /// downloads continue at login (Android's media and download services).
    pub background: bool,
    /// "Save playback diagnostics": technical facts about playback in
    /// ~/.local/state/jellyctrl/playback.log, for looking into a stall. Off unless chosen.
    pub playback_diagnostics: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            wallpaper_colour: true,
            reduce_transparency: false,
            engine: "AUTO".into(),
            max_bitrate_mbps: 0,
            cellular_bitrate_mbps: 0,
            skip_intro: "ASK".into(),
            skip_outro: "ASK".into(),
            autoplay_next: true,
            seek_step_seconds: 10,
            gestures: true,
            auto_pip: true,
            download_wifi_only: true,
            download_video_mbps: 0,
            download_music_kbps: 0,
            download_limit_gb: 0,
            music_bitrate_kbps: 320,
            hw_decoding: true,
            subtitle_size_percent: 100,
            subtitle_color: "WHITE".into(),
            audio_passthrough: false,
            remote_control: true,
            home_order: HOME_SECTIONS.iter().map(|s| s.to_string()).collect(),
            home_hidden: vec![],
            lock_timeout: "IMMEDIATELY".into(),
            hide_screenshots: false,
            hide_recents: false,
            notifications_asked: false,
            notifications_allowed: false,
            background: true,
            playback_diagnostics: false,
        }
    }
}

impl Prefs {
    /// Seconds away before the app lock asks again; None = only after a restart.
    pub fn lock_timeout_secs(&self) -> Option<i64> {
        match self.lock_timeout.as_str() {
            "MINUTE_1" => Some(60),
            "MINUTES_5" => Some(300),
            "MINUTES_15" => Some(900),
            "HOUR_1" => Some(3600),
            "RESTART" => None,
            _ => Some(0),
        }
    }

    /// The streaming limit in bits per second (mobile data has its own).
    pub fn max_bitrate_bps(&self, on_cellular: bool) -> i64 {
        let mbps = if on_cellular && self.cellular_bitrate_mbps > 0 { self.cellular_bitrate_mbps } else { self.max_bitrate_mbps };
        if mbps == 0 { 200_000_000 } else { mbps as i64 * 1_000_000 }
    }

    /// The Home rows in order: every known row once, a row a newer version added placed after the
    /// one before it by default (homeOrderFrom).
    pub fn home_rows(&self) -> Vec<String> {
        let mut known: Vec<String> = vec![];
        for n in &self.home_order {
            if HOME_SECTIONS.contains(&n.as_str()) && !known.contains(n) {
                known.push(n.clone());
            }
        }
        if known.is_empty() {
            return HOME_SECTIONS.iter().map(|s| s.to_string()).collect();
        }
        for (i, s) in HOME_SECTIONS.iter().enumerate() {
            if known.iter().any(|k| k == s) {
                continue;
            }
            let before = HOME_SECTIONS[..i].iter().rev().find(|b| known.iter().any(|k| k == *b));
            let at = before.and_then(|b| known.iter().position(|k| k == b)).map(|p| p + 1).unwrap_or(0);
            known.insert(at, s.to_string());
        }
        known
    }

    /// The rows that are switched on, top to bottom.
    pub fn home_shown(&self) -> Vec<String> {
        self.home_rows().into_iter().filter(|r| !self.home_hidden.contains(r)).collect()
    }

    pub fn subtitle_rgb(&self) -> u32 {
        SUBTITLE_COLORS.iter().find(|(n, _)| *n == self.subtitle_color).map(|(_, c)| *c).unwrap_or(0xFFFFFF)
    }
}

pub fn dir() -> PathBuf {
    gtk::glib::user_config_dir().join("jellyctrl")
}

fn path() -> PathBuf {
    dir().join("settings.json")
}

thread_local! {
    static CACHE: RefCell<Option<Prefs>> = const { RefCell::new(None) };
    static WATCHERS: RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn(&Prefs)>)>> = const { RefCell::new(Vec::new()) };
}

/// The settings. (Each thread keeps its own cached copy; the main thread's is the one that changes.)
pub fn load() -> Prefs {
    if let Some(p) = CACHE.try_with(|c| c.borrow().clone()).ok().flatten() {
        return p;
    }
    let p: Prefs = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let _ = CACHE.try_with(|c| c.replace(Some(p.clone())));
    p
}

/// Reads the file again, without the cache (from Tokio threads).
pub fn read_fresh() -> Prefs {
    std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(p: &Prefs) {
    let path = path();
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(j) = serde_json::to_vec_pretty(p) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, j).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
    let _ = CACHE.try_with(|c| c.replace(Some(p.clone())));
    let list: Vec<_> = WATCHERS
        .try_with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
            w.iter().filter_map(|(_, f)| f.upgrade()).collect()
        })
        .unwrap_or_default();
    for f in list {
        f(p);
    }
    crate::data::socket::poke();
}

/// Changes the settings with `f` and saves them.
pub fn update(f: impl FnOnce(&mut Prefs)) -> Prefs {
    let mut p = load();
    f(&mut p);
    save(&p);
    p
}

/// Calls `f` after every change while `owner` is alive.
pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn(&Prefs) + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    // The owner keeps `f` (it goes with the owner's screen, release.rs); the list only a weak reference.
    let f: std::rc::Rc<dyn Fn(&Prefs)> = std::rc::Rc::new(f);
    let f = crate::ui::release::tie(owner, f);
    WATCHERS.with(|w| w.borrow_mut().push((weak, f)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_rows_add_new_ones() {
        let p = Prefs { home_order: vec!["LATEST".into(), "CONTINUE_CARD".into(), "FEATURED".into()], ..Default::default() };
        let r = p.home_rows();
        assert_eq!(r.len(), HOME_SECTIONS.len());
        assert_eq!(r[0], "LATEST");
        assert_eq!(&r[1..4], ["CONTINUE_CARD", "FEATURED", "CONTINUE_WATCHING"]);
    }
}
