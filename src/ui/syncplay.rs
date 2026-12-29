// SPDX-License-Identifier: GPL-3.0-only
//! Watch together, Jellyfin's SyncPlay (SyncPlayScreen.kt): start a group or join one on this
//! server. While in a group, what you play is played for everyone in it, and play, pause and
//! seeking move everyone together.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;

use crate::data::{accounts, socket, syncplay};
use crate::i18n::{f, p, t};
use crate::rt;
use crate::ui::util::humanize;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

fn state_label(state: &str) -> &'static str {
    match state {
        "Playing" => t("Playing"),
        "Paused" => t("Paused"),
        "Waiting" => t("Waiting for everyone"),
        _ => t("Nothing playing"),
    }
}

pub fn open(win: &Window) {
    let body = widgets::column();
    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&holder);
    let (page, _) = widgets::page(t("Watch together"), &widgets::scroll(&body));
    let busy = Rc::new(Cell::new(false));
    let groups: Rc<std::cell::RefCell<Option<Vec<syncplay::SyncGroup>>>> = Rc::new(std::cell::RefCell::new(None));

    let fill: Rc<dyn Fn()> = {
        let (win, holder, groups, busy) = (win.clone(), holder.clone(), groups.clone(), busy.clone());
        let me: Rc<std::cell::RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(std::cell::RefCell::new(None));
        let me2 = me.clone();
        let f: Rc<dyn Fn()> = Rc::new(move || {
            let Some(refill) = me2.borrow().clone() else { return };
            let act = {
                let (win, busy, refill) = (win.clone(), busy.clone(), refill.clone());
                move |fut: std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>>>>| {
                    if busy.replace(true) {
                        return;
                    }
                    let (win, busy, refill) = (win.clone(), busy.clone(), refill.clone());
                    rt::spawn_local(async move {
                        if let Err(e) = fut.await {
                            win.toast(&humanize(&e));
                        }
                        busy.set(false);
                        refill();
                    });
                }
            };
            let current = syncplay::group();
            while let Some(c) = holder.first_child() {
                holder.remove(&c);
            }
            let mine = Group::new(Some(if current.is_some() { t("Your group") } else { t("Start") }));
            holder.append(&mine.root);
            match &current {
                Some(g) => {
                    mine.set_footer(Some(t("Whatever you play now is played for everyone in the group, and play, pause and seeking move everyone together. Closing the video doesn't leave the group; the others just stop waiting for you.")));
                    let mut parts = vec![state_label(&g.state).to_string()];
                    if !g.participants.is_empty() {
                        parts.push(g.participants.join(", "));
                    }
                    if !socket::connected() {
                        parts.push(t("reconnecting").into());
                    }
                    let name = if g.group_name.is_empty() { t("Watch together").to_string() } else { g.group_name.clone() };
                    let r = widgets::row(&name, Some(&parts.join(" · ")), Some("system-users-symbolic"));
                    mine.add(&r);
                    if syncplay::queue().is_some_and(|q| q.current().is_some()) {
                        let w = win.clone();
                        mine.add(&widgets::nav_row(t("Open what the group is watching"), Some(t("Joins the video at the moment the group is at")), Some("media-playback-start-symbolic"), move || crate::player::play_sync(&w)));
                    }
                    let act2 = act.clone();
                    let leave = widgets::button_row(t("Leave the group"), None, Some("system-log-out-symbolic"), move || act2(Box::pin(syncplay::leave())));
                    leave.add_css_class("error-text");
                    mine.add(&leave);
                }
                None => {
                    mine.set_footer(Some(t("Watch together uses your Jellyfin server's SyncPlay: everyone in a group sees the same moment of the same video, each on their own device. Your account needs SyncPlay permission on the server.")));
                    let (w, act2) = (win.clone(), act.clone());
                    mine.add(&widgets::nav_row(t("Start a group"), Some(t("Others on this server can then join it")), Some("list-add-symbolic"), move || {
                        let user = accounts::active().map(|s| s.account.user_name).unwrap_or_default();
                        let act3 = act2.clone();
                        widgets::prompt(&w, t("Start a group"), None, &f("{a0}'s group", &[("a0", &user)]), t("Group name"), t("Start"), gtk::InputPurpose::FreeForm, move |name| {
                            let name: String = name.trim().chars().take(60).collect();
                            if !name.is_empty() {
                                act3(Box::pin(syncplay::create(name)));
                            }
                        });
                    }));
                }
            }
            let others = Group::new(Some(if current.is_none() { t("Groups on this server") } else { t("Other groups") }));
            holder.append(&others.root);
            match groups.borrow().as_ref() {
                None => others.add(&widgets::loading()),
                Some(list) => {
                    let list: Vec<_> = list.iter().filter(|g| !current.as_ref().is_some_and(|c| syncplay::same_id(Some(&c.group_id), Some(&g.group_id)))).cloned().collect();
                    if list.is_empty() {
                        let r = refill.clone();
                        others.add(&widgets::button_row(t("No groups right now"), Some(t("Tap to look again")), Some("view-refresh-symbolic"), move || r()));
                    }
                    for g in list {
                        let mut parts = vec![state_label(&g.state).to_string(), p("{n} person", "{n} people", g.participants.len() as i64, &[])];
                        if !g.participants.is_empty() {
                            parts.push(g.participants.join(", "));
                        }
                        let name = if g.group_name.is_empty() { t("Watch together").to_string() } else { g.group_name.clone() };
                        let (act2, id) = (act.clone(), g.group_id.clone());
                        others.add(&widgets::nav_row(&name, Some(&parts.join(" · ")), Some("system-users-symbolic"), move || act2(Box::pin(syncplay::join(id.clone())))));
                    }
                }
            }
        });
        me.replace(Some(f.clone()));
        f
    };
    // The group list, looked up again every few seconds while this screen shows.
    let load: Rc<dyn Fn()> = {
        let (groups, fill) = (groups.clone(), fill.clone());
        Rc::new(move || {
            let (groups, fill) = (groups.clone(), fill.clone());
            rt::spawn_local(async move {
                if let Ok(list) = syncplay::list_groups().await {
                    syncplay::reconcile(&list);
                    // For checking on a device: JELLYCTRL_SYNCPLAY_JOIN=1 joins the first group listed.
                    if crate::hook!("JELLYCTRL_SYNCPLAY_JOIN").is_ok() && syncplay::group().is_none() {
                        if let Some(g) = list.first() {
                            let _ = syncplay::join(g.group_id.clone()).await;
                        }
                    }
                    groups.replace(Some(list));
                }
                rt::finger_up().await;
                fill();
            });
        })
    };
    syncplay::set_screen_open(true);
    page.connect_hidden(|_| syncplay::set_screen_open(false));
    page.connect_shown(|_| syncplay::set_screen_open(true));
    {
        let fill = fill.clone();
        syncplay::watch(&body, move || {
            let fill = fill.clone();
            rt::spawn_local(async move {
                rt::finger_up().await;
                fill();
            });
        });
    }
    {
        let (load, b) = (load.clone(), body.downgrade());
        gtk::glib::timeout_add_seconds_local(5, move || {
            let Some(b) = b.upgrade() else { return gtk::glib::ControlFlow::Break };
            if b.is_mapped() {
                load();
            }
            gtk::glib::ControlFlow::Continue
        });
    }
    fill();
    load();
    win.push(&page);
}
