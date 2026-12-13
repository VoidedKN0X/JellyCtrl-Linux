// SPDX-License-Identifier: GPL-3.0-only
pub mod actions;
pub mod backup;
pub mod admin;
pub mod cards;
pub mod detail;
pub mod downloads;
pub mod egg;
pub mod events;
pub mod favorites;
pub mod fmt;
pub mod home;
pub mod home_layout;
pub mod home_tab;
pub mod images;
pub mod library;
pub mod links;
pub mod livetv;
pub mod lock;
pub mod nav;
pub mod photo;
pub mod remote;
pub mod search;
pub mod settings;
pub mod signin;
pub mod syncplay;
pub mod util;
pub mod widgets;
pub mod window;
pub mod you;

use window::Window;

/// Opens what a link, a notification or JELLYCTRL_PAGE points at: "item/<id>", "library/<id>",
/// "you", "settings", "downloads", "favorites", "livetv", "remote", "syncplay", "admin",
/// "now-playing", "play/<id>", "app-lock", or a tab name.
pub fn open_target(win: &Window, target: &str) {
    let parts: Vec<&str> = target.split('/').collect();
    let arg = parts.get(1).copied().unwrap_or("");
    match parts[0] {
        "home" | "search" | "library" if parts.len() == 1 => win.select_tab(parts[0]),
        "item" if !arg.is_empty() => detail::open(win, arg),
        "library" => library::open_library(win, arg, parts.get(2).copied().unwrap_or(""), parts.get(3).copied()),
        "play" if !arg.is_empty() => crate::player::play(win, arg, None),
        "you" => you::open(win),
        "settings" => settings::open(win),
        "home-layout" => home_layout::open(win),
        "backup-save" => backup::save(win),
        "backup-restore" => backup::restore(win),
        "accounts" => you::accounts_page(win),
        "quick-connect" => you::quick_connect(win),
        "downloads" => downloads::open(win),
        "download" if !arg.is_empty() => downloads::test_download(win, arg),
        // offline-position/<id>/<ticks>: as if the download was watched offline that far.
        "offline-position" if !arg.is_empty() => {
            crate::data::downloads::save_offline_progress(arg, parts.get(2).and_then(|x| x.parse().ok()).unwrap_or(0), false);
            downloads::open(win)
        }
        "favorites" => favorites::open(win),
        "livetv" => livetv::open(win),
        "remote" => remote::open(win),
        "syncplay" => syncplay::open(win),
        "admin" => admin::open(win),
        "now-playing" => crate::music::open_now_playing(win),
        "app-lock" => lock::pin_request(win, lock::Request::Enable, || {}),
        "signin" => signin::open_add(win),
        _ => {}
    }
}
