// SPDX-License-Identifier: GPL-3.0-only
//! Settings › Home screen (HomeLayoutScreen.kt): which rows Home shows, and in what order.

use adw::prelude::*;

use crate::data::prefs;
use crate::i18n::{f, t};
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

/// A Home row's name and what it shows.
pub fn section_text(name: &str) -> (&'static str, &'static str) {
    match name {
        "CONTINUE_CARD" => (t("Continue card"), t("The big card with what you watched last")),
        "FEATURED" => (t("New arrivals carousel"), t("Artwork of the newest films and shows")),
        "CONTINUE_WATCHING" => (t("Continue watching"), t("Everything you started and didn't finish")),
        "NEXT_UP" => (t("Next up"), t("The next episode of shows you're watching")),
        "UPCOMING" => (t("Upcoming episodes"), t("Episodes that air soon, with their date")),
        "LIVE_TV" => (t("On TV now"), t("What's on your Live TV channels now")),
        "CONTINUE_LISTENING" => (t("Keep listening"), t("Music and audiobooks you were playing")),
        _ => (t("New in each library"), t("One row per library with what was added last")),
    }
}

/// `order` with `name` moved one place up (-1) or down (+1); unchanged at either end.
pub fn moved(order: &[String], name: &str, delta: i32) -> Vec<String> {
    let mut o = order.to_vec();
    let Some(from) = o.iter().position(|x| x == name) else { return o };
    let to = from as i32 + delta;
    if to < 0 || to as usize >= o.len() {
        return o;
    }
    let x = o.remove(from);
    o.insert(to as usize, x);
    o
}

pub fn open(win: &Window) {
    let body = widgets::column();
    let (page, _) = widgets::page(t("Home screen"), &widgets::scroll(&body));
    fill(&body);
    win.push(&page);
}

fn fill(body: &gtk::Box) {
    while let Some(c) = body.first_child() {
        body.remove(&c);
    }
    let s = prefs::load();
    let order = s.home_rows();
    let g = Group::new(Some(t("Rows, from top to bottom"))).with_footer(t("Switch a row off to hide it, and use the arrows to move it up or down. A row with nothing in it isn't shown either way."));
    let n = order.len();
    for (i, name) in order.iter().enumerate() {
        let (title, sub) = section_text(name);
        let shown = !s.home_hidden.contains(name);
        let r = widgets::row(title, Some(sub), None);
        if !shown {
            r.add_css_class("dim-label");
        }
        for (icon, delta, label, enabled) in [("go-up-symbolic", -1, f("Move {a0} up", &[("a0", &title)]), i > 0), ("go-down-symbolic", 1, f("Move {a0} down", &[("a0", &title)]), i + 1 < n)] {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(&label).css_classes(["flat"]).valign(gtk::Align::Center).sensitive(enabled).build();
            let (name, body) = (name.clone(), body.clone());
            b.connect_clicked(move |_| {
                prefs::update(|p| p.home_order = moved(&p.home_rows(), &name, delta));
                fill(&body);
            });
            r.add_suffix(&b);
        }
        let sw = gtk::Switch::builder().active(shown).valign(gtk::Align::Center).build();
        let (name, body) = (name.clone(), body.clone());
        sw.connect_active_notify(move |sw| {
            let on = sw.is_active();
            prefs::update(|p| {
                p.home_hidden.retain(|x| *x != name);
                if !on {
                    p.home_hidden.push(name.clone());
                }
            });
            let b = body.clone();
            gtk::glib::idle_add_local_once(move || fill(&b));
        });
        r.add_suffix(&sw);
        g.add(&r);
    }
    body.append(&g.root);
    let g = Group::new(None);
    let b = body.clone();
    g.add(&widgets::button_row(t("Back to the standard layout"), Some(t("Every row on, in the order JellyCtrl comes with.")), Some("edit-undo-symbolic"), move || {
        prefs::update(|p| {
            p.home_order = prefs::HOME_SECTIONS.iter().map(|s| s.to_string()).collect();
            p.home_hidden.clear();
        });
        fill(&b);
    }));
    body.append(&g.root);
}

#[cfg(test)]
mod tests {
    #[test]
    fn moves_rows() {
        let o: Vec<String> = ["A", "B", "C"].iter().map(|s| s.to_string()).collect();
        assert_eq!(super::moved(&o, "B", -1), ["B", "A", "C"]);
        assert_eq!(super::moved(&o, "C", 1), ["A", "B", "C"]);
    }
}
