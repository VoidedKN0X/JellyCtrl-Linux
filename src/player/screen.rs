// SPDX-License-Identifier: GPL-3.0-only
//! The player screen (PlayerScreen.kt): full screen, always dark. Tap for the controls (back,
//! title, audio and subtitles, playback options; rewind, play/pause, forward; time, chapter, seek
//! bar with trickplay previews, Next), double-tap a side to skip, drag up and down for volume and
//! sideways to seek. Skip intro/credits and the up-next card sit above the seek bar.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use super::{Player, ResizeMode, SLEEP_AT_END};
use crate::api::models::ticks_to_ms;
use crate::data::{accounts, prefs};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::fmt;
use crate::ui::widgets;

thread_local! {
    static PAGE: RefCell<Option<adw::NavigationPage>> = const { RefCell::new(None) };
    static SHEETS: RefCell<HashMap<String, gtk::gdk_pixbuf::Pixbuf>> = RefCell::new(HashMap::new());
}

fn square(icon: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["player-square"]).valign(gtk::Align::Center).build()
}

struct Ui {
    root: gtk::Overlay,
    picture: gtk::Picture,
    controls: gtk::Box,
    title: gtk::Label,
    subtitle: gtk::Label,
    tracks: gtk::Button,
    play: gtk::Button,
    position: gtk::Label,
    remaining: gtk::Label,
    chapter_box: gtk::Box,
    chapter: gtk::Button,
    next_chapter: gtk::Button,
    next: gtk::Button,
    seek: gtk::Scale,
    seek_row: gtk::Box,
    live: gtk::Box,
    preview: gtk::Box,
    preview_pic: gtk::Picture,
    preview_time: gtk::Label,
    spinner: adw::Spinner,
    hint: gtk::Label,
    dim: gtk::Box,
    notice: gtk::Label,
    skip: gtk::Button,
    up_next: gtk::Box,
    up_next_label: gtk::Label,
    up_next_title: gtk::Label,
    up_next_sub: gtk::Label,
    up_next_art: gtk::Box,
    error: gtk::Box,
    error_text: gtk::Label,
    shown: Cell<bool>,
    last_poke: Cell<i64>,
    scrub: Rc<Cell<Option<i64>>>,
    updating_seek: Rc<Cell<bool>>,
    sheet_open: Cell<bool>,
    notice_seen: RefCell<Option<String>>,
    up_next_for: RefCell<Option<String>>,
}

fn now_ms() -> i64 {
    glib::monotonic_time() / 1000
}

/// Shows the player full screen.
pub fn show(p: &Rc<Player>) {
    let ui = Rc::new(build(p));
    register(&ui);
    // A tag of its own: the page of a player that was just closed is still in the view while it
    // slides out, and a second page with the same tag isn't pushed (another video started then).
    static SERIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let tag = format!("player-{}", SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let page = adw::NavigationPage::builder().title(t("Play")).tag(tag.as_str()).child(&ui.root).build();
    page.add_css_class("player-page");
    // Leaving by Back (or a swipe): the player closes. Covered by the lock screen: it waits, paused.
    {
        let (pw, pg) = (Rc::downgrade(p), page.clone());
        p.win.nav().connect_popped(move |_, popped| {
            if popped == &pg {
                if let Some(p) = pw.upgrade() {
                    p.close();
                }
            }
        });
    }
    {
        let pw = Rc::downgrade(p);
        page.connect_hidden(move |pg| {
            if let Some(p) = pw.upgrade() {
                let top = p.win.nav().visible_page();
                if top.as_ref() != Some(pg) && p.win.nav().navigation_stack().iter::<adw::NavigationPage>().flatten().any(|x| &x == pg) {
                    p.engine().pause();
                    p.left_screen();
                    super::brightness::in_front(false);
                    p.win.widget().unfullscreen();
                }
            }
        });
        let pw = Rc::downgrade(p);
        page.connect_shown(move |_| {
            if let Some(p) = pw.upgrade() {
                p.win.widget().fullscreen();
                super::brightness::in_front(true);
            }
        });
        // The lock is no page: the same when it comes and goes.
        let (pw, pw2) = (Rc::downgrade(p), Rc::downgrade(p));
        crate::ui::covered::watch(
            &page,
            move || {
                if let Some(p) = pw.upgrade() {
                    p.engine().pause();
                    p.left_screen();
                    super::brightness::in_front(false);
                    p.win.widget().unfullscreen();
                }
            },
            move || {
                if let Some(p) = pw2.upgrade() {
                    p.win.widget().fullscreen();
                    super::brightness::in_front(true);
                }
            },
        );
    }
    PAGE.with(|x| x.replace(Some(page.clone())));
    p.win.push(&page);
    p.win.widget().fullscreen();
    {
        let (ui2, pw) = (ui.clone(), Rc::downgrade(p));
        p.listen(move || {
            if let Some(p) = pw.upgrade() {
                refresh(&ui2, &p);
            }
        });
    }
    // The position, four times a second while the screen shows; the controls hide after 3.5 s.
    {
        let (ui2, pw) = (ui.clone(), Rc::downgrade(p));
        glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
            let Some(p) = pw.upgrade() else { return glib::ControlFlow::Break };
            if p.finished.get() {
                return glib::ControlFlow::Break;
            }
            let st = p.state();
            if ui2.shown.get() && st.play_when_ready && !ui2.sheet_open.get() && ui2.scrub.get().is_none() && now_ms() - ui2.last_poke.get() > 3500 {
                set_controls(&ui2, false);
            }
            refresh_position(&ui2, &p);
            glib::ControlFlow::Continue
        });
    }
    // For checking on a device: JELLYCTRL_PLAYER_SHEET=tracks|options opens that sheet after a moment.
    if let Ok(which) = crate::hook!("JELLYCTRL_PLAYER_SHEET") {
        let pw = Rc::downgrade(p);
        glib::timeout_add_local_once(std::time::Duration::from_secs(6), move || {
            if let Some(p) = pw.upgrade() {
                match which.as_str() {
                    "tracks" => tracks_sheet(&p),
                    "options" => settings_sheet(&p),
                    "scrub" => {
                        if let Some(ui) = ui_of_player(&p) {
                            poke(&ui);
                            ui.sheet_open.set(true);
                            ui.seek.set_value(30_000.0);
                        }
                    }
                    _ => chapters_sheet(&p),
                }
            }
        });
    }
    ui.last_poke.set(now_ms());
    refresh(&ui, p);
    ui.root.grab_focus();
}

/// The player's page is the one on screen.
pub fn on_screen() -> bool {
    PAGE.with(|x| x.borrow().as_ref().is_some_and(|p| p.is_mapped()))
}

/// Takes the player screen away (it was closed).
pub fn hide(p: &Player) {
    p.win.widget().unfullscreen();
    super::brightness::restore();
    if let Some(page) = PAGE.with(|x| x.borrow_mut().take()) {
        let nav = p.win.nav();
        if nav.navigation_stack().iter::<adw::NavigationPage>().flatten().any(|x| x == page) {
            if nav.visible_page().as_ref() == Some(&page) {
                nav.pop();
            } else {
                nav.remove(&page);
            }
        }
    }
}

fn poke(ui: &Ui) {
    ui.last_poke.set(now_ms());
    set_controls(ui, true);
}

fn set_controls(ui: &Ui, on: bool) {
    ui.shown.set(on);
    ui.controls.set_visible(on);
    ui.root.set_cursor_from_name(if on { None } else { Some("none") });
}

fn build(p: &Rc<Player>) -> Ui {
    let root = gtk::Overlay::builder().css_classes(["player-root"]).focusable(true).hexpand(true).vexpand(true).build();
    let picture = gtk::Picture::builder().paintable(&p.engine().paintable()).content_fit(gtk::ContentFit::Contain).hexpand(true).vexpand(true).build();
    root.set_child(Some(&picture));

    // Controls: a dimmed layer with the top bar, centre buttons and the seek area.
    let controls = gtk::Box::new(gtk::Orientation::Vertical, 0);
    controls.add_css_class("player-controls");
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    top.set_margin_start(16);
    top.set_margin_end(16);
    top.set_margin_top(10);
    let back = square("go-previous-symbolic", t("Back"));
    top.append(&back);
    let titles = gtk::Box::new(gtk::Orientation::Vertical, 0);
    titles.set_hexpand(true);
    titles.set_valign(gtk::Align::Center);
    let title = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["player-title"]).build();
    let subtitle = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["player-sub"]).visible(false).build();
    titles.append(&title);
    titles.append(&subtitle);
    top.append(&titles);
    let tracks = square("media-view-subtitles-symbolic", t("Audio and subtitles"));
    let options = square("emblem-system-symbolic", t("Playback options"));
    top.append(&tracks);
    top.append(&options);
    controls.append(&top);

    let seek_step = prefs::load().seek_step_seconds.max(1) as i64;
    let center = gtk::Box::builder().spacing(28).halign(gtk::Align::Center).valign(gtk::Align::Center).vexpand(true).build();
    let rew = square("media-seek-backward-symbolic", &f("Back {a0} seconds", &[("a0", &seek_step)]));
    rew.add_css_class("player-big");
    let play = gtk::Button::builder().icon_name("media-playback-pause-symbolic").tooltip_text(crate::i18n::t("Play or pause")).css_classes(["player-play"]).valign(gtk::Align::Center).build();
    let fwd = square("media-seek-forward-symbolic", &f("Forward {a0} seconds", &[("a0", &seek_step)]));
    fwd.add_css_class("player-big");
    center.append(&rew);
    center.append(&play);
    center.append(&fwd);
    controls.append(&center);

    let bottom = gtk::Box::new(gtk::Orientation::Vertical, 4);
    bottom.set_margin_start(20);
    bottom.set_margin_end(20);
    bottom.set_margin_bottom(10);
    let preview = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).halign(gtk::Align::Start).visible(false).build();
    let preview_pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Fill).css_classes(["player-preview"]).build();
    preview_pic.set_size_request(184, 104);
    let preview_time = gtk::Label::builder().css_classes(["player-mono"]).build();
    preview.append(&preview_pic);
    preview.append(&preview_time);
    bottom.append(&preview);
    let live = gtk::Box::builder().spacing(8).visible(false).build();
    live.append(&widgets::dot("on"));
    live.append(&gtk::Label::builder().label(t("Live").to_uppercase()).css_classes(["ctrl-label", "accent-text"]).build());
    bottom.append(&live);
    let seek_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let position = gtk::Label::builder().label("0:00").css_classes(["player-mono"]).build();
    seek_row.append(&position);
    let chapter_box = gtk::Box::builder().hexpand(true).halign(gtk::Align::Center).spacing(2).build();
    let prev_chapter = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text(t("Previous chapter")).css_classes(["flat", "player-flat"]).build();
    let chapter = gtk::Button::builder().css_classes(["flat", "player-flat", "player-chapter"]).tooltip_text(t("Chapters")).build();
    let next_chapter = gtk::Button::builder().icon_name("go-next-symbolic").tooltip_text(t("Next chapter")).css_classes(["flat", "player-flat"]).build();
    chapter_box.append(&prev_chapter);
    chapter_box.append(&chapter);
    chapter_box.append(&next_chapter);
    seek_row.append(&chapter_box);
    let spacer = gtk::Box::builder().hexpand(true).build();
    seek_row.append(&spacer);
    let remaining = gtk::Label::builder().css_classes(["player-mono", "player-muted"]).build();
    seek_row.append(&remaining);
    let next = gtk::Button::builder().css_classes(["flat", "player-flat"]).visible(false).build();
    next.set_child(Some(&adw::ButtonContent::builder().icon_name("media-skip-forward-symbolic").label(t("Next")).build()));
    seek_row.append(&next);
    bottom.append(&seek_row);
    let seek = gtk::Scale::builder().orientation(gtk::Orientation::Horizontal).draw_value(false).css_classes(["player-seek"]).build();
    seek.set_range(0.0, 1.0);
    bottom.append(&seek);
    controls.append(&bottom);
    root.add_overlay(&controls);
    {
        let sp = spacer.clone();
        chapter_box.connect_visible_notify(move |c| sp.set_visible(!c.is_visible()));
    }

    let spinner = adw::Spinner::builder().halign(gtk::Align::Center).valign(gtk::Align::Center).can_target(false).build();
    spinner.set_size_request(48, 48);
    root.add_overlay(&spinner);
    // Brightness without a backlight to set: the picture is dimmed instead.
    let dim = gtk::Box::builder().css_classes(["player-dim"]).hexpand(true).vexpand(true).can_target(false).opacity(0.0).build();
    root.add_overlay(&dim);
    let hint = gtk::Label::builder().css_classes(["player-hint"]).halign(gtk::Align::Center).valign(gtk::Align::Center).can_target(false).visible(false).build();
    root.add_overlay(&hint);
    let notice = gtk::Label::builder().css_classes(["player-notice"]).halign(gtk::Align::Center).valign(gtk::Align::Start).margin_top(72).margin_start(16).margin_end(16).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(40).can_target(false).visible(false).build();
    root.add_overlay(&notice);

    // Skip and up next, above the seek bar.
    let corner = gtk::Box::builder().orientation(gtk::Orientation::Vertical).halign(gtk::Align::End).valign(gtk::Align::End).margin_end(24).margin_bottom(104).build();
    let skip = gtk::Button::builder().css_classes(["player-skip"]).visible(false).build();
    corner.append(&skip);
    let up_next = gtk::Box::builder().spacing(12).css_classes(["player-upnext"]).visible(false).build();
    up_next.set_size_request(320, -1);
    let up_next_art = gtk::Box::new(gtk::Orientation::Vertical, 0);
    up_next.append(&up_next_art);
    let un_col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    un_col.set_hexpand(true);
    let up_next_label = gtk::Label::builder().xalign(0.0).css_classes(["ctrl-label", "accent-text"]).build();
    let up_next_title = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build();
    let up_next_sub = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["caption", "player-muted"]).build();
    un_col.append(&up_next_label);
    un_col.append(&up_next_title);
    un_col.append(&up_next_sub);
    let un_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let play_now = gtk::Button::builder().label(t("Play now")).css_classes(["flat", "accent-text"]).build();
    let hide_up = gtk::Button::builder().label(t("Hide")).css_classes(["flat", "player-muted"]).build();
    un_buttons.append(&play_now);
    un_buttons.append(&hide_up);
    un_col.append(&un_buttons);
    up_next.append(&un_col);
    corner.append(&up_next);
    root.add_overlay(&corner);

    // The error overlay.
    let error = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(14).css_classes(["player-error"]).halign(gtk::Align::Fill).valign(gtk::Align::Fill).visible(false).build();
    let inner = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(14).halign(gtk::Align::Center).valign(gtk::Align::Center).vexpand(true).margin_start(32).margin_end(32).build();
    inner.append(&gtk::Label::builder().label(t("This won't play right now")).css_classes(["title-2"]).wrap(true).build());
    let error_text = gtk::Label::builder().wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).justify(gtk::Justification::Center).css_classes(["player-muted"]).max_width_chars(44).build();
    inner.append(&error_text);
    // Stacked: side by side the two buttons are wider than a phone held upright.
    let eb = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).halign(gtk::Align::Center).build();
    let retry = widgets::cta(t("Try again"), None, |_| {});
    let convert = gtk::Button::builder().css_classes(["secondary-button"]).build();
    convert.set_child(Some(&adw::ButtonContent::builder().label(t("Converted by the server")).icon_name("view-refresh-symbolic").build()));
    crate::ui::fit::button(&convert);
    eb.append(&retry);
    eb.append(&convert);
    inner.append(&eb);
    let close = gtk::Button::builder().label(t("Close")).css_classes(["flat"]).halign(gtk::Align::Center).build();
    inner.append(&close);
    error.append(&inner);
    root.add_overlay(&error);

    let ui = Ui {
        root,
        picture,
        controls,
        title,
        subtitle,
        tracks: tracks.clone(),
        play: play.clone(),
        position,
        remaining,
        chapter_box,
        chapter: chapter.clone(),
        next_chapter: next_chapter.clone(),
        next: next.clone(),
        seek: seek.clone(),
        seek_row,
        live,
        preview,
        preview_pic,
        preview_time,
        spinner,
        hint,
        dim,
        notice,
        skip: skip.clone(),
        up_next,
        up_next_label,
        up_next_title,
        up_next_sub,
        up_next_art,
        error,
        error_text,
        shown: Cell::new(true),
        last_poke: Cell::new(0),
        scrub: Rc::new(Cell::new(None)),
        updating_seek: Rc::new(Cell::new(false)),
        sheet_open: Cell::new(false),
        notice_seen: RefCell::new(None),
        up_next_for: RefCell::new(None),
    };
    wire(p, &ui, back, options, rew, fwd, prev_chapter, play_now, hide_up, retry, convert, close);
    ui
}

/// How dark the picture gets at the lowest brightness on a screen whose own can't be set.
const DIMMEST: f64 = 0.85;

/// Shows `text` in the middle for a moment (seek and volume hints).
fn show_hint(hint: &gtk::Label, text: &str) {
    hint.set_label(text);
    hint.set_visible(true);
    let h = hint.clone();
    let stamp = now_ms();
    unsafe { h.set_data("hint-at", stamp) };
    glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || {
        if unsafe { h.data::<i64>("hint-at").map(|v| *v.as_ref()) } == Some(stamp) {
            h.set_visible(false);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn wire(p: &Rc<Player>, ui: &Ui, back: gtk::Button, options: gtk::Button, rew: gtk::Button, fwd: gtk::Button, prev_chapter: gtk::Button, play_now: gtk::Button, hide_up: gtk::Button, retry: gtk::Button, convert: gtk::Button, close: gtk::Button) {
    let pw = Rc::downgrade(p);
    let with = move |f: Box<dyn Fn(&Rc<Player>)>| {
        let pw = pw.clone();
        move || {
            if let Some(p) = pw.upgrade() {
                f(&p)
            }
        }
    };
    let seek_step = prefs::load().seek_step_seconds.max(1) as i64 * 1000;
    let on = |b: &gtk::Button, f: Box<dyn Fn(&Rc<Player>)>| {
        let g = with(f);
        b.connect_clicked(move |_| g());
    };
    on(&back, Box::new(|p| p.close()));
    on(&close, Box::new(|p| p.close()));
    on(&rew, Box::new(move |p| p.seek_by(-seek_step)));
    on(&fwd, Box::new(move |p| p.seek_by(seek_step)));
    on(&ui.play, Box::new(|p| p.toggle_play()));
    on(&prev_chapter, Box::new(|p| p.previous_chapter()));
    on(&ui.next_chapter, Box::new(|p| p.next_chapter()));
    on(&ui.next, Box::new(|p| p.play_next()));
    on(&play_now, Box::new(|p| p.play_next()));
    on(&hide_up, Box::new(|p| p.dismiss_up_next()));
    on(&ui.skip, Box::new(|p| p.skip_segment(false)));
    on(&retry, Box::new(|p| p.retry()));
    on(&convert, Box::new(|p| p.force_transcode()));
    on(&ui.tracks, Box::new(tracks_sheet));
    on(&options, Box::new(settings_sheet));
    on(&ui.chapter, Box::new(chapters_sheet));
    // Every button keeps the controls up a little longer.
    for b in [&back, &options, &rew, &fwd, &prev_chapter, &ui.play, &ui.next_chapter, &ui.next] {
        let root = ui.root.clone();
        b.connect_clicked(move |_| {
            unsafe { root.set_data("poke", now_ms()) };
        });
    }

    // Seek bar: moving it shows the time and trickplay picture; letting go seeks.
    let pw = Rc::downgrade(p);
    let (scrub_ui, preview, preview_pic, preview_time) = (ui.seek.clone(), ui.preview.clone(), ui.preview_pic.clone(), ui.preview_time.clone());
    let scrub = ui.scrub.clone();
    {
        let (pw, scrub, upd) = (pw.clone(), scrub.clone(), ui.updating_seek.clone());
        scrub_ui.connect_value_changed(move |s| {
            // Value changes made by refresh_position aren't the user's.
            if upd.get() {
                return;
            }
            let Some(p) = pw.upgrade() else { return };
            let ms = s.value() as i64;
            scrub.set(Some(ms));
            preview_time.set_label(&fmt::clock(ms));
            show_preview(&p, ms, &preview, &preview_pic, s);
        });
    }
    {
        let (pw, scrub, preview) = (pw.clone(), scrub.clone(), ui.preview.clone());
        super::bar::when_let_go(&ui.seek, move || {
            if let (Some(p), Some(ms)) = (pw.upgrade(), scrub.take()) {
                preview.set_visible(false);
                p.seek_to(ms);
            }
        });
    }

    // Gestures on the picture: tap toggles the controls, double-tap a side skips.
    let tap = gtk::GestureClick::new();
    {
        let (pw, root, hint) = (pw.clone(), ui.root.clone(), ui.hint.clone());
        tap.connect_released(move |g, n, x, _| {
            let Some(p) = pw.upgrade() else { return };
            let w = root.width() as f64;
            let ui = ui_of(&root);
            if n == 2 && (x < w * 0.4 || x > w * 0.6) {
                let fwd = x > w * 0.6;
                let step = prefs::load().seek_step_seconds.max(1) as i64;
                p.seek_by(if fwd { step * 1000 } else { -step * 1000 });
                show_hint(&hint, &f(if fwd { "+{a0}s" } else { "−{a0}s" }, &[("a0", &step)]));
                g.set_state(gtk::EventSequenceState::Claimed);
                return;
            }
            if n == 1 {
                if let Some(ui) = ui {
                    if ui.shown.get() { set_controls(&ui, false) } else { poke(&ui) }
                }
            }
        });
    }
    ui.root.add_controller(tap);
    // Drag: up and down for the brightness on the left and the volume on the right, sideways to seek (a
    // full width is three minutes).
    let drag = gtk::GestureDrag::new();
    let mode = Rc::new(Cell::new(0u8));
    let start_pos = Rc::new(Cell::new(0i64));
    let start_vol = Rc::new(Cell::new(0i32));
    // The brightness where the drag began, when it began on the left half.
    let start_light = Rc::new(Cell::new(None::<f64>));
    {
        let (pw, mode, start_pos, start_vol, start_light, root, dim) = (pw.clone(), mode.clone(), start_pos.clone(), start_vol.clone(), start_light.clone(), ui.root.clone(), ui.dim.clone());
        drag.connect_drag_begin(move |_, x, _| {
            mode.set(0);
            let left = x < root.width() as f64 / 2.0;
            start_light.set(left.then(|| super::brightness::get().unwrap_or(1.0 - dim.opacity() / DIMMEST)));
            if let Some(p) = pw.upgrade() {
                start_pos.set(p.state().position_ms);
                start_vol.set(p.engine().volume());
            }
        });
    }
    let target = Rc::new(Cell::new(None::<i64>));
    {
        let (pw, mode, start_pos, start_vol, root, hint, target, dim) = (pw.clone(), mode.clone(), start_pos.clone(), start_vol.clone(), ui.root.clone(), ui.hint.clone(), target.clone(), ui.dim.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            if !prefs::load().gestures {
                return;
            }
            let Some(p) = pw.upgrade() else { return };
            if mode.get() == 0 {
                // By finger the page's own "swipe back" would take it: claimed as soon as it goes to the right.
                // (From the very edge of the screen it stays "back".)
                let edge = g.start_point().is_some_and(|(x, _)| x < 24.0);
                if dx > 8.0 && dx > dy.abs() * 2.0 {
                    g.set_state(if edge { gtk::EventSequenceState::Denied } else { gtk::EventSequenceState::Claimed });
                    if edge {
                        return;
                    }
                }
                if dx.abs() > 24.0 && dx.abs() > dy.abs() {
                    mode.set(1);
                } else if dy.abs() > 24.0 {
                    mode.set(2);
                } else {
                    return;
                }
                g.set_state(gtk::EventSequenceState::Claimed);
            }
            let (w, h) = (root.width().max(1) as f64, root.height().max(1) as f64);
            if mode.get() == 1 {
                let dur = p.state().duration_ms;
                if dur <= 0 {
                    return;
                }
                let delta = (dx / w * 180_000.0) as i64;
                let to = (start_pos.get() + delta).clamp(0, dur);
                target.set(Some(to));
                let d = delta / 1000;
                show_hint(&hint, &f(if d >= 0 { "+{a0}s  to {a1}" } else { "−{a0}s  to {a1}" }, &[("a0", &d.abs()), ("a1", &fmt::clock(to))]));
            } else if let Some(from) = start_light.get() {
                let level = (from - dy / h).clamp(0.01, 1.0);
                if !super::brightness::set(level) {
                    dim.set_opacity((1.0 - level) * DIMMEST);
                }
                show_hint(&hint, &f("Brightness {a0}%", &[("a0", &((level * 100.0).round() as i32))]));
            } else {
                let v = (start_vol.get() as f64 - dy / h * 150.0).clamp(0.0, 100.0) as i32;
                p.engine().set_volume(v);
                if v > 0 && p.engine().muted() {
                    p.engine().set_muted(false);
                }
                show_hint(&hint, &f("Volume {a0}%", &[("a0", &v)]));
            }
        });
    }
    {
        let (pw, target) = (pw.clone(), target.clone());
        drag.connect_drag_end(move |_, _, _| {
            if let (Some(p), Some(to)) = (pw.upgrade(), target.take()) {
                p.seek_to(to);
            }
        });
    }
    ui.root.add_controller(drag);

    // Keyboard: space plays and pauses, arrows skip, Escape leaves.
    let keys = gtk::EventControllerKey::new();
    {
        let (pw, root) = (pw.clone(), ui.root.clone());
        keys.connect_key_pressed(move |_, k, _, _| {
            let Some(p) = pw.upgrade() else { return glib::Propagation::Proceed };
            if let Some(ui) = ui_of(&root) {
                poke(&ui);
            }
            let step = prefs::load().seek_step_seconds.max(1) as i64 * 1000;
            match k {
                gdk::Key::space | gdk::Key::k => p.toggle_play(),
                gdk::Key::Left | gdk::Key::j => p.seek_by(-step),
                gdk::Key::Right | gdk::Key::l => p.seek_by(step),
                gdk::Key::Escape => p.close(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
    }
    ui.root.add_controller(keys);
    // Pointer moving over the video shows the controls (desktop use).
    let motion = gtk::EventControllerMotion::new();
    {
        let root = ui.root.clone();
        let last = Rc::new(Cell::new((0.0f64, 0.0f64)));
        motion.connect_motion(move |_, x, y| {
            let (lx, ly) = last.replace((x, y));
            if (lx - x).abs() + (ly - y).abs() > 6.0 {
                if let Some(ui) = ui_of(&root) {
                    poke(&ui);
                }
            }
        });
    }
    ui.root.add_controller(motion);
}

thread_local! {
    static UIS: RefCell<Vec<(glib::WeakRef<gtk::Overlay>, std::rc::Weak<Ui>)>> = const { RefCell::new(Vec::new()) };
}

fn ui_of(root: &gtk::Overlay) -> Option<Rc<Ui>> {
    UIS.with(|u| u.borrow().iter().find(|(w, _)| w.upgrade().as_ref() == Some(root)).and_then(|(_, u)| u.upgrade()))
}

fn register(ui: &Rc<Ui>) {
    UIS.with(|u| {
        let mut u = u.borrow_mut();
        u.retain(|(w, _)| w.upgrade().is_some());
        u.push((ui.root.downgrade(), Rc::downgrade(ui)));
    });
}

fn show_preview(p: &Rc<Player>, ms: i64, preview: &gtk::Box, pic: &gtk::Picture, scale: &gtk::Scale) {
    let (Some(info), Some(item)) = (p.trickplay.borrow().clone(), p.item.borrow().clone()) else {
        preview.set_visible(true);
        pic.set_visible(false);
        return;
    };
    if info.width <= 0 || info.height <= 0 {
        return;
    }
    preview.set_visible(true);
    pic.set_visible(true);
    let per = (info.tile_width * info.tile_height).max(1);
    let index = ((ms / info.interval.max(1) as i64) as i32).min((info.thumbnail_count - 1).max(0));
    let sheet_i = index / per;
    let within = index % per;
    let (col, row) = (within % info.tile_width, within / info.tile_width);
    let height = (184.0 * info.height as f64 / info.width as f64) as i32;
    pic.set_size_request(184, height);
    // Placed over the thumb.
    let dur = p.state().duration_ms.max(1) as f64;
    let x = ((scale.width() - 184).max(0) as f64 * (ms as f64 / dur)) as i32;
    preview.set_margin_start(x.max(0));
    let Some(c) = accounts::client() else { return };
    let source = p.playback.borrow().as_ref().and_then(|pb| pb.source.id.clone());
    let url = c.url(&format!("Videos/{}/Trickplay/{}/{sheet_i}.jpg", item.id, info.width), &crate::api::Q::new().opt("mediaSourceId", source));
    let crop = move |pb: &gtk::gdk_pixbuf::Pixbuf| -> Option<gdk::Texture> {
        let (x, y) = (col * info.width, row * info.height);
        if x + info.width > pb.width() || y + info.height > pb.height() {
            return None;
        }
        #[allow(deprecated)]
        Some(gdk::Texture::for_pixbuf(&pb.new_subpixbuf(x, y, info.width, info.height)))
    };
    if let Some(pb) = SHEETS.with(|s| s.borrow().get(&url).cloned()) {
        if let Some(tex) = crop(&pb) {
            pic.set_paintable(Some(&tex));
        }
        return;
    }
    unsafe { pic.set_data("want", url.clone()) };
    let pic = pic.clone();
    rt::spawn_local(async move {
        let u2 = url.clone();
        let bytes = match rt::run(async move { c.get_bytes(&u2).await }).await {
            Ok(b) => b,
            Err(e) => {
                tracing::debug!("trickplay: {e}");
                return;
            }
        };
        if !crate::picsize::sent_opens(&bytes) {
            return;
        }
        let loader = gtk::gdk_pixbuf::PixbufLoader::new();
        if loader.write(&bytes).is_err() || loader.close().is_err() {
            tracing::debug!("trickplay: not a picture ({} bytes)", bytes.len());
            return;
        }
        let Some(pb) = loader.pixbuf() else { return };
        SHEETS.with(|s| {
            let mut s = s.borrow_mut();
            if s.len() > 40 {
                s.clear();
            }
            s.insert(url.clone(), pb.clone());
        });
        if unsafe { pic.data::<String>("want").map(|v| v.as_ref().clone()) } == Some(url) {
            if let Some(tex) = crop(&pb) {
                pic.set_paintable(Some(&tex));
            }
        }
    });
}

fn refresh_position(ui: &Ui, p: &Player) {
    let st = p.state();
    let item = p.item.borrow().clone();
    let live = p.playback.borrow().as_ref().is_some_and(|pb| pb.source.is_infinite_stream) || item.as_ref().is_some_and(|i| matches!(i.kind(), "TvChannel" | "Program"));
    ui.live.set_visible(live);
    ui.seek_row.set_visible(!live);
    ui.seek.set_visible(!live);
    let duration = if st.duration_ms > 0 { st.duration_ms } else { item.as_ref().and_then(|i| i.run_time_ticks).map(ticks_to_ms).unwrap_or(0) };
    let scrubbing = ui.scrub.get();
    let shown = scrubbing.unwrap_or(st.position_ms);
    ui.position.set_label(&fmt::clock(shown));
    ui.remaining.set_label(&format!("−{}", fmt::clock((duration - shown).max(0))));
    if scrubbing.is_none() {
        ui.updating_seek.set(true);
        ui.seek.set_range(0.0, duration.max(1) as f64);
        ui.seek.set_value(st.position_ms as f64);
        ui.updating_seek.set(false);
        ui.preview.set_visible(false);
    }
    let chapters = p.chapters();
    ui.chapter_box.set_visible(!chapters.is_empty());
    if !chapters.is_empty() {
        let cur = chapters.iter().rposition(|c| ticks_to_ms(c.start_position_ticks) <= shown).unwrap_or(0);
        let name = chapters[cur].name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| f("Chapter {a0}", &[("a0", &(cur + 1))]));
        ui.chapter.set_label(&name);
        // (A long name, or large text, made the whole page wider than the screen.)
        if let Some(l) = ui.chapter.child().and_downcast::<gtk::Label>() {
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        }
        ui.next_chapter.set_sensitive(cur + 1 < chapters.len());
    }
    if ui.up_next.is_visible() {
        let left = ((duration - st.position_ms).max(0)) / 1000;
        ui.up_next_label.set_label(&f("Up next in {a0}s", &[("a0", &left)]).to_uppercase());
    }
    ui.spinner.set_visible(p.loading.get() || (st.buffering && !st.ended && p.error.borrow().is_none()));
    ui.play.set_icon_name(if st.ended {
        "view-refresh-symbolic"
    } else if st.play_when_ready {
        "media-playback-pause-symbolic"
    } else {
        "media-playback-start-symbolic"
    });
    ui.play.set_tooltip_text(Some(if st.play_when_ready { t("Pause") } else { t("Play") }));
    // A button press elsewhere asked to keep the controls up.
    if let Some(at) = unsafe { ui.root.steal_data::<i64>("poke") } {
        ui.last_poke.set(at);
    }
}

fn refresh(ui: &Rc<Ui>, p: &Rc<Player>) {
    // A new engine (the old one got stuck) draws into a new paintable.
    let paintable = p.engine().paintable();
    if ui.picture.paintable().as_ref() != Some(&paintable) {
        ui.picture.set_paintable(Some(&paintable));
    }
    register(ui);
    let item = p.item.borrow().clone();
    if let Some(it) = &item {
        let t1 = if it.kind() == "Episode" { it.series_name.clone().unwrap_or_else(|| it.name().into()) } else { it.name().into() };
        ui.title.set_label(&t1);
        if it.kind() == "Episode" {
            ui.subtitle.set_label(&format!("S{} E{}  {}", it.parent_index_number.map(|n| n.to_string()).unwrap_or("?".into()), it.index_number.map(|n| n.to_string()).unwrap_or("?".into()), it.name()));
            ui.subtitle.set_visible(true);
        } else {
            ui.subtitle.set_visible(false);
        }
    }
    let pb = p.playback.borrow().clone();
    ui.tracks.set_visible(pb.as_ref().is_some_and(|pb| pb.audio_streams().len() > 1 || !pb.subtitle_streams().is_empty() || p.can_search_subtitles()));
    ui.next.set_visible(p.next_item.borrow().is_some());
    ui.picture.set_content_fit(match p.resize.get() {
        ResizeMode::Fit => gtk::ContentFit::Contain,
        ResizeMode::Zoom => gtk::ContentFit::Cover,
        ResizeMode::Fill => gtk::ContentFit::Fill,
    });
    // Skip, or up next.
    let seg = p.active_segment.borrow().clone();
    let next = p.next_item.borrow().clone();
    match &seg {
        Some(s) => {
            ui.skip.set_label(match s.kind.as_str() {
                "Intro" => t("Skip intro"),
                "Outro" if next.is_some() => t("Next episode"),
                "Outro" => t("Skip credits"),
                "Recap" => t("Skip recap"),
                "Preview" => t("Skip preview"),
                _ => t("Skip"),
            });
            ui.skip.set_visible(true);
            ui.up_next.set_visible(false);
        }
        None => {
            ui.skip.set_visible(false);
            let show = p.show_up_next.get() && next.is_some();
            ui.up_next.set_visible(show);
            if let (true, Some(n)) = (show, &next) {
                if ui.up_next_for.borrow().as_deref() != Some(n.id.as_str()) {
                    ui.up_next_for.replace(Some(n.id.clone()));
                    ui.up_next_title.set_label(n.name());
                    let sub = if n.kind() == "Episode" {
                        Some(f("Season {a0}, episode {a1}", &[("a0", &n.parent_index_number.map(|x| x.to_string()).unwrap_or("?".into())), ("a1", &n.index_number.map(|x| x.to_string()).unwrap_or("?".into()))]))
                    } else {
                        n.production_year.map(|y| y.to_string())
                    };
                    ui.up_next_sub.set_label(&sub.unwrap_or_default());
                    while let Some(c) = ui.up_next_art.first_child() {
                        ui.up_next_art.remove(&c);
                    }
                    let url = accounts::client().and_then(|c| c.landscape_image(n, 400));
                    let art = crate::ui::images::art(url.as_deref(), 112, 64, None, "player-upnext-art");
                    let b = gtk::Button::builder().child(&art).css_classes(["flat", "card-button"]).valign(gtk::Align::Center).build();
                    let pw = Rc::downgrade(p);
                    b.connect_clicked(move |_| {
                        if let Some(p) = pw.upgrade() {
                            p.play_next();
                        }
                    });
                    ui.up_next_art.append(&b);
                }
            }
        }
    }
    // Notice.
    let notice = p.notice.borrow().clone();
    if notice != *ui.notice_seen.borrow() {
        ui.notice_seen.replace(notice.clone());
        if let Some(n) = notice {
            ui.notice.set_label(&n);
            ui.notice.set_visible(true);
            let (lab, pw) = (ui.notice.clone(), Rc::downgrade(p));
            glib::timeout_add_local_once(std::time::Duration::from_millis(3500), move || {
                if let Some(p) = pw.upgrade() {
                    if p.notice.borrow().as_deref() == Some(lab.label().as_str()) {
                        p.notice.replace(None);
                        lab.set_visible(false);
                    }
                }
            });
        } else {
            ui.notice.set_visible(false);
        }
    }
    // Error.
    let err = p.error.borrow().clone();
    ui.error.set_visible(err.is_some());
    if let Some(e) = err {
        ui.error_text.set_label(&e);
        set_controls(ui, false);
        ui.root.set_cursor_from_name(None);
    }
    refresh_position(ui, p);
}

// ---------------------------------------------------------------- sheets

fn sheet(p: &Rc<Player>, title: &str, content: &gtk::Box) -> adw::Dialog {
    let d = adw::Dialog::builder().title(title).content_width(460).build();
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.set_margin_bottom(18);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(620).child(content).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&widgets::sheet_bar(title));
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    if let Some(ui) = ui_of_player(p) {
        ui.sheet_open.set(true);
        let u = Rc::downgrade(&ui);
        d.connect_closed(move |_| {
            if let Some(ui) = u.upgrade() {
                ui.sheet_open.set(false);
                ui.last_poke.set(now_ms());
            }
        });
    }
    d.present(Some(p.win.widget()));
    d
}

fn ui_of_player(_p: &Rc<Player>) -> Option<Rc<Ui>> {
    UIS.with(|u| u.borrow().iter().rev().find_map(|(_, u)| u.upgrade()))
}

fn header(text: &str) -> gtk::Label {
    let l = widgets::label(text);
    l.set_ellipsize(gtk::pango::EllipsizeMode::None);
    l.set_wrap(true);
    l.set_margin_top(14);
    l.set_margin_bottom(8);
    l.set_margin_start(10);
    l
}

/// A list of choices with a dot on the selected one.
fn check_list(items: Vec<(String, Option<String>, bool, Box<dyn Fn()>)>) -> gtk::ListBox {
    let lb = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    for (title, sub, selected, on) in items {
        let r = widgets::row(&title, sub.as_deref(), None);
        if selected {
            r.add_suffix(&widgets::dot("on"));
            r.add_css_class("selected-row");
        }
        r.set_activatable(true);
        r.connect_activated(move |_| on());
        lb.append(&r);
    }
    lb
}

fn tracks_sheet(p: &Rc<Player>) {
    let Some(pb) = p.playback.borrow().clone() else { return };
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let d_cell: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let close = {
        let d = d_cell.clone();
        move || {
            // Cloned out first: closing runs handlers that may clear the cell.
            let dialog = d.borrow().clone();
            if let Some(d) = dialog {
                d.close();
            }
        }
    };
    let audio = pb.audio_streams();
    if !audio.is_empty() {
        body.append(&header(t("Audio")));
        let items = audio
            .iter()
            .map(|s| {
                let (pw, idx, close) = (Rc::downgrade(p), s.index, close.clone());
                let sub = [s.codec.as_ref().map(|c| c.to_uppercase()), s.channel_layout.clone()].into_iter().flatten().collect::<Vec<_>>().join(" ");
                (
                    s.display_title.clone().or(s.language.clone()).unwrap_or_else(|| f("Track {a0}", &[("a0", &s.index)])),
                    Some(sub),
                    pb.audio_index == Some(s.index),
                    Box::new(move || {
                        if let Some(p) = pw.upgrade() {
                            p.select_audio(idx);
                        }
                        close();
                    }) as Box<dyn Fn()>,
                )
            })
            .collect();
        body.append(&check_list(items));
    }
    body.append(&header(t("Subtitles")));
    let mut items: Vec<(String, Option<String>, bool, Box<dyn Fn()>)> = vec![];
    {
        let (pw, close) = (Rc::downgrade(p), close.clone());
        items.push((
            t("Off").into(),
            None,
            pb.subtitle_index.is_none(),
            Box::new(move || {
                if let Some(p) = pw.upgrade() {
                    p.select_subtitle(-1);
                }
                close();
            }),
        ));
    }
    for s in pb.subtitle_streams() {
        let (pw, idx, close) = (Rc::downgrade(p), s.index, close.clone());
        let sub = [s.codec.as_ref().map(|c| c.to_uppercase()), s.is_external.then(|| t("external file").to_string()), s.is_forced.then(|| t("forced").to_string())].into_iter().flatten().collect::<Vec<_>>().join(", ");
        items.push((
            s.display_title.clone().or(s.language.clone()).unwrap_or_else(|| f("Track {a0}", &[("a0", &s.index)])),
            Some(sub),
            pb.subtitle_index == Some(s.index),
            Box::new(move || {
                if let Some(p) = pw.upgrade() {
                    p.select_subtitle(idx);
                }
                close();
            }),
        ));
    }
    body.append(&check_list(items));
    if p.can_search_subtitles() {
        let lb = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).margin_top(10).build();
        let (pw, close) = (Rc::downgrade(p), close.clone());
        lb.append(&widgets::nav_row(t("Search for subtitles"), Some(t("Find and download subtitles with the server's subtitle plugins")), Some("system-search-symbolic"), move || {
            close();
            let Some(p) = pw.upgrade() else { return };
            let Some(it) = p.item.borrow().clone() else { return };
            let title = if it.kind() == "Episode" { [it.series_name.clone(), it.name.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ") } else { it.name().to_string() };
            let source = p.playback.borrow().as_ref().and_then(|pb| pb.source.id.clone());
            let pw2 = Rc::downgrade(&p);
            super::subsearch::open(&p.win, &it.id, source, Some(title), Rc::new(move |s| {
                if let Some(p) = pw2.upgrade() {
                    p.on_subtitle_downloaded(s);
                }
            }));
        }));
        body.append(&lb);
    }
    if !pb.subtitle_streams().is_empty() || !pb.external_subs.is_empty() {
        subtitle_look(p, &body);
    }
    let d = sheet(p, t("Audio and subtitles"), &body);
    d_cell.replace(Some(d));
}

/// Size and colour of text subtitles (saved as settings) and their timing for this video.
fn subtitle_look(p: &Rc<Player>, body: &gtk::Box) {
    let st = prefs::load();
    body.append(&header(t("Subtitle size")));
    let pw = Rc::downgrade(p);
    body.append(&widgets::chips(prefs::SUBTITLE_SIZES.iter().map(|s| (*s, f("{a0}%", &[("a0", s)]))).collect(), Some(st.subtitle_size_percent), move |v| {
        prefs::update(|p| p.subtitle_size_percent = v);
        if let Some(p) = pw.upgrade() {
            p.apply_subtitle_style();
        }
    }));
    body.append(&header(t("Subtitle colour")));
    let names = [t("White"), t("Yellow"), t("Green"), t("Light blue"), t("Grey")];
    let pw = Rc::downgrade(p);
    body.append(&widgets::chips(prefs::SUBTITLE_COLORS.iter().zip(names).map(|((n, _), l)| (n.to_string(), l.to_string())).collect(), Some(st.subtitle_color.clone()), move |v| {
        prefs::update(|p| p.subtitle_color = v);
        if let Some(p) = pw.upgrade() {
            p.apply_subtitle_style();
        }
    }));
    body.append(&header(t("Subtitle timing")));
    if p.engine().supports_subtitle_delay() {
        let label = gtk::Label::builder().xalign(0.0).css_classes(["mono"]).margin_start(12).margin_bottom(8).build();
        let text = |d: i64| -> String {
            let secs = |ms: i64| crate::ui::fmt::decimal(&format!("{:.1}", ms as f64 / 1000.0));
            if d == 0 {
                t("In step with the video").into()
            } else if d > 0 {
                f("{a0} s later", &[("a0", &secs(d))])
            } else {
                f("{a0} s earlier", &[("a0", &secs(-d))])
            }
        };
        label.set_label(&text(p.subtitle_delay_ms.get()));
        body.append(&label);
        let row = gtk::Box::builder().spacing(8).margin_start(12).css_classes(["filter-chips"]).build();
        for (lab, step) in [("−0.5 s", -500i64), ("−0.1 s", -100), ("+0.1 s", 100), ("+0.5 s", 500), (t("Reset"), 0)] {
            let b = gtk::Button::builder().label(if step == 0 { lab.to_string() } else { crate::ui::fmt::decimal(lab) }).build();
            let (pw, label) = (Rc::downgrade(p), label.clone());
            b.connect_clicked(move |_| {
                if let Some(p) = pw.upgrade() {
                    p.set_subtitle_delay(if step == 0 { 0 } else { p.subtitle_delay_ms.get() + step });
                    label.set_label(&text(p.subtitle_delay_ms.get()));
                }
            });
            row.append(&b);
        }
        body.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).child(&row).build());
        body.append(&widgets::text(t("For this video only. Use it when subtitles show too early or too late."), &["dim-label", "caption"]));
    }
    let foot = widgets::text(t("Applies to text subtitles in both video players. Picture subtitles (PGS, DVD) are drawn as they are, and styled subtitles (ASS) in mpv keep their own colours."), &["dim-label", "caption"]);
    foot.set_margin_top(10);
    foot.set_margin_start(10);
    body.append(&foot);
}

fn chapters_sheet(p: &Rc<Player>) {
    let chapters = p.chapters();
    if chapters.is_empty() {
        return;
    }
    let pos = p.state().position_ms;
    let current = chapters.iter().rposition(|c| ticks_to_ms(c.start_position_ticks) <= pos).unwrap_or(0);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let d_cell: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let items = chapters
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (pw, d) = (Rc::downgrade(p), d_cell.clone());
            (
                c.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| f("Chapter {a0}", &[("a0", &(i + 1))])),
                Some(fmt::clock(ticks_to_ms(c.start_position_ticks))),
                i == current,
                Box::new(move || {
                    if let Some(p) = pw.upgrade() {
                        p.seek_to_chapter(i);
                    }
                    let dialog = d.borrow().clone();
                    if let Some(d) = dialog {
                        d.close();
                    }
                }) as Box<dyn Fn()>,
            )
        })
        .collect();
    body.append(&check_list(items));
    let d = sheet(p, t("Chapters"), &body);
    d_cell.replace(Some(d));
}

const SLEEP_MINUTES: [i32; 6] = [15, 30, 45, 60, 90, 120];
const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

fn quality_options() -> Vec<(Option<i64>, String)> {
    let mut v = vec![(None, t("Best available").to_string())];
    for m in [40, 20, 10, 8, 4, 2, 1] {
        v.push((Some(m * 1_000_000), f("{a0} Mbps", &[("a0", &m)])));
    }
    v.push((Some(420_000), f("{a0} kbps", &[("a0", &420)])));
    v
}

fn settings_sheet(p: &Rc<Player>) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let st = p.state();
    if p.sync_active.get() {
        let lb = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).margin_top(6).build();
        let name = crate::data::syncplay::group().map(|g| g.group_name).unwrap_or_default();
        lb.append(&widgets::row(&f("Watching together: {a0}", &[("a0", &name)]), Some(t("Play, pause and seeking apply to everyone in the group. Speed stays normal.")), Some("system-users-symbolic")));
        body.append(&lb);
    } else {
        body.append(&header(t("Speed")));
        let pw = Rc::downgrade(p);
        let sel = SPEEDS.iter().position(|s| (s - st.speed).abs() < 0.01);
        body.append(&widgets::chips(SPEEDS.iter().enumerate().map(|(i, s)| (i, if (*s - 1.0).abs() < 0.01 { t("Normal").to_string() } else { crate::ui::fmt::decimal(&format!("{s}×")) })).collect(), sel, move |i| {
            if let Some(p) = pw.upgrade() {
                p.set_speed(SPEEDS[i]);
            }
        }));
    }
    body.append(&header(t("Picture")));
    let pw = Rc::downgrade(p);
    body.append(&widgets::chips(vec![(0, t("Fit").to_string()), (1, t("Crop").to_string()), (2, t("Stretch").to_string())], Some(p.resize.get() as usize), move |i| {
        if let Some(p) = pw.upgrade() {
            p.resize.set(match i {
                1 => ResizeMode::Zoom,
                2 => ResizeMode::Fill,
                _ => ResizeMode::Fit,
            });
            p.changed();
        }
    }));
    let lb = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).margin_top(14).build();
    let pb = p.playback.borrow().clone();
    if pb.as_ref().is_some_and(|pb| !pb.offline) {
        let opts = quality_options();
        let cur = opts.iter().find(|(v, _)| *v == p.max_bitrate_override.get()).map(|(_, l)| l.clone()).unwrap_or(t("Best available").into());
        let (pw, win) = (Rc::downgrade(p), p.win.clone());
        lb.append(&widgets::nav_row(t("Quality"), Some(&cur), Some("video-display-symbolic"), move || {
            let pw = pw.clone();
            let sel = pw.upgrade().map(|p| p.max_bitrate_override.get());
            widgets::choose(&win, t("Quality"), None, quality_options(), sel, move |v| {
                if let Some(p) = pw.upgrade() {
                    p.set_max_bitrate(v);
                }
            });
        }));
    }
    let sleep_text = if p.sleep_at_end.get() {
        t("Pauses when this video ends").to_string()
    } else if let Some(left) = p.sleep_left_ms() {
        f("Pauses in {a0}", &[("a0", &fmt::clock(left))])
    } else {
        t("Off").to_string()
    };
    {
        let (pw, win) = (Rc::downgrade(p), p.win.clone());
        lb.append(&widgets::nav_row(t("Sleep timer"), Some(&sleep_text), Some("alarm-symbolic"), move || {
            let pw = pw.clone();
            let mut opts: Vec<(i32, String)> = vec![(0, t("Off").into())];
            opts.extend(SLEEP_MINUTES.iter().map(|m| (*m, f("{a0} minutes", &[("a0", m)]))));
            opts.push((SLEEP_AT_END, t("When this video ends").into()));
            let sel = pw.upgrade().map(|p| if p.sleep_at_end.get() { SLEEP_AT_END } else if p.sleep_at.get().is_none() { 0 } else { -2 });
            widgets::choose(&win, t("Sleep timer"), None, opts, sel, move |m| {
                if let Some(p) = pw.upgrade() {
                    p.set_sleep_timer(if m == 0 { None } else { Some(m) });
                }
            });
        }));
    }
    if let Some(pb) = &pb {
        let video = pb.source.media_streams.iter().find(|s| s.is("Video"));
        let audio = pb.audio_streams().into_iter().find(|a| Some(a.index) == pb.audio_index);
        let parts: Vec<String> = [
            pb.source.container.as_ref().map(|c| c.to_uppercase()),
            video.map(|v| [v.codec.as_ref().map(|c| c.to_uppercase()), v.width.map(|w| format!("{w}×{}", v.height.unwrap_or(0))), v.video_range_type.clone()].into_iter().flatten().collect::<Vec<_>>().join(" ")),
            audio.map(|a| [a.codec.as_ref().map(|c| c.to_uppercase()), a.channel_layout.clone()].into_iter().flatten().collect::<Vec<_>>().join(" ")),
            pb.source.bitrate.map(|b| f("{a0} Mbps", &[("a0", &(b / 1_000_000))])),
            pb.offline.then(|| t("downloaded").to_string()),
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
        let title = match pb.play_method.as_str() {
            "DirectPlay" => t("Playing the original file"),
            "DirectStream" => t("Streaming the original video"),
            _ => t("Converted by the server"),
        };
        lb.append(&widgets::row(title, Some(&parts.join(", ")), Some("help-about-symbolic")));
    }
    body.append(&lb);
    let _ = sheet(p, t("Playback options"), &body);
}
