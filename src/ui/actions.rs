// SPDX-License-Identifier: GPL-3.0-only
//! The item menu (ItemActions.kt): a long press on any card offers play, play from the beginning,
//! shuffle, add to queue, watched, favourite, add to playlist, go to show, download and details.
//! Also the bottom sheet of actions the detail page's "More" uses, and Add to playlist.

use std::rc::Rc;

use adw::prelude::*;

use crate::api::library::{ItemQuery, strings};
use crate::api::models::Item;
use crate::data::accounts;
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::util::humanize;
use crate::ui::widgets;
use crate::ui::window::Window;

/// One line of an action sheet.
pub struct Action {
    pub icon: &'static str,
    pub label: String,
    pub destructive: bool,
    pub on: Rc<dyn Fn()>,
}

impl Action {
    pub fn new(icon: &'static str, label: &str, on: impl Fn() + 'static) -> Self {
        Self { icon, label: label.to_string(), destructive: false, on: Rc::new(on) }
    }
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

/// A bottom sheet with a title and actions; it closes when one is chosen (CtrlSheet + GroupRows).
pub fn action_sheet(win: &Window, title: &str, actions: Vec<Action>) {
    let d = adw::Dialog::builder().content_width(420).build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    for a in actions {
        let r = adw::ActionRow::builder().title(gtk::glib::markup_escape_text(&a.label)).activatable(true).build();
        let img = gtk::Image::from_icon_name(a.icon);
        img.add_css_class(if a.destructive { "error-text" } else { "dim-label" });
        if a.destructive {
            r.add_css_class("error-text");
        }
        r.add_prefix(&img);
        let (d, on) = (d.clone(), a.on.clone());
        r.connect_activated(move |_| {
            d.close();
            on();
        });
        list.append(&r);
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_bottom(18);
    body.append(&gtk::Label::builder().label(title).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).css_classes(["title-3"]).margin_start(12).build());
    body.append(&list);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(620).child(&body).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::builder().show_title(false).build());
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

/// Marks `item` watched or not on the server, then tells every screen.
pub fn set_played(win: &Window, id: &str, played: bool, undo: impl FnOnce() + 'static) {
    let (w, id) = (win.clone(), id.to_string());
    let id2 = id.clone();
    rt::spawn_local(async move {
        let r = rt::run(async move { accounts::require()?.set_played(&id2, played).await }).await;
        match r {
            Ok(()) => {
                crate::data::downloads::marked(&id, played);
                crate::ui::events::emit(&id, Some(played), None)
            }
            Err(e) => {
                undo();
                w.toast(&humanize(&e));
            }
        }
    });
}

/// Adds or removes `item` from the favourites, then tells every screen.
pub fn set_favorite(win: &Window, id: &str, favorite: bool, undo: impl FnOnce() + 'static) {
    let (w, id) = (win.clone(), id.to_string());
    let id2 = id.clone();
    rt::spawn_local(async move {
        let r = rt::run(async move { accounts::require()?.set_favorite(&id2, favorite).await }).await;
        match r {
            Ok(()) => crate::ui::events::emit(&id, None, Some(favorite)),
            Err(e) => {
                undo();
                w.toast(&humanize(&e));
            }
        }
    });
}

/// The long-press menu for any item.
pub fn sheet(win: &Window, item: &Item) {
    let mut a: Vec<Action> = vec![];
    let it = item.clone();
    let played = item.played();
    let fav = item.favorite();
    let w = win.clone();
    if item.is_playable() || item.is_folder {
        let (w, i) = (w.clone(), it.clone());
        a.push(Action::new("media-playback-start-symbolic", t("Play"), move || crate::ui::nav::play(&w, &i, false)));
    }
    if item.position_ticks() > 0 {
        let (w, i) = (w.clone(), it.clone());
        a.push(Action::new("view-refresh-symbolic", t("Play from the beginning"), move || crate::ui::nav::play(&w, &i, true)));
    }
    if item.is_folder {
        let (w, i) = (w.clone(), it.clone());
        a.push(Action::new("media-playlist-shuffle-symbolic", t("Shuffle"), move || crate::ui::nav::shuffle(&w, &i)));
    }
    if item.media_type.as_deref() == Some("Audio") || item.kind() == "MusicAlbum" {
        let (w, i) = (w.clone(), it.clone());
        a.push(Action::new("view-list-bullet-symbolic", t("Add to queue"), move || {
            if i.is_folder {
                crate::music::enqueue_container(&w, &i, false)
            } else {
                crate::music::add_to_queue(vec![i.clone()], false)
            }
        }));
    }
    {
        let (w, id) = (w.clone(), it.id.clone());
        a.push(Action::new(if played { "object-select-symbolic" } else { "object-select-symbolic" }, if played { t("Mark as unwatched") } else { t("Mark as watched") }, move || set_played(&w, &id, !played, || {})));
    }
    {
        let (w, id) = (w.clone(), it.id.clone());
        a.push(Action::new(if fav { "emblem-favorite-symbolic" } else { "heart-outline-symbolic" }, if fav { t("Remove from favourites") } else { t("Add to favourites") }, move || set_favorite(&w, &id, !fav, || {})));
    }
    if item.kind() != "Playlist" && (item.is_playable() || item.is_folder) {
        let (w, i) = (w.clone(), it.clone());
        a.push(Action::new("list-add-symbolic", t("Add to playlist"), move || add_to_playlist(&w, &i)));
    }
    if item.kind() == "Episode" {
        if let Some(sid) = item.series_id.clone() {
            let w = w.clone();
            a.push(Action::new("video-display-symbolic", t("Go to show"), move || crate::ui::detail::open(&w, &sid)));
        }
    }
    if (item.is_playable() && item.media_type.as_deref() == Some("Video")) || matches!(item.kind(), "Season" | "Series" | "MusicAlbum") {
        let (w, i) = (w.clone(), it.clone());
        a.push(Action::new("folder-download-symbolic", t("Download"), move || crate::ui::downloads::download_action(&w, &i)));
    }
    {
        let (w, id) = (w.clone(), it.id.clone());
        a.push(Action::new("help-about-symbolic", t("Details"), move || crate::ui::detail::open(&w, &id)));
    }
    action_sheet(win, item.name(), a);
}

/// Add to playlist: an existing playlist, or a new one with this name (AddToPlaylistDialog).
pub fn add_to_playlist(win: &Window, item: &Item) {
    let media_type = if item.media_type.as_deref() == Some("Audio") || item.kind() == "MusicAlbum" { "Audio" } else { "Video" };
    let d = adw::AlertDialog::new(Some(t("Add to playlist")), None);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let entry = gtk::Entry::builder().placeholder_text(t("New playlist name")).activates_default(true).build();
    crate::ui::hint::fits(&entry);
    crate::ui::widgets::said_as(&entry, t("New playlist name"));
    body.append(&entry);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let stack = gtk::Stack::new();
    stack.add_named(&widgets::loading(), Some("loading"));
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(300).child(&list).build();
    stack.add_named(&sc, Some("list"));
    body.append(&stack);
    d.set_extra_child(Some(&body));
    d.add_responses(&[("cancel", t("Cancel")), ("create", t("Create"))]);
    d.set_response_appearance("create", adw::ResponseAppearance::Suggested);
    d.set_response_enabled("create", false);
    d.set_default_response(Some("create"));
    d.set_close_response("cancel");
    {
        let d = d.clone();
        entry.connect_changed(move |e| d.set_response_enabled("create", !e.text().trim().is_empty()));
    }
    let id = item.id.clone();
    {
        let (win, entry, id) = (win.clone(), entry.clone(), id.clone());
        d.connect_response(None, move |_, r| {
            if r != "create" {
                return;
            }
            let name = entry.text().trim().to_string();
            let (n2, id) = (name.clone(), id.clone());
            let w = win.clone();
            rt::spawn_local(async move {
                let r = rt::run(async move { accounts::require()?.create_playlist(&n2, &[id], Some(media_type)).await }).await;
                w.toast(&match r {
                    Ok(_) => f("Created {a0}", &[("a0", &name)]),
                    Err(e) => humanize(&e),
                });
            });
        });
    }
    let (win2, d2, list2, stack2) = (win.clone(), d.clone(), list.clone(), stack.clone());
    rt::spawn_local(async move {
        let q = ItemQuery { include_item_types: strings(&["Playlist"]), recursive: true, ..Default::default() };
        let r = rt::run(async move { accounts::require()?.items(&q, 0, 200).await }).await;
        match r {
            Ok(res) => {
                for pl in res.items {
                    let row = adw::ActionRow::builder().title(gtk::glib::markup_escape_text(pl.name())).activatable(true).build();
                    let (w, d, id, pl) = (win2.clone(), d2.clone(), id.clone(), pl.clone());
                    row.connect_activated(move |_| {
                        d.close();
                        let (w, id, pl) = (w.clone(), id.clone(), pl.clone());
                        rt::spawn_local(async move {
                            let pid = pl.id.clone();
                            let r = rt::run(async move { accounts::require()?.add_to_playlist(&pid, &[id]).await }).await;
                            w.toast(&match r {
                                Ok(()) => f("Added to {a0}", &[("a0", &pl.name())]),
                                Err(e) => humanize(&e),
                            });
                        });
                    });
                    list2.append(&row);
                }
                stack2.set_visible_child_name("list");
                list2.set_visible(list2.first_child().is_some());
            }
            Err(e) => {
                stack2.add_named(&widgets::text(&humanize(&e), &["error-text"]), Some("error"));
                stack2.set_visible_child_name("error");
            }
        }
    });
    d.present(Some(win.widget()));
}
