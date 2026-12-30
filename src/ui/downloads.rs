// SPDX-License-Identifier: GPL-3.0-only
//! The Downloads page (DownloadsScreen.kt), the Download button on an item's page and the download
//! choices for a series or season (ItemActions.kt DownloadOptionsSheet, downloadItemWith).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::gdk;

use crate::api::models::Item;
use crate::data::downloads::{self, Entry, Status};
use crate::data::{accounts, prefs};
use crate::i18n::{f, p, t};
use crate::rt;
use crate::ui::fmt;
use crate::ui::widgets;
use crate::ui::window::Window;

const VIDEO_TYPES: [&str; 6] = ["Movie", "Episode", "Video", "MusicVideo", "Trailer", "Recording"];

fn is_video(item: &Item) -> bool {
    item.media_type.as_deref() == Some("Video") || VIDEO_TYPES.contains(&item.kind())
}

/// Whether `item` can be downloaded: a video the server allows, or a season, series or album.
pub fn downloadable(item: &Item) -> bool {
    (is_video(item) && item.can_download) || matches!(item.kind(), "Season" | "Series" | "MusicAlbum")
}

/// For testing on a device (JELLYCTRL_PAGE=download/<item id>): starts downloading that item.
#[cfg(feature = "testhooks")]
pub fn test_download(win: &Window, id: &str) {
    let Some(c) = accounts::client() else { return };
    let (w, id) = (win.clone(), id.to_string());
    rt::spawn_local(async move {
        if let Ok(item) = rt::run(async move { c.item(&id).await }).await {
            download_action(&w, &item);
            open(&w);
        }
    });
}

/// A download's bitrate for the list: Mbps for video, kbps for music.
fn format_bitrate(bps: i64) -> String {
    if bps >= 1_000_000 { f("{a0} Mbps", &[("a0", &(bps / 1_000_000))]) } else { f("{a0} kbps", &[("a0", &(bps / 1000))]) }
}

// ---------------------------------------------------------------- starting a download

/// Asks once whether JellyCtrl may show download notifications (Android's permission question).
pub fn ask_for_notifications_once(win: &Window) {
    if prefs::load().notifications_asked {
        return;
    }
    prefs::update(|p| p.notifications_asked = true);
    let d = adw::AlertDialog::new(Some(t("Notifications")), Some(t("Allow JellyCtrl to show the progress of downloads in a notification? You can change this in Settings.")));
    d.add_responses(&[("no", t("Not now")), ("allow", t("Allow"))]);
    d.set_response_appearance("allow", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("allow"));
    d.set_close_response("no");
    d.connect_response(None, |_, r| {
        if r == "allow" {
            prefs::update(|p| p.notifications_allowed = true);
        }
    });
    d.present(Some(win.widget()));
}

/// Queues `item` (all of it, or its next `next` unwatched episodes) and says how many.
fn start(win: &Window, item: &Item, next: usize) {
    let Some(s) = accounts::active() else {
        win.toast(t("Not signed in"));
        return;
    };
    ask_for_notifications_once(win);
    let (client, key, it) = (s.client.clone(), s.account.key(), item.clone());
    let w = win.clone();
    rt::spawn_local(async move {
        let r = rt::run(downloads::download_item_with(client, key, it, next)).await;
        match r {
            Ok(0) => w.toast(if next > 0 { t("Nothing new to download") } else { t("Couldn't start the download") }),
            Ok(n) => w.toast(&p("Downloading", "Downloading {n} items", n as i64, &[])),
            Err(e) => w.toast(&crate::ui::util::humanize(&e)),
        }
    });
}

/// Download choices for a series or season, with the quality it will use.
fn options_sheet(win: &Window, item: &Item) {
    let d = adw::Dialog::builder().title(f("Download {a0}", &[("a0", &item.name())])).content_width(420).build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_bottom(18);
    let s = prefs::load();
    let note = if s.download_video_mbps > 0 {
        f("Converted to {a0} Mbps by your server. Change it in Settings > Downloads.", &[("a0", &s.download_video_mbps)])
    } else {
        t("Original files. To save room, pick a lower quality in Settings > Downloads.").to_string()
    };
    body.append(&widgets::text(&note, &["dim-label"]));
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let mut choices: Vec<(usize, String)> = vec![(0, if item.kind() == "Series" { t("Every episode") } else { t("This whole season") }.to_string())];
    for n in [1usize, 3, 5, 10] {
        choices.push((n, p("Next unwatched episode", "Next {n} unwatched episodes", n as i64, &[])));
    }
    for (n, label) in choices {
        let (d2, w, it) = (d.clone(), win.clone(), item.clone());
        list.append(&widgets::button_row(&label, None, Some("folder-download-symbolic"), move || {
            d2.close();
            start(&w, &it, n);
        }));
    }
    body.append(&list);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&widgets::sheet_bar(&d.title()));
    tv.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).child(&body).build()));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

/// "Download" from the item menu or the item's page.
pub fn download_action(win: &Window, item: &Item) {
    if downloads::find(&item.id).is_some_and(|e| e.status == Status::Done) {
        win.toast(t("Already downloaded"));
        return;
    }
    // The download list can't be opened: nothing new can be saved in it. The Downloads page explains.
    if downloads::unreadable() {
        win.toast(t("Your download list can't be opened, so nothing new can be downloaded. Open Downloads to see what you can do."));
        return;
    }
    if matches!(item.kind(), "Series" | "Season") {
        options_sheet(win, item);
    } else {
        start(win, item, 0);
    }
}

/// The Download button for an item's page (a round button with a caption): shows the item's
/// download state and updates itself. Hidden for items that can't be downloaded.
pub fn download_button(win: &Window, item: &Item) -> gtk::Widget {
    let col = if crate::ui::widgets::large_text() { gtk::Box::new(gtk::Orientation::Horizontal, 12) } else { gtk::Box::new(gtk::Orientation::Vertical, 6) };
    col.add_css_class("round-action");
    col.set_visible(downloadable(item));
    let b = gtk::Button::builder().css_classes(["circular", "round-action-button"]).halign(gtk::Align::Center).build();
    let label = gtk::Label::builder().css_classes(["caption"]).build();
    col.append(&b);
    col.append(&label);
    let fill = {
        let (b, label, id) = (b.clone(), label.clone(), item.id.clone());
        move || {
            let st = downloads::find(&id).map(|e| (e.status, e.progress()));
            let (icon, text) = match st {
                Some((Status::Done, _)) => ("object-select-symbolic", t("Downloaded").to_string()),
                Some((Status::Running, p)) if p > 0.0 => ("folder-download-symbolic", format!("{} %", (p * 100.0) as i32)),
                Some((Status::Running, _)) | Some((Status::Queued, _)) => ("folder-download-symbolic", t("Downloading").to_string()),
                _ => ("folder-download-symbolic", t("Download").to_string()),
            };
            b.set_icon_name(icon);
            b.set_tooltip_text(Some(&text));
            label.set_label(&text);
            if matches!(st, Some((Status::Done, _))) { b.add_css_class("active") } else { b.remove_css_class("active") }
        }
    };
    fill();
    downloads::watch(&col, fill);
    let (w, it) = (win.clone(), item.clone());
    b.connect_clicked(move |_| download_action(&w, &it));
    col.upcast()
}

// ---------------------------------------------------------------- the Downloads page

thread_local! {
    static POSTERS: RefCell<HashMap<std::path::PathBuf, gdk::Texture>> = RefCell::new(HashMap::new());
}

fn poster(e: &Entry, item: &Item) -> gtk::Widget {
    let (w, h) = if item.kind() == "Episode" { (96, 54) } else if item.media_type.as_deref() == Some("Audio") { (56, 56) } else { (56, 84) };
    let o = gtk::Overlay::builder().css_classes(["art", "download-poster"]).overflow(gtk::Overflow::Hidden).valign(gtk::Align::Center).build();
    o.set_size_request(w, h);
    o.set_child(Some(&gtk::Box::builder().css_classes(["art-placeholder"]).build()));
    if let Some(path) = downloads::poster_file(e) {
        let tex = POSTERS.with(|m| m.borrow().get(&path).cloned()).or_else(|| {
            let bytes = std::fs::read(&path).ok().filter(|b| crate::picsize::sent_opens(b))?;
            let t = gdk::Texture::from_bytes(&gtk::glib::Bytes::from_owned(bytes)).ok()?;
            POSTERS.with(|m| m.borrow_mut().insert(path.clone(), t.clone()));
            Some(t)
        });
        if let Some(t) = tex {
            o.add_overlay(&gtk::Picture::builder().paintable(&t).content_fit(gtk::ContentFit::Cover).build());
        }
    }
    o.upcast()
}

fn status_text(e: &Entry, wifi_only: bool) -> String {
    match e.status {
        Status::Done => {
            let mut parts = vec![fmt::bytes(e.total_bytes), if e.converted() { f("converted, {a0}", &[("a0", &format_bitrate(e.bitrate))]) } else { t("Original file").into() }];
            if !e.subtitles.is_empty() {
                parts.push(p("{n} subtitle", "{n} subtitles", e.subtitles.len() as i64, &[]));
            }
            parts.join(" · ")
        }
        Status::Running => f("{a0}%  ·  {a1} of {a2}", &[("a0", &((e.progress() * 100.0) as i64)), ("a1", &fmt::bytes(e.downloaded_bytes)), ("a2", &fmt::bytes(e.total_bytes))]),
        Status::Queued => if wifi_only { t("Waiting for Wi-Fi or queue") } else { t("Queued") }.into(),
        Status::Paused => t("Paused").into(),
        Status::Failed => f("Failed: {a0}", &[("a0", &e.error.clone().unwrap_or_else(|| t("unknown error").into()))]),
    }
}

fn confirm_delete(win: &Window, e: &Entry) {
    let d = adw::AlertDialog::new(Some(if e.status == Status::Done { t("Delete download?") } else { t("Cancel download?") }), Some(&e.name));
    d.add_responses(&[("keep", t("Keep")), ("delete", t("Delete"))]);
    d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    d.set_close_response("keep");
    let id = e.item_id.clone();
    d.connect_response(None, move |_, r| {
        if r == "delete" {
            downloads::delete(&id);
        }
    });
    d.present(Some(win.widget()));
}

fn row(win: &Window, e: &Entry, wifi_only: bool) -> gtk::ListBoxRow {
    let item = e.item();
    let r = gtk::ListBoxRow::new();
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    h.set_margin_start(12);
    h.set_margin_end(6);
    h.set_margin_top(10);
    h.set_margin_bottom(10);
    h.append(&poster(e, &item));
    let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
    col.set_hexpand(true);
    col.set_valign(gtk::Align::Center);
    let title = match &e.series_name {
        Some(s) => format!("{s} · {}", e.name),
        None => e.name.clone(),
    };
    col.append(&gtk::Label::builder().label(&title).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).build());
    col.append(&gtk::Label::builder().label(status_text(e, wifi_only)).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption", "dim-label"]).build());
    if e.status == Status::Running {
        col.append(&widgets::progress(e.progress(), "accent"));
    }
    h.append(&col);
    if matches!(e.status, Status::Failed | Status::Paused) {
        let id = e.item_id.clone();
        let b = widgets::icon_button("view-refresh-symbolic", t("Retry"), move |_| downloads::retry(&id));
        b.set_valign(gtk::Align::Center);
        h.append(&b);
    }
    let (w, e2) = (win.clone(), e.clone());
    let del = widgets::icon_button("user-trash-symbolic", t("Delete"), move |_| confirm_delete(&w, &e2));
    del.set_valign(gtk::Align::Center);
    h.append(&del);
    r.set_child(Some(&h));
    r.set_activatable(e.status == Status::Done);
    if e.status == Status::Done {
        let (w, id) = (win.clone(), e.item_id.clone());
        let play = std::rc::Rc::new(move || {
            if item.media_type.as_deref() == Some("Audio") {
                crate::music::play_items(&w, vec![item.clone()], 0, false);
            } else {
                crate::player::play(&w, &id, None);
            }
        });
        // A row's "activate" is the Enter key only; a tap comes through the click.
        let p2 = play.clone();
        r.connect_activate(move |_| p2());
        let click = gtk::GestureClick::new();
        click.connect_released(move |g, n, _, _| {
            if n == 1 {
                g.set_state(gtk::EventSequenceState::Claimed);
                play();
            }
        });
        r.add_controller(click);
    }
    r
}

/// The keyring doesn't answer, so nothing is known about the list: no "Start empty" here.
fn silent_view() -> gtk::Widget {
    widgets::empty_with_button(
        "system-lock-screen-symbolic",
        t("Waiting for the keyring"),
        Some(t("This phone's keyring isn't answering, and it keeps the key to your download list. Nothing is lost: JellyCtrl goes on by itself when the keyring answers.")),
        t("Try again"),
        || rt::spawn_local(downloads::retry_unreadable()),
    )
    .upcast()
}

/// "Can't open your downloads", with Try again and Start empty.
fn unreadable_view(win: &Window) -> gtk::Widget {
    let s = widgets::empty_with_button(
        "system-lock-screen-symbolic",
        t("Can't open your downloads"),
        Some(t("The list of your downloads is stored encrypted on this phone, and the key that opens it is missing from the phone's secure storage or no longer matches. Nothing has been deleted or changed. Try again first; restarting the phone can help too.")),
        t("Try again"),
        || rt::spawn_local(downloads::retry_unreadable()),
    );
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&s);
    let empty = gtk::Button::builder().label(t("Start empty")).css_classes(["flat", "dim-label"]).halign(gtk::Align::Center).margin_bottom(16).build();
    crate::ui::fit::button(&empty);
    let w = win.clone();
    empty.connect_clicked(move |_| {
        let d = adw::AlertDialog::new(
            Some(t("Start with an empty download list?")),
            Some(t("Only do this if trying again doesn't help. The list that can't be opened is kept aside on this phone, not deleted, but JellyCtrl won't show it. The downloaded files stay on the phone too, without being listed: download a title again to get it back in the list.")),
        );
        d.add_responses(&[("cancel", t("Cancel")), ("empty", t("Start empty"))]);
        d.set_response_appearance("empty", adw::ResponseAppearance::Destructive);
        d.set_close_response("cancel");
        d.connect_response(None, |_, r| {
            if r == "empty" {
                rt::spawn_local(downloads::start_empty());
            }
        });
        d.present(Some(w.widget()));
    });
    col.append(&empty);
    col.upcast()
}

pub fn open(win: &Window) {
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    let (page, header) = widgets::page(&t("Downloads").replace("Download", "Down\u{ad}load").replace("Téléchargement", "Télécharge\u{ad}ment"), &stack);
    let used = gtk::Label::builder().css_classes(["dim-label", "numeric"]).build();
    header.pack_end(&used);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    list.add_css_class("group-body");
    list.set_margin_top(8);
    let col = widgets::column();
    col.append(&list);
    // What a damaged list left behind: named here, never removed by itself.
    let strays = adw::ActionRow::builder().title(t("Files that aren't in the list")).title_lines(0).subtitle_lines(0).build();
    let remove = gtk::Button::builder().label(t("Remove")).css_classes(["flat", "error"]).valign(gtk::Align::Center).build();
    strays.add_suffix(&remove);
    let strays_box = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list", "group-body"]).margin_top(16).visible(false).build();
    strays_box.append(&strays);
    col.append(&strays_box);
    {
        let w = win.clone();
        remove.connect_clicked(move |_| {
            let size: i64 = downloads::strays().unwrap_or_default().iter().map(|x| x.1).sum();
            let w2 = w.clone();
            widgets::confirm(&w, t("Remove these files?"), Some(&f("They take up {size}. They belong to downloads that are no longer in the list, so JellyCtrl can't play them. To get one back instead, download its title again.", &[("size", &fmt::bytes(size))])), t("Remove"), true, move || {
                if !downloads::remove_strays() {
                    w2.toast(t("Not every file could be removed. Try again."));
                }
            });
        });
    }
    stack.add_named(&widgets::loading(), Some("loading"));
    stack.add_named(&widgets::scroll(&col), Some("list"));
    stack.add_named(&widgets::empty("folder-download-symbolic", t("Nothing downloaded"), Some(t("Download a film, an episode, a whole season or an album to watch it without a connection."))), Some("empty"));
    stack.add_named(&unreadable_view(win), Some("unreadable"));
    stack.add_named(&silent_view(), Some("silent"));
    type Sig = Vec<(String, Status, i64, usize, bool)>;
    let last: Rc<RefCell<Sig>> = Rc::new(RefCell::new(vec![]));
    let fill = {
        let (win, stack, list, used, last) = (win.clone(), stack.clone(), list.clone(), used.clone(), last.clone());
        move || {
            if !downloads::loaded() {
                stack.set_visible_child_name("loading");
                return;
            }
            if downloads::unreadable() {
                used.set_visible(false);
                stack.set_visible_child_name(if downloads::silent() { "silent" } else { "unreadable" });
                return;
            }
            let mut entries = downloads::entries();
            let left = downloads::strays().unwrap_or_default();
            strays_box.set_visible(!left.is_empty());
            strays.set_subtitle(&p("{n} file, {size}", "{n} files, {size}", left.len() as i64, &[("size", &fmt::bytes(left.iter().map(|x| x.1).sum()))]));
            used.set_visible(!entries.is_empty() || !left.is_empty());
            used.set_label(&fmt::bytes(downloads::used_bytes()));
            list.set_visible(!entries.is_empty());
            if entries.is_empty() && !left.is_empty() {
                last.replace(vec![]);
                list.remove_all();
                stack.set_visible_child_name("list");
                return;
            }
            if entries.is_empty() {
                stack.set_visible_child_name("empty");
                return;
            }
            entries.sort_by_cached_key(|e| {
                let it = e.item();
                (e.status == Status::Done, e.series_name.clone().unwrap_or_else(|| e.name.clone()).to_lowercase(), it.parent_index_number.unwrap_or(0), it.index_number.unwrap_or(0))
            });
            let wifi_only = prefs::load().download_wifi_only;
            let sig: Sig = entries.iter().map(|e| (e.item_id.clone(), e.status, e.downloaded_bytes, e.subtitles.len(), wifi_only)).collect();
            if *last.borrow() == sig && list.first_child().is_some() {
                stack.set_visible_child_name("list");
                return;
            }
            let old = last.replace(sig.clone());
            // The button that was tapped goes with its row, the focus moves to the first row, and the list would follow it to
            // the top: the next tap in the same place would be for another film. (Until a key is pressed.)
            if let Some(v) = list.ancestor(gtk::Viewport::static_type()).and_downcast::<gtk::Viewport>() {
                v.set_scroll_to_focus(false);
            }
            // Only what changed is built anew while the same titles are listed: a button that was just put there gets no tap
            // before the next picture is drawn, and one download would do that to every row each second.
            if list.first_child().is_some() && old.iter().map(|x| &x.0).eq(sig.iter().map(|x| &x.0)) {
                for (i, e) in entries.iter().enumerate().filter(|(i, _)| old[*i] != sig[*i]) {
                    if let Some(r) = list.row_at_index(i as i32) {
                        list.remove(&r);
                    }
                    list.insert(&row(&win, e, wifi_only), i as i32);
                }
                stack.set_visible_child_name("list");
                return;
            }
            list.remove_all();
            for e in &entries {
                list.append(&row(&win, e, wifi_only));
            }
            stack.set_visible_child_name("list");
        }
    };
    fill();
    {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let list = list.downgrade();
        keys.connect_key_pressed(move |_, _, _, _| {
            if let Some(v) = list.upgrade().and_then(|l| l.ancestor(gtk::Viewport::static_type())).and_downcast::<gtk::Viewport>() {
                v.set_scroll_to_focus(true);
            }
            gtk::glib::Propagation::Proceed
        });
        page.add_controller(keys);
    }
    // Not while a finger is down: the button under it would go with its row, and that tap would do nothing.
    let (fill, waiting) = (Rc::new(fill), Rc::new(std::cell::Cell::new(false)));
    downloads::watch(&stack, move || {
        if waiting.replace(true) {
            return;
        }
        let (fill, waiting) = (fill.clone(), waiting.clone());
        rt::spawn_local(async move {
            rt::finger_up().await;
            waiting.set(false);
            fill();
        });
    });
    win.push(&page);
}

/// A row summary for the You page: "2 ready offline", or that the list can't be opened.
pub fn summary() -> Option<String> {
    if downloads::unreadable() {
        return Some(t("Can't be opened: tap to see why").into());
    }
    let ready = downloads::entries().iter().filter(|e| e.status == Status::Done).count();
    (ready > 0).then(|| p("{n} ready offline", "{n} ready offline", ready as i64, &[]))
}
