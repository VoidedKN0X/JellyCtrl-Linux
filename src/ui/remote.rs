// SPDX-License-Identifier: GPL-3.0-only
//! Control playback on your other Jellyfin devices (TV apps, browsers) signed in to this server
//! (RemoteScreen.kt). Refreshed every 5 seconds while on screen.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::Client;
use crate::api::models::{SessionInfo, ticks_to_ms};
use crate::data::accounts;
use crate::i18n::{f, t};
use crate::ui::fmt;
use crate::ui::images;
use crate::ui::widgets::{self, Loader};
use crate::ui::window::Window;

/// Control another device.
pub fn open(win: &Window) {
    open_with(win, false);
}

/// The server dashboard's "Active devices": every session, with its user.
pub fn open_admin(win: &Window) {
    open_with(win, true);
}

fn open_with(win: &Window, admin_view: bool) {
    let holder: Rc<std::cell::RefCell<Option<Rc<Loader<(Client, Vec<SessionInfo>)>>>>> = Rc::new(std::cell::RefCell::new(None));
    let reload: Rc<dyn Fn()> = {
        let h = holder.clone();
        Rc::new(move || {
            if let Some(l) = h.borrow().clone() {
                l.reload();
            }
        })
    };
    let w = win.clone();
    let rl = reload.clone();
    let l = Loader::new(
        move || async move {
            let c = accounts::require()?;
            let list = c.sessions(!admin_view, Some(960)).await?;
            let mine = c.device_id.clone();
            Ok((c, list.into_iter().filter(|s| s.device_id.as_deref() != Some(mine.as_str())).collect()))
        },
        move |(client, sessions): (Client, Vec<SessionInfo>)| {
            if sessions.is_empty() {
                return widgets::empty("video-display-symbolic", t("No other devices"), Some(t("Open Jellyfin on your TV or in a browser with this account and it shows up here."))).upcast();
            }
            let col = gtk::Box::new(gtk::Orientation::Vertical, 12);
            col.set_margin_start(16);
            col.set_margin_end(16);
            col.set_margin_top(16);
            col.set_margin_bottom(24);
            for s in &sessions {
                col.append(&session_card(&w, s, &client, admin_view, rl.clone()));
            }
            widgets::scroll(&col).upcast()
        },
    );
    holder.replace(Some(l.clone()));
    let (page, _) = widgets::page(if admin_view { t("Active devices") } else { t("Control another device") }, &l.stack);
    page.set_tag(Some("remote"));
    // Refreshed while it's on screen, not in the background.
    let weak = page.downgrade();
    glib::timeout_add_local(std::time::Duration::from_secs(5), move || {
        let Some(p) = weak.upgrade() else { return glib::ControlFlow::Break };
        if p.is_mapped() && crate::is_foreground() {
            reload();
        }
        glib::ControlFlow::Continue
    });
    win.push(&page);
}

/// One device: its name, app and what it's playing, with play/pause, stop, previous and next, and
/// a message (SessionCard). `on_changed` reloads the list after a command.
pub fn session_card(win: &Window, s: &SessionInfo, client: &Client, show_user: bool, on_changed: Rc<dyn Fn()>) -> gtk::Widget {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 10);
    card.add_css_class("ctrl-card");
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    top.append(&gtk::Image::builder().icon_name("video-display-symbolic").css_classes(["accent-text"]).valign(gtk::Align::Center).build());
    let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
    names.set_hexpand(true);
    names.append(&gtk::Label::builder().label(s.device_name.as_deref().unwrap_or(t("Device"))).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build());
    let info: Vec<String> = [s.client.clone(), s.application_version.clone(), if show_user { s.user_name.clone() } else { None }, s.remote_end_point.clone()].into_iter().flatten().collect();
    names.append(&gtk::Label::builder().label(info.join("  ·  ")).xalign(0.0).wrap(true).css_classes(["caption", "dim-label"]).build());
    top.append(&names);
    let cmd = {
        let (win, client, id, done) = (win.clone(), client.clone(), s.id.clone(), on_changed.clone());
        Rc::new(move |command: &'static str| {
            let (c, id, done) = (client.clone(), id.clone(), done.clone());
            widgets::act(&win, async move { c.session_playstate(&id, command, None).await }, "", move || done());
        })
    };
    if s.supports_remote_control {
        let (w, client, id, name, done) = (win.clone(), client.clone(), s.id.clone(), s.device_name.clone(), on_changed.clone());
        let b = widgets::icon_button("mail-send-symbolic", t("Send message"), move |_| {
            let title = name.as_deref().map(|n| f("Message {a0}", &[("a0", &n)])).unwrap_or_else(|| t("Message device").into());
            let (w2, client, id, done) = (w.clone(), client.clone(), id.clone(), done.clone());
            widgets::prompt(&w, &title, None, "", t("Message"), t("Send"), gtk::InputPurpose::FreeForm, move |text| {
                if text.trim().is_empty() {
                    return;
                }
                let (c, id, done) = (client.clone(), id.clone(), done.clone());
                widgets::act(&w2, async move { c.session_message(&id, "JellyCtrl", &text).await }, "", move || done());
            });
        });
        b.set_valign(gtk::Align::Center);
        top.append(&b);
    }
    card.append(&top);
    if let Some(np) = &s.now_playing_item {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let art = images::art(client.landscape_image(np, 300).as_deref(), 96, 54, None, "remote-art");
        art.set_valign(gtk::Align::Center);
        art.set_vexpand(false);
        art.set_hexpand(false);
        row.append(&art);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        col.set_hexpand(true);
        let title = if np.kind() == "Episode" { format!("{} · {}", np.series_name.clone().unwrap_or_default(), np.name()) } else { np.name().to_string() };
        col.append(&gtk::Label::builder().label(&title).xalign(0.0).wrap(true).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).build());
        let pos = ticks_to_ms(s.play_state.as_ref().and_then(|p| p.position_ticks).unwrap_or(0));
        let dur = ticks_to_ms(np.run_time_ticks.unwrap_or(0));
        let mut line = format!("{} / {}", fmt::clock(pos), fmt::clock(dur));
        if let Some(m) = s.play_state.as_ref().and_then(|p| p.play_method.clone()) {
            line.push_str(&format!("  ·  {m}"));
        }
        if let Some(tc) = &s.transcoding_info {
            let codecs: Vec<String> = [tc.video_codec.clone(), tc.audio_codec.clone()].into_iter().flatten().collect();
            line.push_str(&format!("  ·  {}", codecs.join("/")));
        }
        col.append(&gtk::Label::builder().label(line).xalign(0.0).wrap(true).css_classes(["caption", "mono", "dim-label"]).build());
        if dur > 0 {
            col.append(&widgets::progress(pos as f64 / dur as f64, "accent"));
        }
        row.append(&col);
        card.append(&row);
        if s.supports_media_control {
            let controls = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            controls.set_halign(gtk::Align::Center);
            let paused = s.play_state.as_ref().is_some_and(|p| p.is_paused);
            let items: [(&str, &str, &'static str); 4] = [
                ("media-skip-backward-symbolic", t("Previous"), "PreviousTrack"),
                (if paused { "media-playback-start-symbolic" } else { "media-playback-pause-symbolic" }, if paused { t("Play") } else { t("Pause") }, if paused { "Unpause" } else { "Pause" }),
                ("media-playback-stop-symbolic", t("Stop"), "Stop"),
                ("media-skip-forward-symbolic", t("Next"), "NextTrack"),
            ];
            for (icon, tip, command) in items {
                let c = cmd.clone();
                controls.append(&widgets::icon_button(icon, tip, move |_| c(command)));
            }
            card.append(&controls);
        }
    }
    card.upcast()
}
