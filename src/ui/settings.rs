// SPDX-License-Identifier: GPL-3.0-only
//! Settings (SettingsScreen.kt): appearance, privacy and security (the app lock), notifications,
//! the Home screen, watching, the player, subtitle look, audio and subtitle languages (saved to
//! your Jellyfin account), music and downloads, and the settings backup.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use serde_json::Value;

use crate::data::{accounts, lock, prefs};
use crate::i18n::{f, p, t};
use crate::rt;
use crate::ui::lock::Request;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

/// Streaming limits offered, in Mbps (0 = best available).
pub const MBPS: [u32; 9] = [0, 80, 40, 20, 10, 8, 4, 2, 1];
pub const KBPS: [u32; 5] = [1411, 320, 256, 192, 128];
pub const DOWNLOAD_MBPS: [u32; 9] = [0, 20, 10, 8, 6, 4, 3, 2, 1];
pub const DOWNLOAD_KBPS: [u32; 5] = [0, 320, 256, 192, 128];
pub const LIMIT_GB: [u32; 8] = [0, 2, 4, 8, 16, 32, 64, 128];
pub const SEEK_STEPS: [u32; 4] = [5, 10, 15, 30];

/// ISO 639-2 codes Jellyfin stores for a preferred language, each named in its own language.
const LANGS: [(&str, &str); 19] = [
    ("eng", "English"),
    ("spa", "Español"),
    ("fre", "Français"),
    ("ger", "Deutsch"),
    ("ita", "Italiano"),
    ("por", "Português"),
    ("dut", "Nederlands"),
    ("jpn", "日本語"),
    ("kor", "한국어"),
    ("chi", "中文"),
    ("rus", "Русский"),
    ("ara", "العربية"),
    ("hin", "हिन्दी"),
    ("tur", "Türkçe"),
    ("pol", "Polski"),
    ("swe", "Svenska"),
    ("nor", "Norsk"),
    ("dan", "Dansk"),
    ("fin", "Suomi"),
];

pub fn skip_modes() -> Vec<(String, String)> {
    vec![("ASK".into(), t("Show skip button").into()), ("AUTO".into(), t("Skip automatically").into()), ("OFF".into(), t("Off").into())]
}

pub fn subtitle_colours() -> Vec<(String, String)> {
    vec![
        ("WHITE".into(), t("White").into()),
        ("YELLOW".into(), t("Yellow").into()),
        ("GREEN".into(), t("Green").into()),
        ("CYAN".into(), t("Light blue").into()),
        ("GREY".into(), t("Grey").into()),
    ]
}

pub fn lock_timeouts() -> Vec<(String, String)> {
    vec![
        ("IMMEDIATELY".into(), t("As soon as you leave the app").into()),
        ("MINUTE_1".into(), t("After 1 minute away").into()),
        ("MINUTES_5".into(), t("After 5 minutes away").into()),
        ("MINUTES_15".into(), t("After 15 minutes away").into()),
        ("HOUR_1".into(), t("After 1 hour away").into()),
        ("RESTART".into(), t("Only when the app restarts").into()),
    ]
}

fn mbps(v: u32) -> String {
    f("{a0} Mbps", &[("a0", &v)])
}

fn kbps(v: u32) -> String {
    f("{a0} kbps", &[("a0", &v)])
}

fn gb(v: u32) -> String {
    f("{a0} GB", &[("a0", &v)])
}

pub fn open(win: &Window) {
    let body = widgets::column();
    let (page, _) = widgets::page(t("Settings"), &widgets::scroll(&body));
    page.set_tag(Some("settings"));
    fill(win, &body);
    let (w, b) = (win.clone(), body.clone());
    // Back from the PIN or Home screen pages: show the current state.
    let first = std::cell::Cell::new(true);
    page.connect_showing(move |_| {
        if !first.replace(false) {
            fill(&w, &b);
        }
    });
    win.push(&page);
}

fn update(f: impl FnOnce(&mut prefs::Prefs)) {
    prefs::update(f);
}

fn fill(win: &Window, body: &gtk::Box) {
    while let Some(c) = body.first_child() {
        body.remove(&c);
    }
    let s = prefs::load();

    // Appearance: theme, accent and glass.
    let g = Group::new(Some(t("Appearance")));
    let themes = vec![("system".to_string(), t("Follow system").to_string()), ("light".into(), t("Light").into()), ("dark".into(), t("Dark").into()), ("black".into(), t("Pure black").into())];
    g.add(&widgets::choice_row(win, t("Theme"), Some("preferences-desktop-appearance-symbolic"), themes, s.theme.clone(), |v| {
        update(|p| p.theme = v.clone());
        crate::theme::apply(&v);
    }));
    g.add(&widgets::switch_row(t("Colour from wallpaper"), Some(t("Use your wallpaper's colour as the accent instead of this app's own")), Some("preferences-color-symbolic"), s.wallpaper_colour, |on| {
        let p = prefs::update(|p| p.wallpaper_colour = on);
        crate::theme::set_options(p.wallpaper_colour, p.reduce_transparency);
    }));
    g.add(&widgets::switch_row(t("Reduce transparency"), Some(t("Solid panels instead of glass, nothing blurred")), Some("view-reveal-symbolic"), s.reduce_transparency, |on| {
        let p = prefs::update(|p| p.reduce_transparency = on);
        crate::theme::set_options(p.wallpaper_colour, p.reduce_transparency);
    }));
    body.append(&g.root);

    body.append(&privacy_group(win, &s).root);

    // Notifications: the progress of downloads (the music controls go through MPRIS and need no question).
    let g = Group::new(Some(t("Notifications"))).with_footer(t("Download progress shows in a notification once you allow it. The music controls are always on the lock screen and in the quick settings."));
    let (title, sub, icon) = if s.notifications_allowed {
        (t("Allowed"), t("JellyCtrl can show the progress of downloads in a notification."), "preferences-system-notifications-symbolic")
    } else {
        (t("Notifications are blocked"), t("The progress of downloads stays hidden. Switch this on to allow it."), "notifications-disabled-symbolic")
    };
    g.add(&widgets::switch_row(title, Some(sub), Some(icon), s.notifications_allowed, |on| {
        update(|p| {
            p.notifications_allowed = on;
            p.notifications_asked = true;
        })
    }));
    body.append(&g.root);

    let g = Group::new(None);
    let bg_sub = |on: bool| if on { t("Music and downloads go on with the window closed, and unfinished downloads continue after you sign in to the phone") } else { t("Off: JellyCtrl quits when you close it, stopping music and pausing downloads until you open it") };
    let bg = widgets::switch_row(t("Run in the background"), Some(bg_sub(s.background)), Some("system-run-symbolic"), s.background, |on| {
        update(|p| p.background = on);
        crate::data::downloads::set_autostart(on && crate::data::downloads::busy());
    });
    {
        let r = bg.clone();
        bg.connect_active_notify(move |row| r.set_subtitle(&gtk::glib::markup_escape_text(bg_sub(row.is_active()))));
    }
    g.add(&bg);
    body.append(&g.root);

    let g = Group::new(Some(t("Home screen")));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Rows on Home"), Some(&f("{a0} of {a1} shown. Choose the rows and their order.", &[("a0", &s.home_shown().len()), ("a1", &s.home_rows().len())])), Some("go-home-symbolic"), move || {
        crate::ui::home_layout::open(&w)
    }));
    body.append(&g.root);

    let g = Group::new(Some(t("Watching")));
    let rates: Vec<(u32, String)> = MBPS.iter().map(|v| (*v, if *v == 0 { t("Best available").to_string() } else { mbps(*v) })).collect();
    g.add(&widgets::choice_row(win, t("Streaming quality"), None, rates.clone(), s.max_bitrate_mbps, |v| update(|p| p.max_bitrate_mbps = v)));
    let mut cell = vec![(0u32, t("Same as on Wi-Fi").to_string())];
    cell.extend(rates.into_iter().skip(1));
    g.add(&widgets::choice_row(win, t("Quality on mobile data"), None, cell, s.cellular_bitrate_mbps, |v| update(|p| p.cellular_bitrate_mbps = v)));
    g.add(&widgets::switch_row(t("Play the next episode automatically"), None, None, s.autoplay_next, |v| update(|p| p.autoplay_next = v)));
    g.add(&widgets::choice_row(win, t("Intros and recaps"), None, skip_modes(), s.skip_intro.clone(), |v| update(|p| p.skip_intro = v)));
    g.add(&widgets::choice_row(win, t("Credits"), None, skip_modes(), s.skip_outro.clone(), |v| update(|p| p.skip_outro = v)));
    body.append(&g.root);

    let g = Group::new(Some(t("Player")));
    let steps: Vec<(u32, String)> = SEEK_STEPS.iter().map(|v| (*v, p("{n} second", "{n} seconds", *v as i64, &[]))).collect();
    g.add(&widgets::choice_row(win, t("Skip forward and back by"), None, steps, s.seek_step_seconds, |v| update(|p| p.seek_step_seconds = v)));
    g.add(&widgets::switch_row(t("Swipe gestures"), Some(t("Up and down for volume, sideways to seek, double-tap a side to skip")), None, s.gestures, |v| update(|p| p.gestures = v)));
    // One engine here (GStreamer): Android's Media3 / mpv choice and mpv's decoding switch don't apply.
    g.add(&widgets::row(t("Video player"), Some(t("GStreamer, with your server converting what it can't play")), None));
    g.add(&widgets::switch_row(
        t("Let other devices control this phone"),
        Some(t("While JellyCtrl is open, the Jellyfin web app or another phone signed in to your account can play, pause and seek here. Nothing new starts while the app is locked.")),
        None,
        s.remote_control,
        |v| update(|p| p.remote_control = v),
    ));
    g.add(&widgets::switch_row(
        t("Save playback diagnostics"),
        Some(t("Keeps technical facts about playback (codecs, buffering, dropped frames, never titles or addresses) in a small file on this phone, to look into a video that stalls")),
        None,
        s.playback_diagnostics,
        |v| {
            update(|p| p.playback_diagnostics = v);
            if !v {
                let p = crate::player::diag::path();
                let _ = std::fs::remove_file(p.with_extension("log.1"));
                let _ = std::fs::remove_file(p);
            }
        },
    ));
    g.add(&widgets::switch_row(
        t("Audio passthrough"),
        Some(t("Send Dolby and DTS sound untouched to a TV, receiver or soundbar that decodes it itself (over HDMI or USB). Everything else is decoded on the phone as usual.")),
        None,
        s.audio_passthrough,
        |v| update(|p| p.audio_passthrough = v),
    ));
    body.append(&g.root);

    let g = Group::new(Some(t("Subtitle look"))).with_footer(t("Applies to text subtitles. Picture subtitles (PGS, DVD) are drawn as they are."));
    let sizes: Vec<(u32, String)> = prefs::SUBTITLE_SIZES.iter().map(|v| (*v, f("{a0}%", &[("a0", v)]))).collect();
    g.add(&widgets::choice_row(win, t("Subtitle size"), None, sizes, s.subtitle_size_percent, |v| update(|p| p.subtitle_size_percent = v)));
    g.add(&widgets::choice_row(win, t("Subtitle colour"), None, subtitle_colours(), s.subtitle_color.clone(), |v| update(|p| p.subtitle_color = v)));
    body.append(&g.root);

    // Language and subtitle preferences live on the server, in your user configuration.
    let langs = Group::new(Some(t("Audio and subtitles"))).with_footer(t("Saved to your Jellyfin account, so other apps use them too."));
    langs.set_visible(false);
    body.append(&langs.root);
    load_user_config(win, &langs);

    let g = Group::new(Some(t("Music and downloads")));
    let music: Vec<(u32, String)> = KBPS.iter().map(|v| (*v, if *v == 1411 { t("Original files").to_string() } else { kbps(*v) })).collect();
    g.add(&widgets::choice_row(win, t("Music quality"), None, music, s.music_bitrate_kbps, |v| update(|p| p.music_bitrate_kbps = v)));
    g.add(&widgets::switch_row(t("Download on Wi-Fi only"), None, None, s.download_wifi_only, |v| update(|p| p.download_wifi_only = v)));
    body.append(&g.root);

    let g = Group::new(Some(t("Downloads"))).with_footer(t("Original files keep every audio track and subtitle. A lower quality is converted by your server (video to H.264 and AAC, music to MP3), which takes up less room; text subtitles are saved next to it. Downloads that lose their connection carry on once the phone is back online."));
    let mut dv = vec![(0u32, t("Original file").to_string())];
    dv.extend(DOWNLOAD_MBPS.iter().skip(1).map(|v| (*v, mbps(*v))));
    g.add(&widgets::choice_row(win, t("Video quality"), None, dv, s.download_video_mbps, |v| update(|p| p.download_video_mbps = v)));
    let dm: Vec<(u32, String)> = DOWNLOAD_KBPS.iter().map(|v| (*v, if *v == 0 { t("Original file").to_string() } else { kbps(*v) })).collect();
    g.add(&widgets::choice_row(win, t("Music quality"), None, dm, s.download_music_kbps, |v| update(|p| p.download_music_kbps = v)));
    let lim: Vec<(u32, String)> = LIMIT_GB.iter().map(|v| (*v, if *v == 0 { t("No limit").to_string() } else { gb(*v) })).collect();
    g.add(&widgets::choice_row(win, t("Space for downloads"), None, lim, s.download_limit_gb, |v| update(|p| p.download_limit_gb = v)));
    body.append(&g.root);

    body.append(&crate::ui::backup::group(win));
}

/// Privacy and security: the shared Ctrl series app lock.
fn privacy_group(win: &Window, s: &prefs::Prefs) -> Group {
    let lock_on = lock::enabled();
    let g = Group::new(Some(t("Privacy and security")));
    if lock_on {
        g.set_footer(Some(t("Music that's already playing and downloads in progress carry on while JellyCtrl is locked, with their controls on the lock screen. They keep the sign-in they need in memory until they stop; anything new needs an unlock.")));
    }
    let w = win.clone();
    g.add(&widgets::switch_row(
        t("App lock"),
        Some(t("Ask for an app PIN (and optionally your fingerprint) when opening JellyCtrl. While locked, your sign-ins stay encrypted with the PIN.")),
        Some("system-lock-screen-symbolic"),
        lock_on,
        move |on| {
            if on == lock::enabled() {
                return;
            }
            let w2 = w.clone();
            crate::ui::lock::pin_request(&w, if on { Request::Enable } else { Request::Disable }, move || w2.toast(t("Saved")));
        },
    ));
    if lock_on {
        let w = win.clone();
        g.add(&widgets::nav_row(t("Change app PIN"), Some(&f("At least {a0} digits, separate from your phone's PIN", &[("a0", &lock::PIN_MIN)])), Some("dialog-password-symbolic"), move || {
            let w2 = w.clone();
            crate::ui::lock::pin_request(&w, Request::Change, move || w2.toast(t("Saved")));
        }));
        let fp = widgets::switch_row(
            t("Unlock with fingerprint"),
            Some(t("Only strong biometrics such as your fingerprint, checked by the phone's secure hardware. The PIN is still needed after a restart and every 72 hours.")),
            Some("auth-fingerprint-symbolic"),
            lock::biometric_enabled(),
            |_| {},
        );
        let w = win.clone();
        let fp2 = fp.clone();
        // Turning it on needs a fingerprint match first.
        fp.connect_active_notify(move |r| {
            if r.is_active() == lock::biometric_enabled() {
                return;
            }
            if !r.is_active() {
                lock::disable_biometric();
                return;
            }
            let (w, fp2) = (w.clone(), fp2.clone());
            rt::spawn_local(async move {
                let fingers = crate::ui::lock::fingers().await;
                if fingers.as_deref().is_none_or(str::is_empty) {
                    w.toast(t("Set up a fingerprint on this phone first"));
                    fp2.set_active(false);
                    return;
                }
                w.toast(t("Confirm your fingerprint"));
                if crate::ui::lock::verify_fingerprint().await && lock::enable_biometric(&fingers.unwrap_or_default()) {
                    w.toast(t("Saved"));
                } else {
                    w.toast(t("Couldn't set up fingerprint unlock"));
                    fp2.set_active(false);
                }
            });
        });
        g.add(&fp);
        g.add(&widgets::choice_row(win, t("Lock again"), Some("preferences-system-time-symbolic"), lock_timeouts(), s.lock_timeout.clone(), |v| update(|p| p.lock_timeout = v)));
    }
    g
}

/// Reads your Jellyfin user configuration and shows its language and subtitle choices.
fn load_user_config(win: &Window, g: &Group) {
    let Some(client) = accounts::client() else { return };
    let (win, g) = (win.clone(), g.clone());
    rt::spawn_local(async move {
        let c2 = client.clone();
        let Ok(me) = rt::run(async move { c2.current_user_raw().await }).await else { return };
        let cfg = Rc::new(RefCell::new(me.get("Configuration").cloned().filter(Value::is_object).unwrap_or_else(|| serde_json::json!({}))));
        let save: Rc<dyn Fn(&str, Value)> = {
            let (cfg, win, client) = (cfg.clone(), win.clone(), client.clone());
            Rc::new(move |key: &str, v: Value| {
                cfg.borrow_mut()[key] = v;
                let body = cfg.borrow().clone();
                let c = client.clone();
                widgets::spawn(&win, async move { c.update_user_configuration(&body).await }, |_| {});
            })
        };
        let text = |k: &str| cfg.borrow().get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let flag = |k: &str, d: bool| cfg.borrow().get(k).and_then(|v| v.as_bool()).unwrap_or(d);
        let mut langs: Vec<(String, String)> = vec![(String::new(), t("Whatever the file uses").into())];
        langs.extend(LANGS.iter().map(|(c, n)| (c.to_string(), n.to_string())));
        let with_current = |cur: String| {
            let mut l = langs.clone();
            if !cur.is_empty() && !l.iter().any(|(c, _)| *c == cur) {
                l.push((cur.clone(), cur));
            }
            l
        };
        let sv = save.clone();
        g.add(&widgets::choice_row(&win, t("Audio language"), None, with_current(text("AudioLanguagePreference")), text("AudioLanguagePreference"), move |v| sv("AudioLanguagePreference", Value::String(v))));
        let sv = save.clone();
        g.add(&widgets::switch_row(t("Prefer the file's default audio"), None, None, flag("PlayDefaultAudioTrack", true), move |v| sv("PlayDefaultAudioTrack", Value::Bool(v))));
        let sv = save.clone();
        g.add(&widgets::choice_row(&win, t("Subtitle language"), None, with_current(text("SubtitleLanguagePreference")), text("SubtitleLanguagePreference"), move |v| sv("SubtitleLanguagePreference", Value::String(v))));
        let modes = vec![
            ("Default".to_string(), t("As set in the file").to_string()),
            ("Always".into(), t("Always show").into()),
            ("OnlyForced".into(), t("Only forced subtitles").into()),
            ("Smart".into(), t("When the audio is in another language").into()),
            ("None".into(), t("Never show").into()),
        ];
        let mode = Some(text("SubtitleMode")).filter(|m| !m.is_empty()).unwrap_or_else(|| "Default".into());
        let sv = save.clone();
        g.add(&widgets::choice_row(&win, t("Show subtitles"), None, modes, mode, move |v| sv("SubtitleMode", Value::String(v))));
        let sv = save.clone();
        g.add(&widgets::switch_row(t("Remember my audio choices"), None, None, flag("RememberAudioSelections", true), move |v| sv("RememberAudioSelections", Value::Bool(v))));
        let sv = save.clone();
        g.add(&widgets::switch_row(t("Remember my subtitle choices"), None, None, flag("RememberSubtitleSelections", true), move |v| sv("RememberSubtitleSelections", Value::Bool(v))));
        let sv = save.clone();
        g.add(&widgets::switch_row(t("Hide watched items in New"), None, None, flag("HidePlayedInLatest", true), move |v| sv("HidePlayedInLatest", Value::Bool(v))));
        g.set_visible(true);
    });
}
