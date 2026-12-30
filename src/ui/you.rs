// SPDX-License-Identifier: GPL-3.0-only
//! You, opened from your profile picture (ProfileScreen.kt): who you are, your stuff, devices,
//! settings and accounts, the server dashboard for admins, and About. Also the Accounts and servers
//! page, approving a Quick Connect code and changing your password.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;

use crate::data::accounts;
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

const SPONSOR_URL: &str = "https://github.com/sponsors/VoidedKN0X";
const REPO_URL: &str = "https://github.com/VoidedKN0X/JellyCtrl-Linux";
const ISSUES_URL: &str = "https://github.com/VoidedKN0X/JellyCtrl-Linux/issues";
const LICENCE_URL: &str = "https://www.gnu.org/licenses/gpl-3.0.html";

pub fn open(win: &Window) {
    let body = widgets::column();
    let Some(session) = accounts::active() else {
        // Locked or signed out: nothing personal to show.
        return;
    };
    let acc = session.account.clone();
    let client = session.client.clone();

    // Who you are.
    let header = gtk::Box::builder().spacing(16).margin_start(20).margin_end(20).margin_top(8).margin_bottom(18).build();
    let url = acc.user_image_tag.as_deref().map(|tag| client.user_image_url(&acc.user_id, Some(tag)));
    let avatar = crate::ui::images::avatar(url.as_deref(), &acc.user_name, 68);
    avatar.add_css_class("you-avatar");
    header.append(&avatar);
    let names = gtk::Box::new(gtk::Orientation::Vertical, 4);
    names.set_valign(gtk::Align::Center);
    names.set_hexpand(true);
    names.append(&gtk::Label::builder().label(&acc.user_name).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["title-2"]).build());
    let addr = acc.server_url.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_string();
    names.append(&gtk::Label::builder().label(if addr.is_empty() { acc.server_name.clone() } else { addr }).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["mono", "dim-label"]).build());
    if acc.server_url.to_lowercase().starts_with("http://") {
        names.append(&gtk::Label::builder().label(t("Not encrypted (HTTP)")).xalign(0.0).wrap(true).css_classes(["mono", "error-text"]).build());
    }
    header.append(&names);
    body.append(&header);

    // Your stuff.
    let g = Group::new(Some(t("Your stuff")));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Favourites"), None, Some("heart-outline-symbolic"), move || crate::ui::favorites::open(&w)));
    let w = win.clone();
    let dl = widgets::nav_row(t("Downloads"), crate::ui::downloads::summary().as_deref(), Some("folder-download-symbolic"), move || crate::ui::downloads::open(&w));
    let dl2 = dl.clone();
    crate::data::downloads::watch(&dl, move || {
        let s = crate::ui::downloads::summary().unwrap_or_default();
        dl2.set_subtitle(&gtk::glib::markup_escape_text(&s));
    });
    g.add(&dl);
    let w = win.clone();
    let live = widgets::nav_row(t("Live TV"), None, Some("tv-symbolic"), move || crate::ui::livetv::open(&w));
    live.set_visible(false);
    g.add(&live);
    body.append(&g.root);
    // Live TV only when the server has it for you.
    {
        let (c, live) = (client.clone(), live.clone());
        rt::spawn_local(async move {
            let views = rt::run(async move { c.user_views().await }).await.unwrap_or_default();
            live.set_visible(views.iter().any(|v| v.collection_type.as_deref() == Some("livetv")));
        });
    }
    // The admin flag, in case your role changed on the server.
    {
        let c = client.clone();
        rt::spawn_local(async move {
            if let Ok(me) = rt::run(async move { c.current_user().await }).await {
                accounts::update_admin_flag(me.policy.is_some_and(|p| p.is_administrator));
            }
        });
    }

    let g = Group::new(Some(t("Devices")));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Control another device"), Some(t("Play and pause Jellyfin on your TV or browser")), Some("video-display-symbolic"), move || crate::ui::remote::open(&w)));
    let w = win.clone();
    let sync_summary = crate::data::syncplay::group().map(|g| f("In \"{a0}\"", &[("a0", &g.group_name)])).unwrap_or_else(|| t("Play in step with others (SyncPlay)").to_string());
    g.add(&widgets::nav_row(t("Watch together"), Some(&sync_summary), Some("system-users-symbolic"), move || crate::ui::syncplay::open(&w)));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Sign in another device"), Some(t("Approve a Quick Connect code")), Some("dialog-password-symbolic"), move || quick_connect(&w)));
    body.append(&g.root);

    let g = Group::new(Some(t("App")));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Settings"), None, Some("emblem-system-symbolic"), move || crate::ui::settings::open(&w)));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Switch account or server"), None, Some("system-switch-user-symbolic"), move || accounts_page(&w)));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Change password"), None, Some("dialog-password-symbolic"), move || change_password(&w)));
    body.append(&g.root);

    if acc.is_admin {
        let g = Group::new(Some(t("Server")));
        let w = win.clone();
        g.add(&widgets::nav_row(t("Server dashboard"), Some(t("Users, libraries, plugins, tasks and logs")), Some("preferences-system-symbolic"), move || crate::ui::admin::open(&w)));
        body.append(&g.root);
    }

    let g = Group::new(Some(t("About")));
    for (title, sub, icon, url) in [
        (t("Report a bug"), t("Found a problem or have an idea? Open an issue on GitHub"), "dialog-warning-symbolic", ISSUES_URL),
        (t("Source code"), "github.com/VoidedKN0X/JellyCtrl-Linux", "text-x-generic-symbolic", REPO_URL),
        (t("Licence"), t("GNU General Public License v3.0"), "x-office-document-symbolic", LICENCE_URL),
    ] {
        let w = win.clone();
        g.add(&widgets::nav_row(title, Some(sub), Some(icon), move || widgets::open_url(&w, url)));
    }
    body.append(&g.root);

    // Donations: the one accent button on the page.
    let w = win.clone();
    let support = widgets::cta(t("Support JellyCtrl"), Some("emblem-favorite-symbolic"), move |_| widgets::open_url(&w, SPONSOR_URL));
    support.set_margin_start(20);
    support.set_margin_end(20);
    support.set_margin_top(16);
    body.append(&support);
    let sub = widgets::text(t("JellyCtrl is free and open source. Sponsor development on GitHub"), &["dim-label", "caption"]);
    sub.set_justify(gtk::Justification::Center);
    sub.set_xalign(0.5);
    sub.set_margin_top(8);
    sub.set_margin_start(20);
    sub.set_margin_end(20);
    body.append(&sub);
    for s in [f("JellyCtrl {a0} · VKNXWorks", &[("a0", &env!("CARGO_PKG_VERSION"))]).to_uppercase(), t("GOOGLE-FREE · TELEMETRY-FREE · ARM64").to_string()] {
        body.append(&gtk::Label::builder().label(s).wrap(true).justify(gtk::Justification::Center).css_classes(["ctrl-label"]).margin_top(10).margin_start(20).margin_end(20).build());
    }
    let (page, _) = widgets::page(t("You"), &widgets::scroll(&body));
    win.push(&page);
}

/// Change password: current, new, new again.
fn change_password(win: &Window) {
    let d = adw::AlertDialog::new(Some(t("Change password")), None);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let current = adw::PasswordEntryRow::builder().title(t("Current password")).build();
    crate::ui::hint::fits(&current);
    let new = adw::PasswordEntryRow::builder().title(t("New password")).build();
    crate::ui::hint::fits(&new);
    let again = adw::PasswordEntryRow::builder().title(t("New password again")).build();
    crate::ui::hint::fits(&again);
    for e in [&current, &new, &again] {
        if widgets::large_text() {
            // No room for the name in the field itself: "New password" and "New password again" looked the same.
            widgets::name_above(&list, e);
        } else {
            widgets::name_fits(e);
        }
        list.append(e);
    }
    let error = gtk::Label::builder().wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).css_classes(["error-text"]).visible(false).margin_top(8).build();
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.append(&list);
    b.append(&error);
    d.set_extra_child(Some(&b));
    d.add_response("cancel", t("Cancel"));
    d.set_close_response("cancel");
    let busy = Rc::new(Cell::new(false));
    let (w2, d2) = (win.clone(), d.clone());
    // A button of its own, so a mistake keeps the dialog open with the reason.
    let go = gtk::Button::builder().label(t("Change password")).css_classes(["suggested-action", "pill"]).halign(gtk::Align::Center).margin_top(12).build();
    crate::ui::fit::button(&go);
    b.append(&go);
    go.connect_clicked(move |_| {
        if busy.get() {
            return;
        }
        if new.text() != again.text() {
            error.set_label(t("The new passwords don't match"));
            error.set_visible(true);
            return;
        }
        let Some(c) = accounts::client() else { return };
        busy.set(true);
        let (cur, nw) = (current.text().to_string(), new.text().to_string());
        let (w, d, error, busy) = (w2.clone(), d2.clone(), error.clone(), busy.clone());
        rt::spawn_local(async move {
            let r = rt::run(async move { c.change_own_password(&cur, &nw).await }).await;
            busy.set(false);
            match r {
                Ok(()) => {
                    w.toast(t("Password changed"));
                    d.close();
                }
                Err(e) => {
                    error.set_label(&crate::ui::util::humanize(&e));
                    error.set_visible(true);
                }
            }
        });
    });
    d.present(Some(win.widget()));
}

/// Approve a Quick Connect code shown on another device, after a clear warning.
pub fn quick_connect(win: &Window) {
    let Some(session) = accounts::active() else { return };
    let acc = session.account;
    let body = gtk::Box::new(gtk::Orientation::Vertical, 20);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_top(16);
    body.set_margin_bottom(24);
    body.append(&widgets::text(t("On the other device, choose Quick Connect when signing in. Type the six-digit code it shows and it signs in as you."), &["dim-label"]));
    body.append(&widgets::text(
        if acc.is_admin {
            t("Only enter a code from a device you're holding yourself. Never use a code someone sent you: it would give them full control of your server.")
        } else {
            t("Only enter a code from a device you're holding yourself. Never use a code someone sent you.")
        },
        &["error-text"],
    ));
    let entry = gtk::Entry::builder().placeholder_text("000000").input_purpose(gtk::InputPurpose::Digits).max_length(6).xalign(0.5).css_classes(if widgets::large_text() { vec!["qc-code", "large"] } else { vec!["qc-code"] }).build();
    crate::ui::hint::fits(&entry);
    crate::ui::widgets::said_as(&entry, t("Sign in another device"));
    body.append(&entry);
    let approve = widgets::cta(t("Approve"), None, |_| {});
    approve.set_sensitive(false);
    body.append(&approve);
    {
        let a = approve.clone();
        entry.connect_changed(move |e| {
            let digits: String = e.text().chars().filter(|c| c.is_ascii_digit()).take(6).collect();
            if digits != e.text().as_str() {
                e.set_text(&digits);
                return;
            }
            a.set_sensitive(digits.len() == 6);
        });
    }
    let (page, _) = widgets::page(t("Sign in another device"), &widgets::scroll(&body));
    let (w, e, a) = (win.clone(), entry.clone(), approve.clone());
    let p2 = page.clone();
    approve.connect_clicked(move |_| {
        let code = e.text().to_string();
        let title = f("Sign in another device as {a0}?", &[("a0", &acc.user_name)]);
        let msg = if acc.is_admin {
            f("The device showing code {a0} gets access to everything on your account, including the server dashboard. An administrator can sign it out again from the server dashboard's device list.", &[("a0", &code)])
        } else {
            f("The device showing code {a0} gets access to everything on your account. An administrator can sign it out again from the server dashboard's device list.", &[("a0", &code)])
        };
        let (w2, a2, p3) = (w.clone(), a.clone(), p2.clone());
        widgets::confirm(&w, &title, Some(&msg), t("Sign it in"), false, move || {
            let Some(c) = accounts::client() else { return };
            a2.set_sensitive(false);
            if let Some(l) = a2.child().and_downcast::<adw::ButtonContent>() {
                l.set_label(t("Approving"));
            }
            let (w3, a3, p4, code) = (w2.clone(), a2.clone(), p3.clone(), code.clone());
            rt::spawn_local(async move {
                let r = rt::run(async move { c.quick_connect_authorize(&code).await }).await;
                a3.set_sensitive(true);
                if let Some(l) = a3.child().and_downcast::<adw::ButtonContent>() {
                    l.set_label(t("Approve"));
                }
                match r {
                    Ok(true) => {
                        w3.toast(t("Device signed in"));
                        if w3.nav().visible_page().as_ref() == Some(&p4) {
                            w3.pop();
                        }
                    }
                    Ok(false) => w3.toast(t("That code wasn't accepted. Check it and try again.")),
                    Err(e) => w3.toast(&crate::ui::util::humanize(&e)),
                }
            });
        });
    });
    win.push(&page);
    entry.grab_focus();
}

/// Accounts and servers: switch, sign out, add.
pub fn accounts_page(win: &Window) {
    let body = widgets::column();
    let (page, _) = widgets::page(t("Accounts and servers"), &widgets::scroll(&body));
    fill_accounts(win, &body);
    let b = body.clone();
    let w = win.clone();
    accounts::watch(&body, move || fill_accounts(&w, &b));
    win.push(&page);
}

fn fill_accounts(win: &Window, body: &gtk::Box) {
    while let Some(c) = body.first_child() {
        body.remove(&c);
    }
    let active = accounts::active().map(|s| s.account.key());
    let list = accounts::list();
    let mut servers: Vec<(String, String)> = vec![];
    for a in &list {
        let k = (a.server_name.clone(), a.server_url.clone());
        if !servers.contains(&k) {
            servers.push(k);
        }
    }
    for (name, url) in servers {
        let footer = if url.to_lowercase().starts_with("http://") { format!("{url}  ·  {}", t("Not encrypted (HTTP)")) } else { url.clone() };
        let g = Group::new(Some(&name)).with_footer(&footer);
        for a in list.iter().filter(|a| a.server_name == name && a.server_url == url) {
            let is_active = Some(a.key()) == active;
            let sub = match (is_active, a.is_admin) {
                (true, true) => t("Signed in now, administrator"),
                (true, false) => t("Signed in now"),
                (false, true) => t("Administrator"),
                (false, false) => t("Tap to switch"),
            };
            let r = widgets::row(&a.user_name, Some(sub), Some(if is_active { "object-select-symbolic" } else { "avatar-default-symbolic" }));
            if !is_active {
                r.set_activatable(true);
                let (w, key) = (win.clone(), a.key());
                r.connect_activated(move |_| {
                    accounts::switch_to(&key);
                    w.show_main();
                });
            }
            let (w, key, user) = (win.clone(), a.key(), a.user_name.clone());
            let out = widgets::icon_button("system-log-out-symbolic", &f("Sign out {a0}", &[("a0", &user)]), move |_| {
                let (w2, key) = (w.clone(), key.clone());
                widgets::confirm(
                    &w,
                    &f("Sign out {a0}?", &[("a0", &user)]),
                    Some(t("This signs the account out on the server and removes it from this phone. Its downloads stay until you delete them.")),
                    t("Sign out"),
                    true,
                    move || {
                        let was_active = accounts::active().map(|s| s.account.key()) == Some(key.clone());
                        if !accounts::sign_out(&key) {
                            w2.toast(t("Still signed in: this couldn't be saved. Is this phone's storage full?"));
                            return;
                        }
                        crate::data::downloads::forget_progress(&key);
                        if was_active || accounts::active().is_none() {
                            w2.show_main();
                        } else {
                            accounts::changed();
                        }
                    },
                );
            });
            out.set_valign(gtk::Align::Center);
            r.add_suffix(&out);
            g.add(&r);
        }
        body.append(&g.root);
    }
    let g = Group::new(None);
    let w = win.clone();
    g.add(&widgets::button_row(t("Add an account or server"), None, Some("list-add-symbolic"), move || crate::ui::signin::open_add(&w)));
    body.append(&g.root);
}
