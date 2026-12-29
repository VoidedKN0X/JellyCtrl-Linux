// SPDX-License-Identifier: GPL-3.0-only
//! Moving a song in "Up next" by finger. GTK's DragSource hears only the mouse there: on a touch screen the list's
//! scrolling, or the sheet, takes the finger first. (So this one is for touch only, and the DragSource stays.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib, graphene};

struct Held {
    hint: Cell<bool>,
    at: Cell<Option<f64>>, // where the finger is, in the part of the list that shows; None: nothing held
    over: RefCell<Option<gtk::ListBoxRow>>,
}

/// `w` (in `row`, or `row` itself) moves `row` to the place where the finger lets go: at once, or with `hold` after holding.
pub fn moves(w: &impl IsA<gtk::Widget>, row: &gtk::ListBoxRow, sc: &gtk::ScrolledWindow, hold: bool, go: impl Fn(usize, usize) + 'static) {
    let held = Rc::new(Held { hint: Cell::new(false), at: Cell::new(None), over: RefCell::new(None) });
    let drag = gtk::GestureDrag::builder().touch_only(true).propagation_phase(gtk::PropagationPhase::Capture).build();
    let (row, sc) = (row.downgrade(), sc.downgrade());
    let start = {
        let (held, row, sc) = (held.clone(), row.clone(), sc.clone());
        move |g: &gtk::Gesture, x: f64, y: f64| {
            let (Some(w), Some(r), Some(s)) = (g.widget(), row.upgrade(), sc.upgrade()) else { return };
            g.set_state(gtk::EventSequenceState::Claimed);
            crate::haptic::haptic(crate::app_id(), crate::haptic::FIRM);
            r.add_css_class("queue-held");
            // (Or the words of the handle's hint cover the rows while it's held.)
            held.hint.set(w.has_tooltip());
            w.set_has_tooltip(false);
            held.at.set(place(&w, &s, x, y));
            let (held, row, sc) = (held.clone(), row.clone(), sc.clone());
            glib::timeout_add_local(Duration::from_millis(30), move || {
                let (Some(at), Some(r), Some(s)) = (held.at.get(), row.upgrade(), sc.upgrade()) else { return glib::ControlFlow::Break };
                follow(&held, &r, &s, at)
            });
        }
    };
    if hold {
        let lp = gtk::GestureLongPress::builder().touch_only(true).propagation_phase(gtk::PropagationPhase::Capture).build();
        lp.connect_pressed(move |g, x, y| start(g.upcast_ref(), x, y));
        w.add_controller(lp.clone());
        w.add_controller(drag.clone());
        drag.group_with(&lp);
    } else {
        drag.connect_drag_begin(move |g, x, y| start(g.upcast_ref(), x, y));
        w.add_controller(drag.clone());
    }
    {
        let (held, sc) = (held.clone(), sc.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            let (Some(w), Some(s), Some((x, y))) = (g.widget(), sc.upgrade(), g.start_point()) else { return };
            if held.at.get().is_some() {
                held.at.set(place(&w, &s, x + dx, y + dy));
            }
        });
    }
    // Taken away from the finger (another gesture, the lock, the sheet closing): nothing moves. (GTK then calls "end" too.)
    let drop = |held: &Held| {
        if let Some(o) = held.over.take() {
            o.remove_css_class("queue-over");
        }
    };
    {
        let held = held.clone();
        drag.connect_cancel(move |_, _| {
            held.at.set(None);
            #[cfg(feature = "testhooks")]
            eprintln!("TEST drag cancel");
            drop(&held);
        });
    }
    let go = Rc::new(go);
    drag.connect_drag_end(move |g, _, _| {
        held.at.set(None);
        // (A second finger on the same place ends it as well: only letting go counts.)
        if g.current_event().is_none_or(|e| e.event_type() != gdk::EventType::TouchEnd) {
            drop(&held);
        }
        #[cfg(feature = "testhooks")]
        eprintln!("TEST drag end: {:?}, over {}", g.current_event().map(|e| e.event_type()), held.over.borrow().is_some());
        if let Some(w) = g.widget().filter(|_| held.hint.take()) {
            w.set_has_tooltip(true);
        }
        let over = held.over.take();
        if let Some(o) = &over {
            o.remove_css_class("queue-over");
        }
        let Some(r) = row.upgrade() else { return };
        r.remove_css_class("queue-held");
        // (The queue may have been filled again under the finger: then the rows are gone and nothing moves.)
        let (from, to) = (r.index(), over.map_or(-1, |o| o.index()));
        if from >= 0 && to >= 0 && from != to {
            let go = go.clone();
            glib::idle_add_local_once(move || go(from as usize, to as usize));
        }
    });
}

/// Whether what `g` calls released was a tap: GTK also calls it at the end of a swipe that began there.
pub fn taps(g: &gtk::GestureClick) -> impl Fn(f64, f64) -> bool + 'static {
    let at = Rc::new(Cell::new((0.0, 0.0)));
    let a = at.clone();
    g.connect_pressed(move |_, _, x, y| a.set((x, y)));
    move |x, y| (x - at.get().0).abs() < 24.0 && (y - at.get().1).abs() < 24.0
}

fn place(w: &gtk::Widget, sc: &gtk::ScrolledWindow, x: f64, y: f64) -> Option<f64> {
    w.compute_point(sc, &graphene::Point::new(x as f32, y as f32)).map(|p| p.y() as f64)
}

/// Marks the row under the finger, and scrolls near the upper and the lower edge.
fn follow(held: &Held, r: &gtk::ListBoxRow, sc: &gtk::ScrolledWindow, at: f64) -> glib::ControlFlow {
    let Some(list) = r.parent().and_downcast::<gtk::ListBox>() else { return glib::ControlFlow::Break };
    let (h, adj) = (sc.height() as f64, sc.vadjustment());
    if at < 40.0 {
        adj.set_value(adj.value() - 8.0);
    } else if at > h - 40.0 {
        adj.set_value(adj.value() + 8.0);
    }
    let y = sc.compute_point(&list, &graphene::Point::new(0.0, at.clamp(0.0, h) as f32)).map_or(0.0, |p| p.y());
    let now = list.row_at_y(y as i32);
    if now != *held.over.borrow() {
        if let Some(n) = &now {
            n.add_css_class("queue-over");
        }
        if let Some(o) = held.over.replace(now) {
            o.remove_css_class("queue-over");
        }
    }
    glib::ControlFlow::Continue
}
