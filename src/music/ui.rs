// SPDX-License-Identifier: GPL-3.0-only
//! The mini player and the Now playing screen with its lyrics and queue (NowPlaying.kt).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use super::{Repeat, State};
use crate::api::models::ticks_to_ms;
use crate::i18n::t;
use crate::rt;
use crate::ui::fmt;
use crate::ui::images;
use crate::ui::widgets;
use crate::ui::window::Window;

thread_local! {
    static MINI: RefCell<Option<gtk::Widget>> = const { RefCell::new(None) };
}

fn icon_button(icon: &str, tooltip: &str, css: &[&str], on: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).valign(gtk::Align::Center).build();
    for c in css {
        b.add_css_class(c);
    }
    b.connect_clicked(move |_| on());
    b
}

fn play_icon(playing: bool) -> &'static str {
    if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" }
}

fn play_label(playing: bool) -> &'static str {
    if playing { t("Pause") } else { t("Play") }
}

/// A square picture that follows the song playing.
fn art_picture(size: i32) -> (gtk::Overlay, Rc<dyn Fn(Option<&str>)>) {
    let o = gtk::Overlay::builder().css_classes(["art", "music-art"]).overflow(gtk::Overflow::Hidden).build();
    o.set_size_request(size, size);
    if size > 0 {
        o.set_hexpand(false);
        o.set_vexpand(false);
        o.set_valign(gtk::Align::Center);
    }
    let ph = gtk::Box::builder().css_classes(["art-placeholder"]).hexpand(true).vexpand(true).build();
    ph.append(&gtk::Image::builder().icon_name("audio-x-generic-symbolic").pixel_size(if size > 0 { (size / 3).clamp(16, 96) } else { 48 }).css_classes(["dim-label"]).hexpand(true).valign(gtk::Align::Center).build());
    o.set_child(Some(&ph));
    let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).hexpand(true).vexpand(true).build();
    o.add_overlay(&pic);
    let last: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let set: Rc<dyn Fn(Option<&str>)> = Rc::new(move |url: Option<&str>| {
        if last.borrow().as_deref() == url {
            return;
        }
        last.replace(url.map(str::to_string));
        pic.set_paintable(gtk::gdk::Paintable::NONE);
        if let Some(u) = url {
            images::load(&pic, u);
        }
    });
    (o, set)
}

/// The mini player: a floating card while music plays (one widget for the whole app; it hides
/// itself while nothing is loaded). Tap it for Now playing.
pub fn mini_player(_win: &Window) -> gtk::Widget {
    if let Some(w) = MINI.with(|m| m.borrow().clone()) {
        return w;
    }
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.add_css_class("mini-player");
    card.set_halign(gtk::Align::Fill);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.set_margin_start(8);
    row.set_margin_end(4);
    row.set_margin_top(8);
    row.set_margin_bottom(6);
    let (art, set_art) = art_picture(44);
    art.add_css_class("mini-art");
    row.append(&art);
    let texts = gtk::Box::new(gtk::Orientation::Vertical, 2);
    texts.set_hexpand(true);
    texts.set_valign(gtk::Align::Center);
    let title = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build();
    let artist = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["mono", "dim-label", "caption"]).build();
    texts.append(&title);
    texts.append(&artist);
    row.append(&texts);
    let play = icon_button("media-playback-start-symbolic", t("Play"), &["mini-play"], super::toggle);
    row.append(&play);
    let next = icon_button("media-skip-forward-symbolic", t("Next track"), &["flat"], super::next);
    row.append(&next);
    card.append(&row);
    let bar = gtk::ProgressBar::builder().css_classes(["mini-progress"]).margin_start(20).margin_end(20).build();
    card.append(&bar);
    let click = gtk::GestureClick::new();
    click.connect_released(|g, _, x, y| {
        // Not when a button was tapped.
        if let Some(w) = g.widget() {
            if let Some(hit) = w.pick(x, y, gtk::PickFlags::DEFAULT) {
                if hit.ancestor(gtk::Button::static_type()).is_some() {
                    return;
                }
            }
        }
        if let Some(win) = Window::current() {
            open_now_playing(&win);
        }
    });
    card.add_controller(click);
    let fill = {
        let (card, title, artist, play, bar) = (card.clone(), title.clone(), artist.clone(), play.clone(), bar.clone());
        move |s: &State| {
            card.set_visible(s.has_media());
            if !s.has_media() {
                return;
            }
            title.set_label(s.title.as_deref().unwrap_or(""));
            artist.set_label(s.artist.as_deref().unwrap_or(""));
            play.set_icon_name(play_icon(s.playing));
            play.set_tooltip_text(Some(play_label(s.playing)));
            bar.set_fraction(if s.duration_ms > 0 { (s.position_ms as f64 / s.duration_ms as f64).clamp(0.0, 1.0) } else { 0.0 });
            set_art(s.art.as_deref());
        }
    };
    fill(&super::state());
    super::watch(&card, fill);
    let w: gtk::Widget = card.upcast();
    MINI.with(|m| m.replace(Some(w.clone())));
    w
}

/// How high the mini player is (it grows with the text).
pub fn mini_height() -> i32 {
    MINI.with(|m| m.borrow().clone()).map_or(0, |w| w.measure(gtk::Orientation::Vertical, -1).1)
}

/// The Now playing screen.
pub fn open_now_playing(win: &Window) {
    if win.nav().visible_page().and_then(|p| p.tag()).as_deref() == Some("now-playing") {
        return;
    }
    if let Some(p) = win.nav().find_page("now-playing") {
        win.nav().pop_to_page(&p);
        return;
    }
    let stack = gtk::Stack::new();
    stack.add_named(&widgets::empty("audio-x-generic-symbolic", t("Nothing playing"), Some(t("Play an album, a playlist or a song and it shows up here."))), Some("empty"));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_bottom(16);
    let clamp = adw::Clamp::builder().maximum_size(440).child(&body).build();
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&clamp).build();
    stack.add_named(&sc, Some("player"));

    let header = adw::HeaderBar::new();
    header.set_show_back_button(false);
    header.set_show_end_title_buttons(false);
    let w2 = win.clone();
    header.pack_start(&icon_button("go-down-symbolic", t("Close"), &["square-button"], move || w2.pop()));
    let w2 = win.clone();
    header.pack_end(&icon_button("media-playback-stop-symbolic", t("Stop playback"), &["square-button"], move || {
        super::stop();
        w2.pop();
    }));
    let from = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let from_label = widgets::label(t("Playing from"));
    from_label.set_ellipsize(gtk::pango::EllipsizeMode::None);
    from_label.set_xalign(0.5);
    from.append(&from_label);
    let album = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(24).css_classes(["ctrl-label", "np-album"]).build();
    from.append(&album);
    header.set_title_widget(Some(&from));

    let (art, set_art) = art_picture(-1);
    let aspect = gtk::AspectFrame::builder().ratio(1.0).obey_child(false).child(&art).margin_top(12).build();
    art.set_hexpand(true);
    art.set_vexpand(true);
    // (With little room it gets smaller, never a dot.)
    art.set_size_request(64, 64);
    art.add_css_class("np-art");
    let art_click = gtk::GestureClick::new();
    let w2 = win.clone();
    let tapped = super::finger::taps(&art_click);
    art_click.connect_released(move |_, _, x, y| {
        if let Some(id) = super::current_item_id().filter(|_| tapped(x, y)) {
            crate::ui::detail::open(&w2, &id);
        }
    });
    art.add_controller(art_click);
    body.append(&aspect);
    // On its side there is no room for the cover: it shrank to a dot above the title.
    let cover = aspect.downgrade();
    sc.vadjustment().connect_page_size_notify(move |a| {
        let (cover, room) = (cover.clone(), a.page_size() >= 480.0);
        glib::idle_add_local_once(move || {
            if let Some(c) = cover.upgrade() {
                c.set_visible(room);
            }
        });
    });
    let title = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["title-1"]).margin_top(24).build();
    let artist = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label"]).build();
    body.append(&title);
    body.append(&artist);
    let scale = gtk::Scale::builder().orientation(gtk::Orientation::Horizontal).draw_value(false).margin_top(14).css_classes(["np-seek"]).build();
    scale.set_range(0.0, 1.0);
    body.append(&scale);
    let times = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let pos = gtk::Label::builder().xalign(0.0).hexpand(true).css_classes(["mono", "dim-label", "caption"]).build();
    let dur = gtk::Label::builder().xalign(1.0).css_classes(["mono", "dim-label", "caption"]).build();
    times.append(&pos);
    times.append(&dur);
    body.append(&times);
    // Dragging the bar: the time follows, the seek happens when you let go (a short pause).
    let scrub: Rc<Cell<Option<i64>>> = Rc::new(Cell::new(None));
    let scrub_gen = Rc::new(Cell::new(0u32));
    {
        let (scrub, generation, pos) = (scrub.clone(), scrub_gen.clone(), pos.clone());
        scale.connect_change_value(move |_, _, v| {
            let ms = v.max(0.0) as i64;
            scrub.set(Some(ms));
            pos.set_label(&fmt::clock(ms));
            let n = generation.get().wrapping_add(1);
            generation.set(n);
            let (scrub, generation) = (scrub.clone(), generation.clone());
            glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
                if generation.get() == n {
                    if let Some(ms) = scrub.take() {
                        super::seek_to(ms);
                    }
                }
            });
            glib::Propagation::Proceed
        });
    }

    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    controls.set_margin_top(12);
    controls.set_homogeneous(false);
    let shuffle = icon_button("media-playlist-shuffle-symbolic", t("Shuffle"), &["flat", "np-toggle"], super::toggle_shuffle);
    let prev = icon_button("media-skip-backward-symbolic", t("Previous"), &["np-side"], super::previous);
    let play = icon_button("media-playback-start-symbolic", t("Play"), &["np-play"], super::toggle);
    let next = icon_button("media-skip-forward-symbolic", t("Next"), &["np-side"], super::next);
    let repeat = icon_button("media-playlist-repeat-symbolic", t("Repeat"), &["flat", "np-toggle"], super::cycle_repeat);
    for (i, b) in [&shuffle, &prev, &play, &next, &repeat].into_iter().enumerate() {
        b.set_hexpand(true);
        b.set_halign(match i {
            0 => gtk::Align::Start,
            4 => gtk::Align::End,
            _ => gtk::Align::Center,
        });
        controls.append(b);
    }
    body.append(&controls);
    let panels = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    panels.set_halign(gtk::Align::Center);
    panels.set_margin_top(24);
    let lyr = gtk::Button::builder().css_classes(["panel-button"]).build();
    lyr.set_child(Some(&adw::ButtonContent::builder().icon_name("format-justify-left-symbolic").label(t("Lyrics")).build()));
    let upn = gtk::Button::builder().css_classes(["panel-button"]).build();
    upn.set_child(Some(&adw::ButtonContent::builder().icon_name("view-list-symbolic").label(t("Up next")).build()));
    let w2 = win.clone();
    lyr.connect_clicked(move |_| lyrics_sheet(&w2));
    let w2 = win.clone();
    upn.connect_clicked(move |_| queue_sheet(&w2));
    panels.append(&lyr);
    panels.append(&upn);
    widgets::side_by_side(&panels, 40);
    body.append(&panels);

    let fill = {
        let (stack, album, title, artist, scale, pos, dur, shuffle, play, repeat, scrub) = (stack.clone(), album.clone(), title.clone(), artist.clone(), scale.clone(), pos.clone(), dur.clone(), shuffle.clone(), play.clone(), repeat.clone(), scrub.clone());
        move |s: &State| {
            stack.set_visible_child_name(if s.has_media() { "player" } else { "empty" });
            if !s.has_media() {
                return;
            }
            album.set_label(&s.album.clone().unwrap_or_default().to_uppercase());
            title.set_label(s.title.as_deref().unwrap_or(""));
            artist.set_label(s.artist.as_deref().unwrap_or(""));
            set_art(s.art.as_deref());
            scale.set_range(0.0, s.duration_ms.max(1) as f64);
            let scrubbing = scrub.get();
            if scrubbing.is_none() {
                scale.set_value(s.position_ms as f64);
                pos.set_label(&fmt::clock(s.position_ms));
            }
            dur.set_label(&fmt::clock(s.duration_ms));
            play.set_icon_name(play_icon(s.playing));
            play.set_tooltip_text(Some(play_label(s.playing)));
            if s.shuffle { shuffle.add_css_class("np-on") } else { shuffle.remove_css_class("np-on") }
            repeat.set_icon_name(if s.repeat == Repeat::One { "media-playlist-repeat-song-symbolic" } else { "media-playlist-repeat-symbolic" });
            if s.repeat != Repeat::Off { repeat.add_css_class("np-on") } else { repeat.remove_css_class("np-on") }
        }
    };
    fill(&super::state());
    super::watch(&stack, fill);

    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&stack));
    let page = adw::NavigationPage::builder().title(t("Now playing")).tag("now-playing").child(&tv).build();
    win.push(&page);
}

fn sheet(win: &Window, title: &str, content: &impl IsA<gtk::Widget>) -> adw::Dialog {
    let d = adw::Dialog::builder().title(title).content_width(440).content_height(560).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&widgets::sheet_bar(title));
    tv.set_content(Some(content));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
    d
}

/// The song's lyrics; synced lyrics follow the music, and a tap on a line jumps there.
fn lyrics_sheet(win: &Window) {
    let Some(id) = super::current_item_id() else { return };
    let stack = gtk::Stack::new();
    stack.add_named(&widgets::empty("audio-x-generic-symbolic", t("Loading lyrics"), None), Some("loading"));
    let d = sheet(win, t("Lyrics"), &stack);
    let Some(client) = crate::data::accounts::client() else { return };
    let current_id = Rc::new(RefCell::new(id.clone()));
    let load: Rc<RefCell<Option<Rc<dyn Fn(String)>>>> = Rc::new(RefCell::new(None));
    let loader: Rc<dyn Fn(String)> = {
        let stack = stack.clone();
        Rc::new(move |id: String| {
            if let Some(old) = stack.child_by_name("content") {
                stack.remove(&old);
            }
            stack.set_visible_child_name("loading");
            let (stack, c, id2) = (stack.clone(), client.clone(), id.clone());
            rt::spawn_local(async move {
                let l = rt::run(async move { c.lyrics(&id2).await }).await;
                let lines = l.map(|l| l.lyrics).unwrap_or_default();
                let w: gtk::Widget = if lines.is_empty() {
                    widgets::empty("audio-x-generic-symbolic", t("No lyrics for this song"), None).upcast()
                } else {
                    lyrics_view(lines)
                };
                stack.add_named(&w, Some("content"));
                stack.set_visible_child_name("content");
            });
        })
    };
    load.replace(Some(loader.clone()));
    // The loader holds itself (through `load`): let go when the sheet closes.
    {
        let load = load.clone();
        crate::ui::release::on_close(&stack, move || drop(load.take()));
    }
    loader(id);
    // Another song: its lyrics.
    super::watch(&stack, move |s: &State| {
        if let Some(i) = &s.item_id {
            if *current_id.borrow() != *i {
                current_id.replace(i.clone());
                if let Some(l) = load.borrow().clone() {
                    l(i.clone());
                }
            }
        }
    });
    let _ = d;
}

fn lyrics_view(lines: Vec<crate::api::models::LyricLine>) -> gtk::Widget {
    let synced = lines.iter().any(|l| l.start.is_some());
    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    list.set_margin_start(24);
    list.set_margin_end(24);
    list.set_margin_top(12);
    list.set_margin_bottom(24);
    let mut labels = vec![];
    for l in &lines {
        let lab = gtk::Label::builder().label(if l.text.trim().is_empty() { "♪" } else { &l.text }).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["lyric"]).margin_top(8).margin_bottom(8).build();
        if synced {
            lab.add_css_class("lyric-dim");
        }
        if let Some(start) = l.start {
            let g = gtk::GestureClick::new();
            g.connect_released(move |_, _, _, _| super::seek_to(ticks_to_ms(start)));
            lab.add_controller(g);
        }
        list.append(&lab);
        labels.push(lab);
    }
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&list).build();
    if synced {
        let starts: Vec<Option<i64>> = lines.iter().map(|l| l.start.map(ticks_to_ms)).collect();
        let current = Rc::new(Cell::new(usize::MAX));
        let sc2 = sc.clone();
        super::watch(&sc, move |s: &State| {
            let idx = starts.iter().rposition(|st| st.is_some_and(|ms| ms <= s.position_ms)).unwrap_or(usize::MAX);
            if idx == current.get() {
                return;
            }
            if let Some(old) = labels.get(current.get()) {
                old.remove_css_class("lyric-active");
                old.add_css_class("lyric-dim");
            }
            current.set(idx);
            if let Some(now) = labels.get(idx) {
                now.remove_css_class("lyric-dim");
                now.add_css_class("lyric-active");
                // Keep the line a little below the top.
                if let Some(target) = labels.get(idx.saturating_sub(2)) {
                    if let Some(p) = target.compute_point(&list, &gtk::graphene::Point::new(0.0, 0.0)) {
                        sc2.vadjustment().set_value(p.y() as f64);
                    }
                }
            }
        });
    }
    sc.upcast()
}

/// Up next: tap a song to play it, drag to reorder, × to remove.
fn queue_sheet(win: &Window) {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["queue-list"]).build();
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&list).build();
    sheet(win, t("Up next"), &sc);
    list.connect_row_activated(|_, r| super::skip_to(r.index().max(0) as usize));
    let shown: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(vec![]));
    let shown_index = Rc::new(Cell::new(usize::MAX));
    let first = Rc::new(Cell::new(true));
    let fill = {
        let (list, sc) = (list.clone(), sc.clone());
        move |s: &State| {
            let keys: Vec<u64> = s.queue.iter().map(|e| e.key).collect();
            if *shown.borrow() == keys && shown_index.get() == s.index {
                return;
            }
            shown.replace(keys);
            shown_index.set(s.index);
            list.remove_all();
            for (i, e) in s.queue.iter().enumerate() {
                let current = i == s.index;
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                row.set_margin_start(12);
                row.set_margin_end(8);
                row.set_margin_top(8);
                row.set_margin_bottom(8);
                let n = gtk::Label::builder().label(format!("{:02}", i + 1)).css_classes(["mono", if current { "accent-text" } else { "dim-label" }]).width_chars(3).build();
                row.append(&n);
                let (art, set) = art_picture(44);
                set(e.art.as_deref());
                row.append(&art);
                let texts = gtk::Box::new(gtk::Orientation::Vertical, 2);
                texts.set_hexpand(true);
                texts.set_valign(gtk::Align::Center);
                let tl = gtk::Label::builder().label(e.title()).xalign(0.0).wrap(widgets::large_text()).wrap_mode(gtk::pango::WrapMode::WordChar).lines(if widgets::large_text() { 3 } else { 1 }).ellipsize(gtk::pango::EllipsizeMode::End).build();
                if current {
                    tl.add_css_class("accent-text");
                }
                texts.append(&tl);
                if let Some(a) = e.artist() {
                    texts.append(&gtk::Label::builder().label(a).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label", "caption"]).build());
                }
                row.append(&texts);
                if !current {
                    row.append(&icon_button("window-close-symbolic", t("Remove from queue"), &["flat"], move || super::remove_at(i)));
                }
                let lr = gtk::ListBoxRow::builder().child(&row).activatable(true).build();
                // Drag a song to another place in the queue.
                let drag = gtk::DragSource::builder().actions(gtk::gdk::DragAction::MOVE).build();
                drag.connect_prepare(move |_, _, _| Some(gtk::gdk::ContentProvider::for_value(&(i as u32).to_value())));
                lr.add_controller(drag);
                super::finger::moves(&lr, &lr, &sc, true, super::move_item);
                let drop = gtk::DropTarget::new(u32::static_type(), gtk::gdk::DragAction::MOVE);
                drop.connect_drop(move |_, v, _, _| {
                    if let Ok(from) = v.get::<u32>() {
                        let from = from as usize;
                        if from != i {
                            glib::idle_add_local_once(move || super::move_item(from, i));
                        }
                    }
                    true
                });
                lr.add_controller(drop);
                list.append(&lr);
            }
            if first.replace(false) {
                // Start at the song playing.
                let (sc, idx) = (sc.clone(), s.index);
                let list = list.clone();
                glib::idle_add_local_once(move || {
                    if let Some(r) = list.row_at_index(idx as i32) {
                        if let Some(p) = r.compute_point(&list, &gtk::graphene::Point::new(0.0, 0.0)) {
                            sc.vadjustment().set_value(p.y() as f64);
                        }
                    }
                });
            }
        }
    };
    fill(&super::state());
    super::watch(&list, fill);
}

/// Opens the "lyrics" or "queue" (Up next) panel of Now playing.
pub fn open_panel(win: &Window, which: &str) {
    if which == "lyrics" { lyrics_sheet(win) } else { queue_sheet(win) }
}
