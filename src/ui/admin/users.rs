// SPDX-License-Identifier: GPL-3.0-only
//! Users (AdminUsersScreens.kt): the list with Add user, and one user's name, password, library
//! access, permissions (the policy, every field kept) and Delete user.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};

use super::{Reload, client, json_fields_editor, loader, numbers_right, page, run, section_title, with_fab};
use crate::api::admin::{saving, with};
use crate::api::admin::VirtualFolderInfo;
use crate::api::models::UserDto;
use crate::i18n::{f, t};
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;
use crate::ui::{fmt, images};

/// Policy fields shown elsewhere on the page or not editable here (they stay as they are).
pub const HIDDEN_POLICY: [&str; 14] = [
    "EnableAllFolders", "EnabledFolders", "AuthenticationProviderId", "PasswordResetProviderId", "BlockedTags", "AllowedTags", "BlockUnratedItems", "AccessSchedules", "EnabledChannels", "EnabledDevices",
    "BlockedMediaFolders", "BlockedChannels", "EnableContentDeletionFromFolders", "SyncPlayAccess",
];

pub fn open(win: &Window) {
    let w = win.clone();
    let (stack, reload) = loader(
        || async {
            // (Not before a save that is still on its way.)
            let _turn = saving().await;
            client()?.all_users().await
        },
        move |users, reload| list(&w, users, reload),
    );
    let w = win.clone();
    let r = reload.clone();
    let body = with_fab(&widgets::scroll(&stack), t("Add user"), "list-add-symbolic", move || create(&w, r.clone()));
    let (pg, _) = page(t("Users"), &body, true);
    // Back from a user's page: the name and the rights may have changed there, or the user was deleted.
    let first = std::cell::Cell::new(true);
    pg.connect_showing(move |_| {
        if !first.replace(false) {
            reload();
        }
    });
    win.push(&pg);
}

pub(super) fn list(win: &Window, users: Vec<UserDto>, _reload: Reload) -> gtk::Widget {
    let body = widgets::column();
    body.set_margin_bottom(96);
    let g = Group::new(None);
    let c = client().ok();
    for u in users {
        let pol = u.policy.clone().unwrap_or_default();
        let parts: Vec<String> = [
            pol.is_administrator.then(|| t("Administrator").to_string()),
            pol.is_disabled.then(|| t("Disabled").to_string()),
            pol.is_hidden.then(|| t("Hidden").to_string()),
            u.last_activity_date.as_deref().map(|d| f("Active {a0}", &[("a0", &fmt::date_time(Some(d)).unwrap_or_default())])),
        ]
        .into_iter()
        .flatten()
        .collect();
        let sub = if parts.is_empty() { t("Never signed in").to_string() } else { parts.join("  ·  ") };
        let name = u.name.clone().unwrap_or_default();
        let (w, id) = (win.clone(), u.id.clone());
        let r = widgets::nav_row(&name, Some(&sub), None, move || open_user(&w, &id));
        match (&u.primary_image_tag, &c) {
            (Some(tag), Some(c)) => r.add_prefix(&images::avatar(Some(&c.user_image_url(&u.id, Some(tag))), &name, 40)),
            _ => {
                let icon = if pol.is_disabled { "action-unavailable-symbolic" } else if pol.is_administrator { "emblem-system-symbolic" } else { "avatar-default-symbolic" };
                let i = gtk::Image::from_icon_name(icon);
                i.add_css_class("dim-label");
                r.add_prefix(&i);
            }
        }
        g.add(&r);
    }
    body.append(&g.root);
    body.upcast()
}

fn create(win: &Window, reload: Reload) {
    let d = adw::AlertDialog::new(Some(t("New user")), None);
    let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let name = gtk::Entry::builder().placeholder_text(t("Name")).build();
    crate::ui::hint::fits(&name);
    widgets::said_as(&name, t("Name"));
    let pw = gtk::PasswordEntry::builder().placeholder_text(t("Password (optional)")).show_peek_icon(true).build();
    crate::ui::hint::fits(&pw);
    widgets::said_as(&pw, t("Password (optional)"));
    b.append(&name);
    b.append(&pw);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Create"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_response_enabled("ok", false);
    d.set_close_response("cancel");
    {
        let d = d.clone();
        name.connect_changed(move |e| d.set_response_enabled("ok", !e.text().trim().is_empty()));
    }
    let w = win.clone();
    let (n2, p2) = (name.clone(), pw.clone());
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        let (n, p) = (n2.text().trim().to_string(), p2.text().to_string());
        let Ok(c) = client() else { return };
        let reload = reload.clone();
        run(&w, async move { c.create_user(&n, &p).await.map(|_| ()) }, Some(t("User created")), move || reload());
    });
    d.present(Some(win.widget()));
    name.grab_focus();
}

/// One user: profile, library access, permissions.
pub fn open_user(win: &Window, id: &str) {
    let id = id.to_string();
    let w = win.clone();
    let id2 = id.clone();
    let title = gtk::Label::new(None);
    let title2 = title.clone();
    let (stack, _reload) = loader(
        move || {
            let id = id2.clone();
            async move {
                let c = client()?;
                let (user, libs) = futures_util::join!(c.user_raw(&id), c.virtual_folders());
                Ok((user?, libs.unwrap_or_default()))
            }
        },
        move |(user, libs), reload| {
            title2.set_label(user.get("Name").and_then(|n| n.as_str()).unwrap_or(""));
            user_page(&w, &id, user, libs, reload)
        },
    );
    let (pg, _) = page(t("User"), &stack, false);
    // The page title follows the name.
    let pg2 = pg.clone();
    title.connect_label_notify(move |l| pg2.set_title(&l.label()));
    unsafe { pg.set_data("jellyctrl-title", title) };
    win.push(&pg);
}

pub(super) fn user_page(win: &Window, id: &str, user: Value, libs: Vec<VirtualFolderInfo>, reload: Reload) -> gtk::Widget {
    let body = widgets::column();
    let shown = user.get("Policy").cloned().unwrap_or(Value::Null);
    let policy = Rc::new(RefCell::new(shown.clone()));
    let original_name = user.get("Name").and_then(|n| n.as_str()).unwrap_or("").to_string();

    body.append(&section_title(t("Profile")));
    let g = Group::new(None);
    g.root.set_margin_top(0);
    let name = adw::EntryRow::builder().title(t("Name")).text(&original_name).build();
    crate::ui::hint::fits(&name);
    crate::ui::widgets::name_fits(&name);
    g.add(&name);
    body.append(&g.root);
    // (Under each other where they don't fit side by side: they made the page wider than the screen with large text.)
    let buttons = adw::WrapBox::builder().child_spacing(8).line_spacing(8).justify(adw::JustifyMode::Fill).justify_last_line(true).margin_start(16).margin_end(16).margin_top(14).build();
    let save = gtk::Button::builder().label(t("Save changes")).css_classes(["suggested-action", "pill"]).build();
    let set_pw = gtk::Button::builder().label(t("Set password")).css_classes(["pill"]).build();
    for b in [&save, &set_pw] {
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_wrap(true);
            l.set_justify(gtk::Justification::Center);
        }
        buttons.append(b);
    }
    body.append(&buttons);
    {
        let (w, id, shown, policy, name, reload, me) = (win.clone(), id.to_string(), shown.clone(), policy.clone(), name.clone(), reload.clone(), body.downgrade());
        save.connect_clicked(move |_| {
            if !me.upgrade().is_some_and(|b| numbers_right(&w, &b)) {
                return;
            }
            let Ok(c) = client() else { return };
            let new_name = name.text().to_string();
            let rename = new_name != original_name;
            let (id, shown, p, reload) = (id.clone(), shown.clone(), policy.borrow().clone(), reload.clone());
            run(
                &w,
                async move { c.save_user(&id, rename.then_some(new_name.as_str()), &shown, &p).await },
                Some(t("Saved")),
                move || reload(),
            );
        });
    }
    {
        let (w, id, name) = (win.clone(), id.to_string(), name.clone());
        set_pw.connect_clicked(move |_| set_password(&w, &id, &name.text()));
    }

    // Without the rights in the answer there is nothing to show or change (and nothing is saved).
    if shown.is_object() {
        rights(&body, &policy, libs);
    }

    let delete = gtk::Button::builder().label(t("Delete user")).css_classes(["flat", "error-text"]).halign(gtk::Align::Start).margin_start(10).margin_top(20).build();
    crate::ui::fit::button(&delete);
    {
        let (w, id, name, me) = (win.clone(), id.to_string(), name.clone(), body.downgrade());
        delete.connect_clicked(move |_| {
            let me = me.clone();
            let n = name.text().to_string();
            let title = if n.is_empty() { t("Delete user?").to_string() } else { f("Delete {a0}?", &[("a0", &n)]) };
            let (w2, id) = (w.clone(), id.clone());
            widgets::confirm(&w, &title, Some(t("Their watch history, favorites and settings are removed. This can't be undone.")), t("Delete"), true, move || {
                let Ok(c) = client() else { return };
                let (id, w3, me) = (id.clone(), w2.clone(), me.clone());
                run(&w2, async move { c.delete_user(&id).await }, None, move || {
                    // Close the user's page if it's still the one on screen.
                    if me.upgrade().is_some_and(|b| b.is_mapped()) {
                        w3.pop();
                    }
                });
            });
        });
    }
    body.append(&delete);
    body.upcast()
}

/// Library access and permissions: `policy` follows what is changed.
fn rights(body: &gtk::Box, policy: &Rc<RefCell<Value>>, libs: Vec<VirtualFolderInfo>) {
    // Library access.
    body.append(&section_title(t("Library access")));
    let all = policy.borrow().get("EnableAllFolders").and_then(|v| v.as_bool()).unwrap_or(true);
    let access = Group::new(None);
    access.root.set_margin_top(0);
    let folders = Group::new(None);
    folders.root.set_visible(!all);
    {
        let (policy, folders) = (policy.clone(), folders.clone());
        access.add(&widgets::switch_row(t("Access to all libraries"), None, None, all, move |on| {
            let p = with(&policy.borrow(), "EnableAllFolders", json!(on));
            policy.replace(p);
            folders.root.set_visible(!on);
        }));
    }
    body.append(&access.root);
    for lib in libs {
        let Some(lib_id) = lib.item_id.clone() else { continue };
        let enabled: Vec<String> = policy.borrow().get("EnabledFolders").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|e| e.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(lib.name.as_deref().unwrap_or(""))).activatable(true).build();
        let check = gtk::CheckButton::builder().active(enabled.contains(&lib_id)).valign(gtk::Align::Center).build();
        row.add_prefix(&check);
        row.set_activatable_widget(Some(&check));
        let policy = policy.clone();
        check.connect_toggled(move |c| {
            let mut list: Vec<String> = policy.borrow().get("EnabledFolders").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|e| e.as_str().map(str::to_string)).collect()).unwrap_or_default();
            list.retain(|x| *x != lib_id);
            if c.is_active() {
                list.push(lib_id.clone());
            }
            let p = with(&policy.borrow(), "EnabledFolders", json!(list));
            policy.replace(p);
        });
        folders.add(&row);
    }
    folders.root.set_margin_top(10);
    body.append(&folders.root);

    // Everything else in the policy (administrator, disabled, hidden, downloads, deletion, remote control…).
    body.append(&section_title(t("Permissions")));
    let editor = json_fields_editor(policy.clone(), &HIDDEN_POLICY, super::rights_also(), super::policy_names::policy_name, Rc::new(|| {}));
    if let Some(first) = editor.first_child() {
        first.set_margin_top(0);
    }
    body.append(&editor);
}

fn set_password(win: &Window, id: &str, name: &str) {
    let d = adw::AlertDialog::new(Some(t("Set password")), None);
    d.connect_map(|d| crate::ui::widgets::whole_buttons(d.upcast_ref()));
    let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let pw = gtk::PasswordEntry::builder().placeholder_text(t("New password")).show_peek_icon(true).build();
    crate::ui::hint::fits(&pw);
    widgets::said_as(&pw, t("New password"));
    let warn = widgets::text(&if name.is_empty() { t("With no password, anyone who can reach the server can sign in as this user.").to_string() } else { f("With no password, anyone who can reach the server can sign in as {a0}.", &[("a0", &name)]) }, &["error-text", "caption"]);
    b.append(&pw);
    b.append(&widgets::text(t("Empty: the password is removed."), &["dim-label", "caption"]));
    b.append(&warn);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Remove password"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Destructive);
    d.set_close_response("cancel");
    {
        let (d, warn) = (d.clone(), warn.clone());
        pw.connect_changed(move |e| {
            let empty = e.text().is_empty();
            warn.set_visible(empty);
            d.set_response_label("ok", if empty { t("Remove password") } else { t("Save") });
            d.set_response_appearance("ok", if empty { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested });
        });
    }
    let (w, id, pw2) = (win.clone(), id.to_string(), pw.clone());
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        let Ok(c) = client() else { return };
        let (id, p) = (id.clone(), pw2.text().to_string());
        let done = if p.is_empty() { t("Password removed") } else { t("Password updated") };
        run(&w, async move { c.admin_set_password(&id, &p).await }, Some(done), || {});
    });
    d.present(Some(win.widget()));
    pw.grab_focus();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_edits_keep_unknown_fields() {
        let p = json!({"IsAdministrator": false, "EnableAllFolders": true, "EnabledFolders": [], "AccessSchedules": [{"DayOfWeek": "Sunday"}], "FutureField": {"x": 1}});
        let p = with(&p, "EnableAllFolders", json!(false));
        let p = with(&p, "EnabledFolders", json!(["a"]));
        assert_eq!(p["FutureField"], json!({"x": 1}));
        assert_eq!(p["AccessSchedules"], json!([{"DayOfWeek": "Sunday"}]));
        assert_eq!(p["EnabledFolders"], json!(["a"]));
    }
}
