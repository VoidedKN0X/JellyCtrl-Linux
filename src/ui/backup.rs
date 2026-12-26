// SPDX-License-Identifier: GPL-3.0-only
//! Back up and restore the settings (BackupSection.kt, SettingsBackup.kt, SettingsBackupFile.kt):
//! a small JSON file in the same format as the Android app's, so a file moves between them. It holds
//! JellyCtrl's own settings only: never a password, sign-in, PIN or key, no accounts or downloads.
//! The app lock is never changed by a file; a file can turn "Let other devices control this phone"
//! off but not on (and the two Android-only privacy switches on but not off).

use adw::prelude::*;
use serde_json::{Map, Value, json};

use crate::data::prefs::{self, Prefs};
use crate::i18n::{f, t};
use crate::ui::settings::{DOWNLOAD_KBPS, DOWNLOAD_MBPS, KBPS, LIMIT_GB, MBPS, SEEK_STEPS};
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

pub const FORMAT: &str = "jellyctrl-settings";
pub const VERSION: i64 = 1;
pub const MAX_BYTES: usize = 128 * 1024;
/// Never written and never read, even from a file edited by hand.
const NEVER: [&str; 4] = ["appLock", "lockTimeout", "app_lock", "lock_timeout"];

/// The settings in the file, in the order of the settings screen, with the label of each.
const FIELDS: [&str; 22] = [
    "engine",
    "maxBitrateMbps",
    "cellularBitrateMbps",
    "skipIntro",
    "skipOutro",
    "autoplayNext",
    "seekStepSeconds",
    "gestures",
    "autoPip",
    "hwDecoding",
    "audioPassthrough",
    "subtitleSizePercent",
    "subtitleColor",
    "musicBitrateKbps",
    "downloadWifiOnly",
    "downloadVideoMbps",
    "downloadMusicKbps",
    "downloadLimitGb",
    "homeOrder",
    "homeHidden",
    "remoteControl",
    "hideScreenshots",
];

fn label(name: &str) -> &'static str {
    match name {
        "engine" => t("Video player"),
        "maxBitrateMbps" => t("Streaming quality"),
        "cellularBitrateMbps" => t("Quality on mobile data"),
        "skipIntro" => t("Intros and recaps"),
        "skipOutro" => t("Credits"),
        "autoplayNext" => t("Play the next episode automatically"),
        "seekStepSeconds" => t("Skip forward and back by"),
        "gestures" => t("Swipe gestures"),
        "autoPip" => t("Picture in picture when you leave"),
        "hwDecoding" => t("Hardware decoding in mpv"),
        "audioPassthrough" => t("Audio passthrough"),
        "subtitleSizePercent" => t("Subtitle size"),
        "subtitleColor" => t("Subtitle colour"),
        "musicBitrateKbps" => t("Music quality"),
        "downloadWifiOnly" => t("Download on Wi-Fi only"),
        "downloadVideoMbps" => t("Video quality"),
        "downloadMusicKbps" => t("Music quality"),
        "downloadLimitGb" => t("Space for downloads"),
        "homeOrder" | "homeHidden" => t("Home screen"),
        "remoteControl" => t("Let other devices control this phone"),
        "hideScreenshots" => t("Hide in screenshots"),
        _ => t("Hide in recent apps"),
    }
}

fn all_fields() -> impl Iterator<Item = &'static str> {
    FIELDS.iter().copied().chain(std::iter::once("hideRecents"))
}

fn get(p: &Prefs, name: &str) -> Value {
    match name {
        "engine" => json!(p.engine),
        "maxBitrateMbps" => json!(p.max_bitrate_mbps),
        "cellularBitrateMbps" => json!(p.cellular_bitrate_mbps),
        "skipIntro" => json!(p.skip_intro),
        "skipOutro" => json!(p.skip_outro),
        "autoplayNext" => json!(p.autoplay_next),
        "seekStepSeconds" => json!(p.seek_step_seconds),
        "gestures" => json!(p.gestures),
        "autoPip" => json!(p.auto_pip),
        "hwDecoding" => json!(p.hw_decoding),
        "audioPassthrough" => json!(p.audio_passthrough),
        "subtitleSizePercent" => json!(p.subtitle_size_percent),
        "subtitleColor" => json!(p.subtitle_color),
        "musicBitrateKbps" => json!(p.music_bitrate_kbps),
        "downloadWifiOnly" => json!(p.download_wifi_only),
        "downloadVideoMbps" => json!(p.download_video_mbps),
        "downloadMusicKbps" => json!(p.download_music_kbps),
        "downloadLimitGb" => json!(p.download_limit_gb),
        "homeOrder" => json!(p.home_rows().join(",")),
        "homeHidden" => {
            let order = prefs::HOME_SECTIONS;
            let mut h: Vec<&String> = p.home_hidden.iter().filter(|x| order.contains(&x.as_str())).collect();
            h.sort_by_key(|x| order.iter().position(|o| o == x));
            h.dedup();
            json!(h.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(","))
        }
        "remoteControl" => json!(p.remote_control),
        "hideScreenshots" => json!(p.hide_screenshots),
        _ => json!(p.hide_recents),
    }
}

fn set(p: &mut Prefs, name: &str, v: &Value) {
    let b = v.as_bool();
    let n = v.as_i64().filter(|n| *n >= 0).map(|n| n as u32);
    let s = v.as_str();
    let pick = |allowed: &[u32]| n.filter(|n| allowed.contains(n));
    let one_of = |allowed: &[&str]| s.filter(|s| allowed.contains(s)).map(str::to_string);
    let names = |text: Option<&str>| -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for x in text.unwrap_or("").split(',').map(str::trim) {
            if prefs::HOME_SECTIONS.contains(&x) && !out.iter().any(|o| o == x) {
                out.push(x.to_string());
            }
        }
        out
    };
    match name {
        "engine" => {
            if let Some(x) = one_of(&["AUTO", "MEDIA3", "MPV"]) {
                p.engine = x
            }
        }
        "maxBitrateMbps" => {
            if let Some(x) = pick(&MBPS) {
                p.max_bitrate_mbps = x
            }
        }
        "cellularBitrateMbps" => {
            if let Some(x) = pick(&MBPS) {
                p.cellular_bitrate_mbps = x
            }
        }
        "skipIntro" => {
            if let Some(x) = one_of(&["ASK", "AUTO", "OFF"]) {
                p.skip_intro = x
            }
        }
        "skipOutro" => {
            if let Some(x) = one_of(&["ASK", "AUTO", "OFF"]) {
                p.skip_outro = x
            }
        }
        "autoplayNext" => {
            if let Some(x) = b {
                p.autoplay_next = x
            }
        }
        "seekStepSeconds" => {
            if let Some(x) = pick(&SEEK_STEPS) {
                p.seek_step_seconds = x
            }
        }
        "gestures" => {
            if let Some(x) = b {
                p.gestures = x
            }
        }
        "autoPip" => {
            if let Some(x) = b {
                p.auto_pip = x
            }
        }
        "hwDecoding" => {
            if let Some(x) = b {
                p.hw_decoding = x
            }
        }
        "audioPassthrough" => {
            if let Some(x) = b {
                p.audio_passthrough = x
            }
        }
        "subtitleSizePercent" => {
            if let Some(x) = pick(&prefs::SUBTITLE_SIZES) {
                p.subtitle_size_percent = x
            }
        }
        "subtitleColor" => {
            if let Some(x) = one_of(&prefs::SUBTITLE_COLORS.iter().map(|(n, _)| *n).collect::<Vec<_>>()) {
                p.subtitle_color = x
            }
        }
        "musicBitrateKbps" => {
            if let Some(x) = pick(&KBPS) {
                p.music_bitrate_kbps = x
            }
        }
        "downloadWifiOnly" => {
            if let Some(x) = b {
                p.download_wifi_only = x
            }
        }
        "downloadVideoMbps" => {
            if let Some(x) = pick(&DOWNLOAD_MBPS) {
                p.download_video_mbps = x
            }
        }
        "downloadMusicKbps" => {
            if let Some(x) = pick(&DOWNLOAD_KBPS) {
                p.download_music_kbps = x
            }
        }
        "downloadLimitGb" => {
            if let Some(x) = pick(&LIMIT_GB) {
                p.download_limit_gb = x
            }
        }
        "homeOrder" => {
            if s.is_some() {
                let o = names(s);
                p.home_order = o;
                p.home_order = p.home_rows();
            }
        }
        "homeHidden" => {
            if s.is_some() {
                p.home_hidden = names(s);
            }
        }
        // A file can stop other devices controlling this phone, but never allow it.
        "remoteControl" => {
            if let Some(x) = b {
                p.remote_control = p.remote_control && x
            }
        }
        // The two privacy switches can be turned on by a file, never off.
        "hideScreenshots" => {
            if let Some(x) = b {
                p.hide_screenshots = p.hide_screenshots || x
            }
        }
        "hideRecents" => {
            if let Some(x) = b {
                p.hide_recents = p.hide_recents || x
            }
        }
        _ => {}
    }
}

/// The settings file's text.
pub fn write(p: &Prefs, created_at: &str) -> String {
    let mut settings = Map::new();
    let mut names: Vec<&str> = all_fields().filter(|n| !NEVER.contains(n)).collect();
    names.sort();
    for n in names {
        settings.insert(n.to_string(), get(p, n));
    }
    let root = json!({"format": FORMAT, "version": VERSION, "appVersion": env!("CARGO_PKG_VERSION"), "createdAt": created_at, "settings": Value::Object(settings)});
    serde_json::to_string_pretty(&root).unwrap_or_default()
}

pub struct BackupFile {
    pub app_version: Option<String>,
    pub created_at: Option<String>,
    pub values: Map<String, Value>,
}

#[derive(Debug, PartialEq)]
pub enum ReadError {
    NotValid,
    TooNew,
}

pub fn read(text: &str) -> Result<BackupFile, ReadError> {
    if text.len() > MAX_BYTES {
        return Err(ReadError::NotValid);
    }
    let root: Value = serde_json::from_str(text).map_err(|_| ReadError::NotValid)?;
    if root.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(ReadError::NotValid);
    }
    let version = root.get("version").and_then(Value::as_i64).ok_or(ReadError::NotValid)?;
    if version > VERSION {
        return Err(ReadError::TooNew);
    }
    if version < 1 {
        return Err(ReadError::NotValid);
    }
    let settings = root.get("settings").and_then(Value::as_object).ok_or(ReadError::NotValid)?;
    let mut values = Map::new();
    for (k, v) in settings {
        if NEVER.contains(&k.as_str()) {
            continue;
        }
        let keep = match v {
            Value::String(s) => s.len() <= 400,
            Value::Bool(_) => true,
            Value::Number(n) => n.as_i64().is_some_and(|n| i32::try_from(n).is_ok()),
            _ => false,
        };
        if keep {
            values.insert(k.clone(), v.clone());
        }
    }
    let text = |k: &str| root.get(k).and_then(Value::as_str).map(|s| s.chars().take(40).collect());
    Ok(BackupFile { app_version: text("appVersion"), created_at: text("createdAt"), values })
}

/// `current` with every usable setting from `file`. The app lock and its timeout stay as they are.
pub fn apply(current: &Prefs, file: &BackupFile) -> Prefs {
    let mut p = current.clone();
    for n in all_fields() {
        if let Some(v) = file.values.get(n) {
            set(&mut p, n, v);
        }
    }
    p.lock_timeout = current.lock_timeout.clone();
    p
}

/// Labels of the settings `file` would change, in the order of the settings screen, each once.
pub fn changed_labels(current: &Prefs, file: &BackupFile) -> Vec<&'static str> {
    let after = apply(current, file);
    let mut out: Vec<&'static str> = vec![];
    for n in all_fields() {
        if get(current, n) != get(&after, n) {
            let l = label(n);
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    out
}

fn now_iso() -> String {
    gtk::glib::DateTime::now_local().ok().and_then(|d| d.format_iso8601().ok()).map(|s| s.to_string()).unwrap_or_default()
}

pub fn save(win: &Window) {
    let d = gtk::FileDialog::builder().title(t("Save settings to a file")).modal(true).build();
    let date = gtk::glib::DateTime::now_local().ok().and_then(|d| d.format("%Y-%m-%d").ok()).map(|s| s.to_string()).unwrap_or_default();
    d.set_initial_name(Some(&format!("jellyctrl-settings-{date}.json")));
    crate::ui::lock::expect_return();
    let w = win.clone();
    d.save(Some(win.widget()), gtk::gio::Cancellable::NONE, move |r| {
        let Ok(file) = r else { return };
        let ok = file.path().is_some_and(|path| crate::data::save_as::write(&path, write(&prefs::load(), &now_iso()).as_bytes()).is_ok());
        w.toast(if ok { t("Settings saved") } else { t("Couldn't save the settings file") });
    });
}

pub fn restore(win: &Window) {
    let filter = gtk::FileFilter::new();
    filter.add_mime_type("application/json");
    filter.add_pattern("*.json");
    filter.set_name(Some("JSON"));
    let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let d = gtk::FileDialog::builder().title(t("Restore settings from a file")).modal(true).filters(&filters).build();
    crate::ui::lock::expect_return();
    let w = win.clone();
    d.open(Some(win.widget()), gtk::gio::Cancellable::NONE, move |r| {
        let Ok(file) = r else { return };
        let text = file.path().and_then(|p| {
            let meta = std::fs::metadata(&p).ok()?;
            if meta.len() as usize > MAX_BYTES {
                return Some(String::new());
            }
            std::fs::read_to_string(p).ok()
        });
        match read(&text.unwrap_or_default()) {
            Err(e) => w.toast(if e == ReadError::TooNew { t("That settings file was made by a newer JellyCtrl. Update the app first.") } else { t("That isn't a JellyCtrl settings file") }),
            Ok(bf) => {
                let labels = changed_labels(&prefs::load(), &bf);
                if labels.is_empty() {
                    w.toast(t("Your settings are already the same as in that file"));
                    return;
                }
                let list = labels.iter().map(|l| format!("• {l}")).collect::<Vec<_>>().join("\n");
                let created = bf.created_at.clone().map(|c| c.chars().take(10).collect::<String>()).unwrap_or_else(|| "?".into());
                let body = f(
                    "This file was saved on {a0} by JellyCtrl {a1}. These settings will be replaced by the ones in the file:\n\n{a2}\n\nYour accounts, sign-ins, downloads and the app lock stay as they are.",
                    &[("a0", &created), ("a1", &bf.app_version.clone().unwrap_or_else(|| "?".into())), ("a2", &list)],
                );
                let dlg = adw::AlertDialog::new(Some(t("Replace your settings?")), Some(&body));
                dlg.add_responses(&[("cancel", t("Cancel")), ("replace", t("Replace"))]);
                dlg.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
                dlg.set_close_response("cancel");
                let w2 = w.clone();
                dlg.connect_response(None, move |_, r| {
                    if r != "replace" {
                        return;
                    }
                    let p = apply(&prefs::load(), &bf);
                    prefs::save(&p);
                    w2.toast(t("Settings restored"));
                    // The settings page shows the new values when it's built again.
                    w2.pop();
                    crate::ui::settings::open(&w2);
                });
                dlg.present(Some(w.widget()));
            }
        }
    });
}

/// The "Back up and restore" group on the settings page.
pub fn group(win: &Window) -> gtk::Widget {
    let g = Group::new(Some(t("Back up and restore"))).with_footer(t("A settings file holds JellyCtrl's own settings only: no password, sign-in, PIN or key, and no accounts or downloads. The app lock is never changed by a file, and a file can turn \"Let other devices control this phone\" off but not on."));
    let w = win.clone();
    g.add(&widgets::button_row(t("Save settings to a file"), Some(t("Pick where to keep it, such as Downloads or a cloud folder")), Some("document-save-symbolic"), move || save(&w)));
    let w = win.clone();
    g.add(&widgets::button_row(t("Restore settings from a file"), Some(t("Shows what would change and asks first")), Some("document-open-symbolic"), move || restore(&w)));
    g.root.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_rules() {
        let mut p = Prefs::default();
        p.max_bitrate_mbps = 8;
        p.home_hidden = vec!["FEATURED".into()];
        p.remote_control = false;
        let text = write(&p, "2026-12-13T10:00:00+01:00");
        assert!(!text.contains("lockTimeout"));
        let bf = read(&text).unwrap();
        let mut cur = Prefs::default();
        cur.lock_timeout = "HOUR_1".into();
        let after = apply(&cur, &bf);
        assert_eq!(after.max_bitrate_mbps, 8);
        assert_eq!(after.home_hidden, ["FEATURED"]);
        assert!(!after.remote_control);
        assert_eq!(after.lock_timeout, "HOUR_1");
        // A file can't allow remote control, nor set a value the screen doesn't offer.
        let bf = read(r#"{"format":"jellyctrl-settings","version":1,"settings":{"remoteControl":true,"maxBitrateMbps":7,"lockTimeout":"RESTART"}}"#).unwrap();
        let mut cur = Prefs::default();
        cur.remote_control = false;
        let after = apply(&cur, &bf);
        assert!(!after.remote_control);
        assert_eq!(after.max_bitrate_mbps, 0);
        assert_eq!(read(r#"{"format":"jellyctrl-settings","version":2,"settings":{}}"#).err(), Some(ReadError::TooNew));
        assert_eq!(read("{}").err(), Some(ReadError::NotValid));
        assert!(changed_labels(&Prefs::default(), &read(&write(&Prefs::default(), "x")).unwrap()).is_empty());
    }
}
