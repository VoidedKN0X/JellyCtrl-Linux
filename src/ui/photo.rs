// SPDX-License-Identifier: GPL-3.0-only
//! Photos, full screen on black (PhotoViewerScreen.kt): swipe between the photos of the folder,
//! tap to hide or show the controls, double-tap or pinch to zoom (then drag to look around).

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::library::{ItemQuery, strings};
use crate::api::models::Item;
use crate::data::accounts;
use crate::i18n::t;
use crate::rt;
use crate::ui::util::humanize;
use crate::ui::widgets;
use crate::ui::window::Window;

/// One photo: pinch or double-tap to zoom, a tap calls `chrome`. It loads while it is kept.
fn zoomable(url: &str, name: &str, carousel: &adw::Carousel, chrome: Rc<dyn Fn()>) -> gtk::ScrolledWindow {
    let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).hexpand(true).vexpand(true).alternative_text(name).build();
    let (w, url) = (pic.downgrade(), url.to_string());
    rt::spawn_local(async move {
        // (Taken out of the carousel: left behind.)
        let wanted = || w.upgrade().is_some_and(|p| p.root().is_some());
        let tex = crate::ui::images::photo(&url, wanted).await;
        if let Some(pic) = w.upgrade() {
            match tex {
                Some(t) => pic.set_paintable(Some(&t)),
                // (Not for one that was left behind.)
                None if pic.root().is_some() => {
                    if let Some(sc) = pic.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() {
                        sc.set_child(Some(&widgets::empty("dialog-warning-symbolic", t("Couldn't load this"), None)));
                    }
                }
                None => {}
            }
        }
    });
    let sc = gtk::ScrolledWindow::builder().hexpand(true).vexpand(true).hscrollbar_policy(gtk::PolicyType::External).vscrollbar_policy(gtk::PolicyType::External).child(&pic).build();
    // (It moves a zoomed photo; without zoom it would keep a finger from swiping to the next one.)
    sc.set_kinetic_scrolling(false);
    let zoom = Rc::new(Cell::new(1.0f64));
    // `at`: what comes to the middle, as a part of the width and of the height; else what is there now stays there.
    let to = {
        // (Weak: the scroller holds the gestures.)
        let (pic, sc, zoom, carousel) = (pic.downgrade(), sc.downgrade(), zoom.clone(), carousel.downgrade());
        move |z: f64, at: Option<(f64, f64)>| {
            let (Some(pic), Some(sc)) = (pic.upgrade(), sc.upgrade()) else { return };
            let z = if z <= 1.05 { 1.0 } else { z.min(6.0) };
            zoom.set(z);
            // Swiping to the next photo only when not zoomed in.
            if let Some(c) = carousel.upgrade() {
                c.set_interactive(z == 1.0);
            }
            sc.set_kinetic_scrolling(z != 1.0);
            // (Before the page is laid out again: a place that is set during or after that isn't shown.)
            for (adj, at) in [(sc.hadjustment(), at.map(|a| a.0)), (sc.vadjustment(), at.map(|a| a.1))] {
                let page = adj.page_size();
                let part = at.unwrap_or((adj.value() + page / 2.0) / adj.upper().max(1.0));
                adj.set_upper(page * z);
                adj.set_value(part * page * z - page / 2.0);
            }
            if z == 1.0 {
                pic.set_size_request(-1, -1);
            } else {
                pic.set_size_request((sc.width() as f64 * z) as i32, (sc.height() as f64 * z) as i32);
            }
        }
    };
    let click = gtk::GestureClick::new();
    let waiting: Rc<Cell<Option<gtk::glib::SourceId>>> = Rc::default();
    let down = Rc::new(Cell::new((0.0f64, 0.0f64)));
    {
        let (to, zoom, sc, waiting) = (to.clone(), zoom.clone(), sc.downgrade(), waiting.clone());
        let down = down.clone();
        click.connect_pressed(move |_, n, x, y| {
            down.set((x, y));
            if n != 2 {
                return;
            }
            // The first of the two taps doesn't count as one of its own.
            if let Some(id) = waiting.take() {
                id.remove();
            }
            if zoom.get() > 1.0 {
                to(1.0, None);
            } else if let Some(sc) = sc.upgrade() {
                to(2.5, Some((x / sc.width().max(1) as f64, y / sc.height().max(1) as f64)));
            }
        });
    }
    click.connect_released(move |_, n, x, y| {
        // (Not after a drag.)
        if n == 1 && (x - down.get().0).hypot(y - down.get().1) < 12.0 {
            let (chrome, waiting2) = (chrome.clone(), waiting.clone());
            let id = gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(260), move || {
                waiting2.take();
                chrome();
            });
            waiting.set(Some(id));
        }
    });
    sc.add_controller(click);
    let pinch = gtk::GestureZoom::new();
    let base = Rc::new(Cell::new(1.0));
    let b = base.clone();
    pinch.connect_begin(move |_, _| b.set(zoom.get()));
    pinch.connect_scale_changed(move |_, d| to(base.get() * d, None));
    sc.add_controller(pinch);
    sc
}

pub fn open(win: &Window, parent_id: &str, start_id: &str) {
    let overlay = gtk::Overlay::new();
    overlay.add_css_class("photo-viewer");
    let stack = gtk::Stack::new();
    stack.add_named(&widgets::loading(), Some("loading"));
    overlay.set_child(Some(&stack));
    let back = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text(t("Back")).css_classes(["osd", "circular"]).halign(gtk::Align::Start).valign(gtk::Align::Start).margin_start(8).margin_top(8).build();
    let w = win.clone();
    back.connect_clicked(move |_| w.pop());
    overlay.add_overlay(&back);
    let caption = gtk::Label::builder().css_classes(["photo-caption"]).halign(gtk::Align::Center).valign(gtk::Align::End).margin_bottom(24).ellipsize(gtk::pango::EllipsizeMode::Middle).build();
    overlay.add_overlay(&caption);
    let page = adw::NavigationPage::builder().title(t("Photos")).child(&overlay).build();
    let (parent, start) = (parent_id.to_string(), start_id.to_string());
    let (st, cap, back2, w) = (stack.clone(), caption.clone(), back.clone(), win.clone());
    rt::spawn_local(async move {
        let p2 = parent.clone();
        let r = rt::run(async move {
            let q = ItemQuery { parent_id: Some(p2), recursive: false, include_item_types: strings(&["Photo"]), sort_by: strings(&["SortName"]), ..Default::default() };
            accounts::require()?.items(&q, 0, 2000).await
        })
        .await;
        let photos: Vec<Item> = match r {
            Ok(r) => r.items,
            Err(e) => {
                st.add_named(&widgets::empty("dialog-warning-symbolic", t("Couldn't load this"), Some(&humanize(&e))), Some("error"));
                st.set_visible_child_name("error");
                return;
            }
        };
        let Some(client) = accounts::client() else { return };
        let carousel = adw::Carousel::builder().hexpand(true).vexpand(true).allow_scroll_wheel(true).build();
        let shown = Rc::new(Cell::new(true));
        let chrome: Rc<dyn Fn()> = {
            let (shown, cap, back) = (shown.clone(), cap.clone(), back2.clone());
            Rc::new(move || {
                let v = !shown.get();
                shown.set(v);
                cap.set_visible(v);
                back.set_visible(v);
            })
        };
        let n = photos.len();
        let pages: Vec<adw::Bin> = photos.iter().map(|_| adw::Bin::builder().hexpand(true).vexpand(true).build()).collect();
        for p in &pages {
            carousel.append(p);
        }
        // Only the photo you look at and the ones beside it are there: a folder can hold thousands.
        let look_at = {
            let (photos, carousel) = (photos.clone(), carousel.downgrade());
            move |i: usize| {
                let Some(carousel) = carousel.upgrade() else { return };
                // (A photo that left while zoomed in had stopped the swiping.)
                carousel.set_interactive(true);
                // (The one in view first.)
                for (k, page) in pages.iter().enumerate().filter(|(k, _)| *k == i).chain(pages.iter().enumerate().filter(|(k, _)| *k != i)) {
                    if k.abs_diff(i) > 1 {
                        page.set_child(gtk::Widget::NONE);
                    } else if page.child().is_none() {
                        let ph = &photos[k];
                        let url = client.image_url(&ph.id, "Primary", ph.image_tags.get("Primary").map(|s| s.as_str()), Some(2400), None);
                        page.set_child(Some(&zoomable(&url, ph.name(), &carousel, chrome.clone())));
                    }
                }
            }
        };
        let label = {
            let photos = photos.clone();
            move |i: usize| format!("{} / {}  ·  {}", i + 1, n, photos.get(i).map(|p| p.name()).unwrap_or(""))
        };
        let start_i = photos.iter().position(|p| p.id == start).unwrap_or(0);
        cap.set_label(&label(start_i));
        st.add_named(&carousel, Some("photos"));
        st.set_visible_child_name("photos");
        look_at(start_i);
        {
            let cap = cap.clone();
            carousel.connect_page_changed(move |_, i| {
                cap.set_label(&label(i as usize));
                look_at(i as usize);
            });
        }
        if start_i > 0 {
            let c2 = carousel.clone();
            // Once the carousel has its size: before that it can stay on the first.
            carousel.add_tick_callback(move |_, _| {
                if c2.width() == 0 {
                    return gtk::glib::ControlFlow::Continue;
                }
                c2.scroll_to(&c2.nth_page(start_i as u32), false);
                gtk::glib::ControlFlow::Break
            });
        }
        let _ = w;
    });
    win.push(&page);
}
