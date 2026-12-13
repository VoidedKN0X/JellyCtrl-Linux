// SPDX-License-Identifier: GPL-3.0-only
//! Poster cards and the horizontal rows of them (Cards.kt): artwork with a watched mark, an
//! unwatched count or a progress line, the title and a mono second line.

use std::rc::Rc;

use adw::prelude::*;

use crate::api::Client;
use crate::api::models::Item;
use crate::i18n::t;
use crate::ui::fmt;
use crate::ui::images;
use crate::ui::window::Window;

/// Side margin of screens (Gutter).
pub const GUTTER: i32 = 18;

/// Makes `w` call `on_long` on a long press or right click (the item menu).
pub fn on_long_press(w: &impl IsA<gtk::Widget>, on_long: Rc<dyn Fn()>) {
    let lp = gtk::GestureLongPress::new();
    lp.set_propagation_phase(gtk::PropagationPhase::Capture);
    let f = on_long.clone();
    lp.connect_pressed(move |g, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        f();
    });
    w.add_controller(lp);
    let rc = gtk::GestureClick::builder().button(3).build();
    rc.connect_pressed(move |g, _, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        on_long();
    });
    w.add_controller(rc);
}

/// The artwork part of a card, with its marks.
pub fn artwork(client: &Client, item: &Item, width: i32, landscape: bool) -> gtk::Overlay {
    let aspect = if landscape { 16.0 / 9.0 } else { fmt::poster_aspect(item) };
    let height = (width as f64 / aspect).round() as i32;
    let url = if landscape { client.landscape_image(item, (width * 2).max(320)) } else { client.primary_image(item, (width * 2).max(240)) };
    let art = images::art(url.as_deref(), width, height, Some(item.name()), "poster");
    let ud = item.user_data.clone().unwrap_or_default();
    match ud.unplayed_item_count {
        Some(n) if item.is_folder && n > 0 => {
            let l = gtk::Label::builder().label(n.to_string()).css_classes(["poster-count"]).halign(gtk::Align::End).valign(gtk::Align::Start).build();
            art.add_overlay(&l);
        }
        _ if ud.played => {
            let i = gtk::Image::builder().icon_name("object-select-symbolic").css_classes(["poster-played"]).halign(gtk::Align::End).valign(gtk::Align::Start).tooltip_text(t("Watched")).build();
            art.add_overlay(&i);
        }
        _ => {}
    }
    if let Some(p) = fmt::resume_progress(item) {
        let bar = gtk::ProgressBar::builder().fraction(p).css_classes(["art-progress"]).valign(gtk::Align::End).build();
        art.add_overlay(&bar);
    }
    art
}

/// A poster card. `width` in pixels; `subtitle` replaces the usual second line when set.
pub fn poster_card(win: &Window, client: &Client, item: &Item, width: i32, landscape: bool, subtitle: Option<String>, on_long: Option<Rc<dyn Fn()>>) -> gtk::Button {
    let b = gtk::Button::builder().css_classes(["card-button", "flat"]).build();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_size_request(width, -1);
    col.append(&artwork(client, item, width, landscape));
    let title = if landscape && item.kind() == "Episode" { item.series_name.clone().unwrap_or_else(|| item.name().into()) } else { fmt::card_title(item) };
    col.append(&gtk::Label::builder().label(&title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(1).css_classes(["card-title"]).build());
    let sub = subtitle.or_else(|| {
        if landscape {
            let parts: Vec<String> = [fmt::episode_code(item), fmt::time_left(item)].into_iter().flatten().collect();
            if parts.is_empty() { fmt::subtitle_line(item) } else { Some(parts.join("  ")) }
        } else {
            fmt::subtitle_line(item)
        }
    });
    if let Some(s) = sub.filter(|s| !s.trim().is_empty()) {
        col.append(&gtk::Label::builder().label(&s).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(1).css_classes(["card-subtitle"]).build());
    }
    b.set_child(Some(&col));
    b.set_tooltip_text(Some(&title));
    let (w, it) = (win.clone(), item.clone());
    b.connect_clicked(move |_| crate::ui::nav::open_item(&w, &it));
    if let Some(f) = on_long {
        on_long_press(&b, f);
    }
    b
}

/// A row heading; with `on_more` the whole heading opens the full list ("SEE ALL").
pub fn section_header(title: &str, on_more: Option<Rc<dyn Fn()>>) -> gtk::Widget {
    let row = gtk::Box::builder().spacing(12).margin_start(GUTTER).margin_end(GUTTER).margin_top(22).margin_bottom(10).build();
    row.append(&gtk::Label::builder().label(title).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["section-title"]).build());
    match on_more {
        Some(f) => {
            row.append(&crate::ui::widgets::label(t("See all")));
            let b = gtk::Button::builder().child(&row).css_classes(["flat", "section-button"]).build();
            b.connect_clicked(move |_| f());
            b.upcast()
        }
        None => row.upcast(),
    }
}

/// Card width for a row of these items.
pub fn row_card_width(items: &[Item], landscape: bool) -> i32 {
    if landscape {
        return 260;
    }
    match items.first().map(fmt::poster_aspect) {
        Some(a) if (a - 1.0).abs() < 0.01 => 148,
        Some(a) if (a - 16.0 / 9.0).abs() < 0.01 => 240,
        _ => 124,
    }
}

/// A titled, horizontally scrolling row of cards (ItemRow). Nothing when `items` is empty.
pub fn item_row(
    win: &Window,
    client: &Client,
    title: &str,
    items: &[Item],
    landscape: bool,
    on_more: Option<Rc<dyn Fn()>>,
    subtitle_of: Option<&dyn Fn(&Item) -> Option<String>>,
    long_press: bool,
) -> Option<gtk::Widget> {
    if items.is_empty() {
        return None;
    }
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&section_header(title, on_more));
    let strip = gtk::Box::builder().spacing(14).margin_start(GUTTER).margin_end(GUTTER).build();
    let width = row_card_width(items, landscape);
    let mut seen = std::collections::HashSet::new();
    for it in items {
        if !seen.insert(it.id.clone()) {
            continue;
        }
        let long: Option<Rc<dyn Fn()>> = if long_press {
            let (w, i) = (win.clone(), it.clone());
            Some(Rc::new(move || crate::ui::actions::sheet(&w, &i)))
        } else {
            None
        };
        let sub = subtitle_of.and_then(|f| f(it));
        strip.append(&poster_card(win, client, it, width, landscape, sub, long));
    }
    let sc = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&strip).build();
    col.append(&sc);
    Some(col.upcast())
}
