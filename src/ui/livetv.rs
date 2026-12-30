// SPDX-License-Identifier: GPL-3.0-only
//! Live TV: channels with what's on now, a 12-hour guide where you schedule recordings, your
//! recordings, and what's scheduled (LiveTvScreen.kt).

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::livetv::TimerInfo;
use crate::api::models::Item;
use crate::data::accounts;
use crate::i18n::t;
use crate::ui::cards::{self, GUTTER};
use crate::ui::fmt;
use crate::ui::images;
use crate::ui::widgets::{self, Loader};
use crate::ui::window::Window;

pub fn open(win: &Window) {
    open_tab(win, "channels");
}

/// Live TV on one of its tabs: "channels", "guide", "recorded" or "scheduled".
pub fn open_tab(win: &Window, tab: &str) {
    let stack = gtk::Stack::builder().vhomogeneous(false).transition_type(gtk::StackTransitionType::Crossfade).vexpand(true).build();
    stack.add_named(&channels(win), Some("channels"));
    stack.add_named(&guide(win), Some("guide"));
    stack.add_named(&recordings(win), Some("recorded"));
    stack.add_named(&timers(win), Some("scheduled"));
    let tab: &'static str = match tab {
        "guide" => "guide",
        "recorded" => "recorded",
        "scheduled" => "scheduled",
        _ => "channels",
    };
    stack.set_visible_child_name(tab);
    let tabs = vec![("channels", t("Channels").to_string()), ("guide", t("Guide").to_string()), ("recorded", t("Recorded").to_string()), ("scheduled", t("Scheduled").to_string())];
    let s2 = stack.clone();
    let switcher = widgets::chips(tabs, Some(tab), move |name| s2.set_visible_child_name(name));
    let (page, _) = widgets::page(t("Live TV"), &stack);
    if let Some(tv) = page.child().and_downcast::<adw::ToolbarView>() {
        tv.add_top_bar(&switcher);
    }
    win.push(&page);
}

fn play_channel(win: &Window, id: &str) {
    crate::player::play(win, id, Some(0));
}

/// How far a programme is (0..1), None without times.
fn programme_progress(p: Option<&Item>) -> Option<f64> {
    let p = p?;
    let start = fmt::iso_to_epoch_ms(p.start_date.as_deref())?;
    let end = fmt::iso_to_epoch_ms(p.end_date.as_deref())?;
    if end <= start {
        return None;
    }
    let now = glib::real_time() / 1000;
    Some(((now - start) as f64 / (end - start) as f64).clamp(0.0, 1.0))
}

fn channel_title(ch: &Item) -> String {
    [ch.channel_number.clone(), ch.name.clone()].into_iter().flatten().collect::<Vec<_>>().join("  ")
}

fn no_channels() -> gtk::Widget {
    widgets::empty("video-display-symbolic", t("No channels"), Some(t("Set up a tuner in the server's Live TV settings."))).upcast()
}

fn channels(win: &Window) -> gtk::Widget {
    let w = win.clone();
    let l = Loader::new(
        || async { accounts::require()?.live_tv_channels().await },
        move |list: Vec<Item>| {
            if list.is_empty() {
                return no_channels();
            }
            let Some(client) = accounts::client() else { return widgets::loading() };
            let lb = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).valign(gtk::Align::Start).margin_start(12).margin_end(12).margin_top(8).margin_bottom(24).build();
            for ch in list {
                let row = adw::ActionRow::builder().title(glib::markup_escape_text(&channel_title(&ch))).activatable(true).build();
                let prog = ch.current_program.as_deref();
                row.set_subtitle(&glib::markup_escape_text(prog.and_then(|p| p.name.as_deref()).unwrap_or(t("No guide data"))));
                let logo = images::art(client.primary_image(&ch, 200).as_deref(), 72, 44, ch.channel_number.as_deref().or(ch.name.as_deref()), "channel-logo");
                logo.set_valign(gtk::Align::Center);
                logo.set_vexpand(false);
                logo.set_hexpand(false);
                if let Some(pic) = logo.last_child().and_downcast::<gtk::Picture>() {
                    pic.set_content_fit(gtk::ContentFit::Contain);
                }
                row.add_prefix(&logo);
                if let Some(p) = programme_progress(prog) {
                    let bar = widgets::progress(p, "accent");
                    bar.set_size_request(56, -1);
                    row.add_suffix(&bar);
                }
                let (w, id) = (w.clone(), ch.id.clone());
                row.connect_activated(move |_| play_channel(&w, &id));
                lb.append(&row);
            }
            widgets::scroll(&lb).upcast()
        },
    );
    l.stack.clone().upcast()
}

/// The programme's times and description, with Record or Cancel recording.
fn record_dialog(win: &Window, p: &Item, reload: Rc<dyn Fn()>) {
    let when = format!("{} – {}", fmt::date_time(p.start_date.as_deref()).unwrap_or_default(), fmt::time(p.end_date.as_deref()).unwrap_or_default());
    let body = match &p.overview {
        Some(o) if !o.is_empty() => format!("{when}\n\n{o}"),
        _ => when,
    };
    let d = adw::AlertDialog::new(Some(p.name()), Some(&body));
    d.connect_map(|d| crate::ui::widgets::whole_buttons(d.upcast_ref()));
    d.add_response("close", t("Close"));
    let recording = p.timer_id.clone();
    d.add_response("ok", if recording.is_some() { t("Cancel recording") } else { t("Record") });
    d.set_response_appearance("ok", if recording.is_some() { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested });
    d.set_close_response("close");
    let (w, id) = (win.clone(), p.id.clone());
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        let reload = reload.clone();
        match recording.clone() {
            None => {
                let id = id.clone();
                widgets::act(&w, async move { accounts::require()?.record_program(&id).await }, t("Recording scheduled"), move || reload());
            }
            Some(timer) => widgets::act(&w, async move { accounts::require()?.cancel_timer(&timer).await }, "", move || reload()),
        }
    });
    d.present(Some(win.widget()));
}

type GuideRows = Vec<(Item, Vec<Item>)>;

fn guide(win: &Window) -> gtk::Widget {
    let holder: Rc<RefCell<Option<Rc<Loader<GuideRows>>>>> = Rc::new(RefCell::new(None));
    let reload: Rc<dyn Fn()> = {
        let h = holder.clone();
        Rc::new(move || {
            if let Some(l) = h.borrow().clone() {
                l.reload();
            }
        })
    };
    let w = win.clone();
    let l = Loader::new(
        || async {
            let c = accounts::require()?;
            let channels = c.live_tv_channels().await?;
            let now = glib::DateTime::now_utc()?;
            let later = now.add_hours(12)?;
            let ids: Vec<String> = channels.iter().map(|c| c.id.clone()).collect();
            let programs = if ids.is_empty() { vec![] } else { c.live_tv_programs(&ids, &now.format_iso8601()?, &later.format_iso8601()?).await? };
            Ok(channels
                .into_iter()
                .map(|ch| {
                    let p: Vec<Item> = programs.iter().filter(|p| p.channel_id.as_deref() == Some(ch.id.as_str())).cloned().collect();
                    (ch, p)
                })
                .collect())
        },
        move |rows: GuideRows| {
            if rows.is_empty() {
                return no_channels();
            }
            let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
            col.set_margin_top(8);
            col.set_margin_bottom(24);
            for (ch, progs) in rows {
                let head = gtk::Button::builder().css_classes(["flat", "section-button"]).margin_start(GUTTER).margin_top(10).halign(gtk::Align::Start).build();
                // (A long name takes up to three lines: on one it made the page wider than the screen.)
                let name = channel_title(&ch);
                head.set_child(Some(&gtk::Label::builder().label(&name).tooltip_text(&name).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build()));
                let (w2, id) = (w.clone(), ch.id.clone());
                head.connect_clicked(move |_| play_channel(&w2, &id));
                col.append(&head);
                let strip = gtk::Box::builder().spacing(8).margin_start(GUTTER).margin_end(GUTTER).margin_top(6).build();
                for p in progs {
                    let live = programme_progress(Some(&p)).is_some_and(|x| x > 0.0 && x < 1.0);
                    let card = gtk::Button::builder().css_classes(["tv-program"]).build();
                    if live {
                        card.add_css_class("tv-live");
                    }
                    card.set_size_request(200, -1);
                    let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
                    let top = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                    top.append(&gtk::Label::builder().label(format!("{} – {}", fmt::time(p.start_date.as_deref()).unwrap_or_default(), fmt::time(p.end_date.as_deref()).unwrap_or_default())).xalign(0.0).css_classes(["caption", "mono"]).build());
                    if p.timer_id.is_some() {
                        top.append(&gtk::Image::builder().icon_name("media-record-symbolic").css_classes(["rec-dot"]).tooltip_text(t("Recording")).build());
                    }
                    b.append(&top);
                    let name = gtk::Label::builder().label(p.name()).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(1).hexpand(true).build();
                    // (The row counts with one line: the room for a second one, in large text, is asked for when the width is known.)
                    name.add_tick_callback(|l, _| {
                        if l.width() == 0 {
                            return gtk::glib::ControlFlow::Continue;
                        }
                        l.set_height_request(l.measure(gtk::Orientation::Vertical, l.width()).1);
                        gtk::glib::ControlFlow::Break
                    });
                    b.append(&name);
                    if let Some(e) = &p.episode_title {
                        b.append(&gtk::Label::builder().label(e).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(1).css_classes(["caption"]).build());
                    }
                    card.set_child(Some(&b));
                    let (w2, ch_id, prog, rl) = (w.clone(), ch.id.clone(), p.clone(), reload.clone());
                    cards::on_tap(&card, move || if live { play_channel(&w2, &ch_id) } else { record_dialog(&w2, &prog, rl.clone()) });
                    let (w2, prog, rl) = (w.clone(), p.clone(), reload.clone());
                    cards::on_long_press(&card, Rc::new(move || record_dialog(&w2, &prog, rl.clone())));
                    strip.append(&card);
                }
                if strip.first_child().is_none() {
                    strip.append(&gtk::Label::builder().label(t("No guide data")).css_classes(["dim-label"]).build());
                }
                col.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&strip).build());
            }
            gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&col).build().upcast()
        },
    );
    holder.replace(Some(l.clone()));
    l.stack.clone().upcast()
}

fn recordings(win: &Window) -> gtk::Widget {
    let w = win.clone();
    let l = Loader::new(
        || async { accounts::require()?.live_tv_recordings().await },
        move |recs: Vec<Item>| {
            if recs.is_empty() {
                return widgets::empty("media-record-symbolic", t("No recordings yet"), None).upcast();
            }
            let Some(client) = accounts::client() else { return widgets::loading() };
            let flow = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).homogeneous(true).column_spacing(14).row_spacing(20).min_children_per_line(1).max_children_per_line(4).margin_start(GUTTER).margin_end(GUTTER).margin_top(8).margin_bottom(24).valign(gtk::Align::Start).build();
            for r in &recs {
                let (w2, it) = (w.clone(), r.clone());
                flow.append(&images::deferring(|| cards::poster_card(&w, &client, r, 160, true, None, Some(Rc::new(move || crate::ui::actions::sheet(&w2, &it))))));
            }
            images::load_near(&flow);
            gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&flow).build().upcast()
        },
    );
    l.stack.clone().upcast()
}

fn timers(win: &Window) -> gtk::Widget {
    let holder: Rc<RefCell<Option<Rc<Loader<Vec<TimerInfo>>>>>> = Rc::new(RefCell::new(None));
    let w = win.clone();
    let h2 = holder.clone();
    let l = Loader::new(
        || async { accounts::require()?.live_tv_timers().await },
        move |list: Vec<TimerInfo>| {
            if list.is_empty() {
                return widgets::empty("alarm-symbolic", t("Nothing scheduled"), Some(t("Tap a program in the guide to record it."))).upcast();
            }
            let lb = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).valign(gtk::Align::Start).margin_start(12).margin_end(12).margin_top(8).margin_bottom(24).build();
            for tm in list {
                let sub = format!("{}  ·  {}", tm.channel_name.clone().unwrap_or_default(), fmt::date_time(tm.start_date.as_deref()).unwrap_or_default());
                let row = widgets::row(tm.name.as_deref().unwrap_or(""), Some(&sub), None);
                if let Some(id) = tm.id.clone() {
                    let (w2, h) = (w.clone(), h2.clone());
                    let b = widgets::icon_button("user-trash-symbolic", t("Cancel"), move |_| {
                        let (id, h) = (id.clone(), h.clone());
                        widgets::act(&w2, async move { accounts::require()?.cancel_timer(&id).await }, "", move || {
                            if let Some(l) = h.borrow().clone() {
                                l.reload();
                            }
                        });
                    });
                    b.set_valign(gtk::Align::Center);
                    row.add_suffix(&b);
                }
                lb.append(&row);
            }
            widgets::scroll(&lb).upcast()
        },
    );
    holder.replace(Some(l.clone()));
    l.stack.clone().upcast()
}
