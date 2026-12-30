// SPDX-License-Identifier: GPL-3.0-only
pub mod calm;
pub mod inview;
pub mod room;
pub mod through;
pub mod touchtext;
pub mod unreadable;
pub mod fit;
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
pub mod cover;
pub mod covered;
pub mod lock;
pub mod nav;
pub mod photo;
pub mod pull;
pub mod remote;
pub mod search;
pub mod settings;
pub mod signin;
pub mod syncplay;
pub mod util;
pub mod hint;
pub mod widgets;
pub mod window;
pub mod you;

use window::Window;

/// Opens what a link, a notification or JELLYCTRL_PAGE points at: "item/<id>", "library/<id>",
/// "you", "settings", "downloads", "favorites", "livetv", "remote", "syncplay", "admin",
/// "now-playing", "play/<id>", "app-lock", or a tab name.
pub fn open_target(win: &Window, target: &str) {
    if lock::opens_later(target) {
        return;
    }
    let parts: Vec<&str> = target.split('/').collect();
    let arg = parts.get(1).copied().unwrap_or("");
    match parts[0] {
        "home" | "search" | "library" if parts.len() == 1 => win.select_tab(parts[0]),
        "item" if !arg.is_empty() => detail::open(win, arg),
        // For testing: the item menu of <id>, and a jellyctrl:// link (the rest after "link/").
        "menu" if !arg.is_empty() => {
            let (w, id) = (win.clone(), arg.to_string());
            crate::rt::spawn_local(async move {
                let r = crate::rt::run(async move { crate::data::accounts::require()?.item(&id).await }).await;
                if let Ok(item) = r {
                    actions::sheet(&w, &item);
                }
            });
        }
        "link" => links::open_external(win, &target["link/".len()..]),
        "library" => library::open_library(win, arg, parts.get(2).copied().unwrap_or(""), parts.get(3).copied()),
        "play" if !arg.is_empty() => crate::player::play(win, arg, parts.get(2).and_then(|m| m.parse().ok())),
        "you" => you::open(win),
        #[cfg(feature = "testhooks")]
        "toast" => win.toast("A message that is long enough to wrap over two lines"),
        "settings" => settings::open(win),
        "home-layout" => home_layout::open(win),
        "backup-save" => backup::save(win),
        "backup-restore" => backup::restore(win),
        "accounts" => you::accounts_page(win),
        "quick-connect" => you::quick_connect(win),
        "downloads" => downloads::open(win),
        #[cfg(feature = "testhooks")]
        "download" if !arg.is_empty() => downloads::test_download(win, arg),
        // offline-position/<id>/<ticks>: as if the download was watched offline that far.
        #[cfg(feature = "testhooks")]
        "offline-position" if !arg.is_empty() => {
            if let Some(p) = crate::data::downloads::place(arg, parts.get(2).and_then(|x| x.parse().ok()).unwrap_or(0), false, crate::data::downloads::now_ms()) {
                crate::data::downloads::keep(p);
            }
            downloads::open(win)
        }
        "favorites" => favorites::open(win),
        "livetv" if !arg.is_empty() => livetv::open_tab(win, arg),
        "livetv" => livetv::open(win),
        "remote" => remote::open(win),
        "syncplay" => syncplay::open(win),
        "admin" => admin::open_target(win, &parts),
        "subsearch" if !arg.is_empty() => crate::player::search_subtitles(win, arg, Box::new(|| {})),
        "now-playing" => crate::music::open_now_playing(win),
        // Testing: plays an album, artist or playlist ("music/<id>"), shuffled ("music/<id>/shuffle"),
        // and opens Now playing ("music/<id>/np", "music/<id>/lyrics", "music/<id>/queue").
        "music" if !arg.is_empty() => {
            let (w, id, then) = (win.clone(), arg.to_string(), parts.get(2).map(|s| s.to_string()).unwrap_or_default());
            crate::ui::widgets::spawn(win, async move { crate::data::accounts::require()?.item(&id).await }, move |item| {
                crate::music::play_container(&w, &item, then == "shuffle");
                if !then.is_empty() && then != "shuffle" {
                    crate::music::open_now_playing(&w);
                    if then == "lyrics" || then == "queue" {
                        let w2 = w.clone();
                        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || crate::music::open_panel(&w2, &then));
                    }
                }
            });
        }
        "app-lock" => lock::pin_request(win, lock::Request::Enable, || {}),
        "signin" => signin::open_add(win),
        _ => {}
    }
}
#[allow(dead_code)] // shared, identical in every Ctrl app
pub mod blurbar;
#[cfg(feature = "testhooks")]
pub mod frametest;
pub mod release;
#[cfg(feature = "testhooks")]
pub mod soak;
