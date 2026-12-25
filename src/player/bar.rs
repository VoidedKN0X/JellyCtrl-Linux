// SPDX-License-Identifier: GPL-3.0-only
//! When a seek bar is let go. GTK's bar takes the touch for itself as soon as the finger moves: another gesture on it
//! hears "stopped" in the middle of the drag and nothing after that. The bar's own drag gesture hears the end.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

/// Calls `go` when the finger lets go of `scale`, or when it rests after a key or the wheel moved it.
pub fn when_let_go(scale: &gtk::Scale, go: impl Fn() + 'static) {
    let go = Rc::new(go);
    let own = scale.observe_controllers().iter::<glib::Object>().flatten().find_map(|c| c.downcast::<gtk::GestureDrag>().ok());
    if let Some(d) = &own {
        let go = go.clone();
        d.connect_drag_end(move |_, _, _| go());
    }
    let held = own.map(|d| d.downgrade());
    let newest = Rc::new(Cell::new(0u32));
    scale.connect_change_value(move |_, _, _| {
        let n = newest.get().wrapping_add(1);
        newest.set(n);
        let (go, newest, held) = (go.clone(), newest.clone(), held.clone());
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            let finger = held.and_then(|d| d.upgrade()).is_some_and(|d| d.is_active());
            if newest.get() == n && !finger {
                go();
            }
        });
        glib::Propagation::Proceed
    });
}
