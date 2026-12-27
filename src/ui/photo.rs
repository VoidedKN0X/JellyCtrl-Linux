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

/// One photo that can zoom: a picture in a scrolled view, made bigger than the screen to zoom.
fn zoomable(url: &str, carousel: &adw::Carousel, chrome: Rc<dyn Fn()>) -> gtk::ScrolledWindow {
    let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).hexpand(true).vexpand(true).build();
    crate::ui::images::load(&pic, url);
    let sc = gtk::ScrolledWindow::builder().hexpand(true).vexpand(true).hscrollbar_policy(gtk::PolicyType::External).vscrollbar_policy(gtk::PolicyType::External).child(&pic).build();
    let scale = Rc::new(Cell::new(1.0f64));
    let apply: Rc<dyn Fn(f64)> = {
        let (pic, sc, scale, carousel) = (pic.clone(), sc.clone(), scale.clone(), carousel.clone());
        Rc::new(move |s: f64| {
            let s = s.clamp(1.0, 6.0);
            scale.set(s);
            let (w, h) = (sc.width().max(1), sc.height().max(1));
            if s <= 1.01 {
                pic.set_size_request(-1, -1);
            } else {
                pic.set_size_request((w as f64 * s) as i32, (h as f64 * s) as i32);
                // Keep the middle in view.
                let (sc2, s2) = (sc.clone(), s);
                gtk::glib::idle_add_local_once(move || {
                    let (ha, va) = (sc2.hadjustment(), sc2.vadjustment());
                    ha.set_value((ha.upper() - ha.page_size()) / 2.0);
                    va.set_value((va.upper() - va.page_size()) / 2.0);
                    let _ = s2;
                });
            }
            // Swiping to the next photo only when not zoomed in.
            carousel.set_interactive(s <= 1.01);
        })
    };
    let click = gtk::GestureClick::new();
    {
        let (apply, scale) = (apply.clone(), scale.clone());
        click.connect_released(move |g, n, _, _| {
            if n == 2 {
                apply(if scale.get() > 1.01 { 1.0 } else { 2.5 });
            } else if n == 1 {
                let c = chrome.clone();
                // Wait a moment: a second tap makes it a double-tap.
                let seq = g.current_sequence();
                let _ = seq;
                gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(260), move || c());
            }
        });
    }
    sc.add_controller(click);
    let zoom = gtk::GestureZoom::new();
    {
        let start = Rc::new(Cell::new(1.0));
        let (s1, sc1) = (start.clone(), scale.clone());
        zoom.connect_begin(move |_, _| s1.set(sc1.get()));
        let apply = apply.clone();
        zoom.connect_scale_changed(move |_, d| apply(start.get() * d));
    }
    sc.add_controller(zoom);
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
        for ph in &photos {
            let url = client.image_url(&ph.id, "Primary", ph.image_tags.get("Primary").map(|s| s.as_str()), Some(2400), None);
            carousel.append(&zoomable(&url, &carousel, chrome.clone()));
        }
        let n = photos.len();
        let label = {
            let photos = photos.clone();
            move |i: usize| format!("{} / {}  ·  {}", i + 1, n, photos.get(i).map(|p| p.name()).unwrap_or(""))
        };
        let start_i = photos.iter().position(|p| p.id == start).unwrap_or(0);
        cap.set_label(&label(start_i));
        {
            let cap = cap.clone();
            carousel.connect_page_changed(move |_, i| cap.set_label(&label(i as usize)));
        }
        st.add_named(&carousel, Some("photos"));
        st.set_visible_child_name("photos");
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
