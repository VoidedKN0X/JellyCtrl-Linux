// SPDX-License-Identifier: GPL-3.0-only
//! The Ctrl easter egg (EasterEgg.kt, WatchEgg.kt): confetti over the whole screen with a short line
//! of text, e.g. when you mark a film as watched for the 10th time.

use adw::prelude::*;
use gtk::glib;

use crate::ui::window::Window;

/// Plays confetti with `text` in a bubble at the top. It never changes anything.
pub fn fire(text: &str) {
    let Some(win) = Window::current() else { return };
    crate::haptic::haptic(crate::app_id(), crate::haptic::FIRM);
    let layer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layer.set_can_target(false);
    let confetti = gtk::Fixed::new();
    confetti.set_vexpand(true);
    let w = win.widget().width().max(360) as f64;
    let pieces = ["🎉", "✨", "🍿", "🎬", "🎊", "⭐"];
    let mut labels = vec![];
    for i in 0..28 {
        let l = gtk::Label::builder().label(pieces[i % pieces.len()]).css_classes(["confetti"]).build();
        let x = ((i * 97) % 100) as f64 / 100.0 * (w - 30.0);
        confetti.put(&l, x, -40.0 - (i as f64 * 23.0) % 200.0);
        labels.push((l, x, (i % 5) as f64 * 0.6 + 2.0));
    }
    let bubble = gtk::Label::builder().label(text).css_classes(["egg"]).halign(gtk::Align::Center).margin_top(60).build();
    let over = gtk::Overlay::new();
    over.set_child(Some(&confetti));
    over.add_overlay(&bubble);
    bubble.set_valign(gtk::Align::Start);
    layer.append(&over);
    win.overlay().add_overlay(&layer);
    let start = glib::monotonic_time();
    let h = win.widget().height().max(600) as f64;
    glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
        let s = (glib::monotonic_time() - start) as f64 / 1_000_000.0;
        for (i, (l, x, speed)) in labels.iter().enumerate() {
            let y = -40.0 - (i as f64 * 23.0) % 200.0 + s * s * 120.0 * speed;
            confetti.move_(l, x + (s * 3.0 + i as f64).sin() * 18.0, y.min(h));
        }
        layer.set_opacity(if s > 2.6 { (3.2 - s).max(0.0) / 0.6 } else { 1.0 });
        if s > 3.2 {
            if let Some(o) = layer.parent().and_downcast::<gtk::Overlay>() {
                o.remove_overlay(&layer);
            }
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}
