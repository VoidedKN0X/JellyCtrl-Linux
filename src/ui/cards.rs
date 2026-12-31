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
pub const GUTTER: i32 = 20;

/// Makes `w` call `on_long` on a long press or right click (the item menu).
pub fn on_long_press(w: &impl IsA<gtk::Widget>, on_long: Rc<dyn Fn()>) {
    // (A press that takes the focus brings what is half in sight wholly into it, and that move ends the long press. The
    // focus comes with the menu, or with the tap: on_tap.)
    w.set_focus_on_click(false);
    let lp = gtk::GestureLongPress::new();
    lp.set_propagation_phase(gtk::PropagationPhase::Capture);
    let f = on_long.clone();
    lp.connect_pressed(move |g, _, _| {
        crate::haptic::haptic(crate::app_id(), crate::haptic::FIRM);
        g.set_state(gtk::EventSequenceState::Claimed);
        if let Some(w) = g.widget() {
            w.grab_focus();
        }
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

/// What a tap on a button with an item menu does; the button has the focus from then on.
pub fn on_tap(b: &gtk::Button, f: impl Fn() + 'static) {
    b.connect_clicked(move |b| {
        b.grab_focus();
        f();
    });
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
    // Not expanding: the artwork's picture expands inside its frame, which mustn't stretch a lone card.
    let b = gtk::Button::builder().css_classes(["card-button", "flat"]).hexpand(false).vexpand(false).build();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_size_request(width, -1);
    col.append(&artwork(client, item, width, landscape));
    let title = if landscape && item.kind() == "Episode" { item.series_name.clone().unwrap_or_else(|| item.name().into()) } else { fmt::card_title(item) };
    col.append(&gtk::Label::builder().label(&title).xalign(0.0).wrap(crate::ui::widgets::large_text()).wrap_mode(gtk::pango::WrapMode::WordChar).lines(if crate::ui::widgets::large_text() { 2 } else { 1 }).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(1).css_classes(["card-title"]).build());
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
    on_tap(&b, move || crate::ui::nav::open_item(&w, &it));
    if let Some(f) = on_long {
        on_long_press(&b, f);
    }
    b
}

/// A row heading; with `on_more` the whole heading opens the full list ("SEE ALL").
pub fn section_header(title: &str, on_more: Option<Rc<dyn Fn()>>) -> gtk::Widget {
    let large = crate::ui::widgets::large_text();
    let row = gtk::Box::builder().orientation(if large { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }).spacing(if large { 2 } else { 12 }).margin_start(GUTTER).margin_end(GUTTER).margin_top(22).margin_bottom(10).build();
    row.append(&gtk::Label::builder().label(title).xalign(0.0).hexpand(true).wrap(large).wrap_mode(gtk::pango::WrapMode::WordChar).lines(if large { 3 } else { 1 }).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["section-title"]).build());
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
    for (n, it) in items.iter().enumerate() {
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
        // The first few load now; the rest once the row is scrolled near them (as Android's LazyRow).
        let card = if n < 6 { poster_card(win, client, it, width, landscape, sub, long) } else { images::deferring(|| poster_card(win, client, it, width, landscape, sub, long)) };
        // (Never wider than its picture is meant to be: in large text a long title widened the card, and the row then came out too low for the title.)
        strip.append(&adw::Clamp::builder().maximum_size(width).tightening_threshold(width).unit(adw::LengthUnit::Px).child(&card).build());
    }
    // (A title of two lines in large text was cut a little at the bottom.)
    strip.set_margin_bottom(if crate::ui::widgets::large_text() { 8 } else { 0 });
    let sc = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&strip).build();
    {
        let strip = strip.downgrade();
        sc.hadjustment().connect_value_changed(move |a| {
            let Some(strip) = strip.upgrade() else { return };
            // Cards up to a screen beyond what shows.
            let until = a.value() + a.page_size() * 2.0;
            let mut c = strip.first_child();
            while let Some(card) = c {
                c = card.next_sibling();
                let x = card.compute_point(&strip, &gtk::graphene::Point::new(0.0, 0.0)).map(|p| p.x() as f64).unwrap_or(0.0);
                if x > until {
                    break;
                }
                images::load_pending(&card);
            }
        });
    }
    col.append(&sc);
    Some(col.upcast())
}

// ---------------------------------------------------------------- the paged poster grid (ItemGrid.kt)

/// Fetches one page: (items, total count) from `start`, at most `limit`.
pub type PageFetch = Rc<dyn Fn(i32, i32) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<(Vec<Item>, i32)>> + Send>>>;

/// A poster grid that pages in more items as you scroll (PagedItemGrid). Only the cards on screen
/// exist (gtk::GridView recycles them), so libraries of thousands of titles stay smooth.
pub struct PagedGrid {
    pub root: gtk::Stack,
    store: gtk::gio::ListStore,
    fetch: PageFetch,
    total: std::cell::Cell<i32>,
    loading: std::cell::Cell<bool>,
    generation: std::cell::Cell<u32>,
    count: gtk::Label,
    footer: gtk::Label,
    empty_text: String,
}

const PAGE: i32 = 100;

fn item_of(o: &gtk::glib::Object) -> Option<Item> {
    o.downcast_ref::<gtk::glib::BoxedAnyObject>().map(|b| b.borrow::<Item>().clone())
}

impl PagedGrid {
    /// `long_press`: the item menu on a long press.
    pub fn new(win: &Window, fetch: PageFetch, empty_text: &str, long_press: bool) -> Rc<Self> {
        let store = gtk::gio::ListStore::new::<gtk::glib::BoxedAnyObject>();
        let card_width = Rc::new(std::cell::Cell::new(112));
        let factory = gtk::SignalListItemFactory::new();
        // GTK builds some 200 cards ahead: only those within a screen of the visible part load their poster.
        let grid_ref: Rc<std::cell::RefCell<gtk::glib::WeakRef<gtk::GridView>>> = Rc::default();
        let near: Rc<dyn Fn()> = {
            let (g, waiting) = (grid_ref.clone(), Rc::new(std::cell::Cell::new(false)));
            Rc::new(move || {
                if waiting.replace(true) {
                    return;
                }
                let (g, waiting) = (g.clone(), waiting.clone());
                gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(40), move || {
                    waiting.set(false);
                    let Some(grid) = g.borrow().upgrade() else { return };
                    let h = grid.height() as f32;
                    let mut c = grid.first_child();
                    while let Some(cell) = c {
                        c = cell.next_sibling();
                        let Some(b) = cell.compute_bounds(&grid) else { continue };
                        if b.height() > 0.0 && b.y() + b.height() > -h && b.y() < 2.0 * h {
                            images::load_pending(&cell);
                        }
                    }
                });
            })
        };
        {
            let (win, cw, near) = (win.clone(), card_width.clone(), near.clone());
            // (The press is the card's, on_long_press: the grid's own cell would take the focus with it, and move.)
            factory.connect_setup(|_, li| {
                if let Some(li) = li.downcast_ref::<gtk::ListItem>() {
                    li.set_activatable(false);
                    li.set_selectable(false);
                }
            });
            factory.connect_bind(move |_, li| {
                let li = li.downcast_ref::<gtk::ListItem>().expect("list item");
                let Some(item) = li.item().and_then(|o| item_of(&o)) else { return };
                let Some(client) = crate::data::accounts::client() else { return };
                let long: Option<Rc<dyn Fn()>> = if long_press {
                    let (w, i) = (win.clone(), item.clone());
                    Some(Rc::new(move || crate::ui::actions::sheet(&w, &i)))
                } else {
                    None
                };
                let card = images::deferring(|| poster_card(&win, &client, &item, cw.get(), false, None, long));
                near();
                card.set_halign(gtk::Align::Center);
                card.set_valign(gtk::Align::Start);
                li.set_child(Some(&card));
            });
            factory.connect_unbind(|_, li| {
                if let Some(li) = li.downcast_ref::<gtk::ListItem>() {
                    li.set_child(gtk::Widget::NONE);
                }
            });
        }
        let model = gtk::NoSelection::new(Some(store.clone()));
        let grid = gtk::GridView::builder().model(&model).factory(&factory).min_columns(2).max_columns(3).css_classes(["poster-grid"]).build();
        grid_ref.borrow().set(Some(&grid));
        let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&grid).build();
        {
            let (a, b) = (near.clone(), near);
            sc.vadjustment().connect_value_changed(move |_| a());
            sc.vadjustment().connect_changed(move |_| b());
        }
        let count = gtk::Label::builder().xalign(0.0).css_classes(["card-subtitle", "grid-count"]).visible(false).build();
        let footer = gtk::Label::builder().css_classes(["dim-label"]).visible(false).margin_top(8).margin_bottom(8).build();
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.append(&sc);
        col.append(&footer);
        col.append(&count);
        let root = gtk::Stack::builder().vhomogeneous(false).vexpand(true).transition_type(gtk::StackTransitionType::Crossfade).build();
        root.add_named(&crate::ui::widgets::loading(), Some("loading"));
        root.add_named(&col, Some("grid"));
        let me = Rc::new(Self { root, store: store.clone(), fetch, total: std::cell::Cell::new(-1), loading: std::cell::Cell::new(false), generation: std::cell::Cell::new(0), count, footer, empty_text: empty_text.to_string() });
        // Columns and card size follow the width: as many as fit at the poster's minimum size.
        {
            let (cw, store) = (card_width.clone(), store.clone());
            let last = std::cell::Cell::new(0);
            // On every width change (the scroller's horizontal adjustment is set up with the grid's
            // width), not a tick callback: that kept the frame clock running (60 wake-ups a second)
            // for as long as a grid was on screen.
            let g = grid.downgrade();
            let fit = move || {
                let Some(g) = g.upgrade() else { return };
                // (No wider than the window: cards that need more room than there is made the grid wider, a wider grid got more
                // columns, and so on without end.)
                let w = g.width().min(g.root().map_or(i32::MAX, |r| r.width()));
                if w > 0 && w != last.get() {
                    last.set(w);
                    let min_cell = match store.item(0).and_then(|o| item_of(&o)).map(|i| fmt::poster_aspect(&i)) {
                        Some(a) if (a - 1.0).abs() < 0.01 => 140,
                        Some(a) if (a - 16.0 / 9.0).abs() < 0.01 => 220,
                        _ => 112,
                    };
                    let avail = w - 2 * GUTTER;
                    let cols = ((avail + 14) / (min_cell + 14)).max(1) as u32;
                    let card = (avail - 14 * (cols as i32 - 1)) / cols as i32;
                    g.set_min_columns(cols);
                    g.set_max_columns(cols);
                    if card != cw.get() {
                        cw.set(card);
                        // Taken away and set again: a list keeps the row of an item it already shows, without filling it again.
                        let f = g.factory();
                        g.set_factory(gtk::ListItemFactory::NONE);
                        g.set_factory(f.as_ref());
                    }
                }
            };
            let fit = Rc::new(fit);
            let f = fit.clone();
            // After the allocation that changed it (no resizing from inside one).
            sc.hadjustment().connect_changed(move |_| {
                let f = f.clone();
                gtk::glib::idle_add_local_once(move || f());
            });
            grid.connect_map(move |_| fit());
        }
        {
            // Holds the grid's state for as long as its widgets live (handlers go when they're disposed).
            let me2 = me.clone();
            sc.vadjustment().connect_value_changed(move |a| {
                if a.value() + a.page_size() > a.upper() - 1500.0 {
                    me2.load_more();
                }
            });
        }
        // Watched and favourite changes, edited details and deleted items show on the cards at once.
        {
            let (store, me2) = (store.clone(), Rc::downgrade(&me));
            crate::ui::events::watch(&me.root, move |ch| {
                for i in 0..store.n_items() {
                    let Some(o) = store.item(i) else { continue };
                    let Some(b) = o.downcast_ref::<gtk::glib::BoxedAnyObject>() else { continue };
                    let hit = Item::same_id(&b.borrow::<Item>().id, &ch.item_id);
                    if hit && ch.gone {
                        store.remove(i);
                        if let Some(me) = me2.upgrade() {
                            let t = (me.total.get() - 1).max(0);
                            me.total.set(t);
                            me.count.set_label(&crate::i18n::p("{n} item", "{n} items", t as i64, &[]));
                            me.count.set_visible(t > 0);
                        }
                        return;
                    }
                    if hit {
                        // (A new object: the grid keeps the card of one it already shows.)
                        let mut item = b.borrow::<Item>().clone();
                        ch.apply(&mut item);
                        store.splice(i, 1, &[gtk::glib::BoxedAnyObject::new(item)]);
                    }
                }
            });
        }
        me.reload();
        me
    }

    /// Starts again from the first page (sort or filters changed).
    pub fn reload(self: &Rc<Self>) {
        self.generation.set(self.generation.get() + 1);
        self.store.remove_all();
        self.total.set(-1);
        self.loading.set(false);
        self.root.set_visible_child_name("loading");
        self.load_more();
    }

    fn load_more(self: &Rc<Self>) {
        let have = self.store.n_items() as i32;
        if self.loading.get() || (self.total.get() >= 0 && have >= self.total.get()) {
            return;
        }
        self.loading.set(true);
        let fut = (self.fetch)(have, PAGE);
        let me = self.clone();
        let generation = self.generation.get();
        crate::rt::spawn_local(async move {
            let r = crate::rt::run(fut).await;
            if me.generation.get() != generation {
                return;
            }
            me.loading.set(false);
            match r {
                Ok((items, total)) => {
                    // Pages can overlap (random order, items added while scrolling): no card twice.
                    let mut seen: std::collections::HashSet<String> = (0..me.store.n_items()).filter_map(|i| me.store.item(i).and_then(|o| item_of(&o))).map(|i| i.id + i.playlist_item_id.as_deref().unwrap_or("")).collect();
                    let new: Vec<gtk::glib::BoxedAnyObject> = items.into_iter().filter(|i| seen.insert(i.id.clone() + i.playlist_item_id.as_deref().unwrap_or(""))).map(gtk::glib::BoxedAnyObject::new).collect();
                    let got = new.len() as i32;
                    me.store.extend_from_slice(&new);
                    let n = me.store.n_items() as i32;
                    me.total.set(if got == 0 { n } else { total.max(n) });
                    me.footer.set_visible(false);
                    if n == 0 {
                        let e = crate::ui::widgets::empty("folder-symbolic", &me.empty_text, None);
                        if let Some(old) = me.root.child_by_name("empty") {
                            me.root.remove(&old);
                        }
                        me.root.add_named(&e, Some("empty"));
                        me.root.set_visible_child_name("empty");
                    } else {
                        me.root.set_visible_child_name("grid");
                        let t = me.total.get();
                        me.count.set_label(&crate::i18n::p("{n} item", "{n} items", t as i64, &[]));
                        me.count.set_visible(t > 0);
                    }
                }
                Err(e) => {
                    if me.store.n_items() == 0 {
                        let m2 = me.clone();
                        let v = crate::ui::widgets::error_view(&e, move || m2.reload());
                        if let Some(old) = me.root.child_by_name("error") {
                            me.root.remove(&old);
                        }
                        me.root.add_named(&v, Some("error"));
                        me.root.set_visible_child_name("error");
                    } else {
                        me.footer.set_label(&crate::i18n::f("Retry  ·  {a0}", &[("a0", &crate::ui::util::humanize(&e))]));
                        me.footer.set_visible(true);
                    }
                }
            }
        });
    }
}
