// SPDX-License-Identifier: GPL-3.0-only
//! Scheduled tasks, plugins and the plugin catalogue, logs and the log viewer, the activity log,
//! devices and API keys (AdminMiscScreens.kt).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use super::{Reload, client, loader, page, refresh_while_shown, run, section_title, with_fab};
use crate::api::admin::{ActivityLogEntry, AuthenticationInfo, DeviceInfo, LogFile, PackageInfo, PluginInfo, TaskInfo};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::fmt;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

// ---------------------------------------------------------------- scheduled tasks

pub fn open_tasks(win: &Window) {
    let w = win.clone();
    let (stack, reload) = loader(|| async { client()?.scheduled_tasks().await }, move |tasks, reload| tasks_list(&w, tasks, reload));
    let (pg, _) = page(t("Scheduled tasks"), &stack, false);
    refresh_while_shown(&stack, 3, reload);
    win.push(&pg);
}

pub(super) fn tasks_list(win: &Window, tasks: Vec<TaskInfo>, reload: Reload) -> gtk::Widget {
    let body = widgets::column();
    let mut grouped: BTreeMap<String, Vec<TaskInfo>> = BTreeMap::new();
    for task in tasks {
        grouped.entry(task.category.clone().unwrap_or_else(|| t("Other").into())).or_default().push(task);
    }
    for (cat, list) in grouped {
        body.append(&section_title(&cat));
        let g = Group::new(None);
        g.root.set_margin_top(0);
        for task in list {
            let running = task.state.as_deref() == Some("Running");
            let sub = if running {
                match task.current_progress_percentage {
                    Some(p) => f("Running {a0}%", &[("a0", &(p.round() as i64))]),
                    None => t("Running").into(),
                }
            } else {
                match &task.last_execution_result {
                    Some(r) => f("Last run {a0} · {a1}", &[("a0", &fmt::date_time(r.end_time_utc.as_deref()).unwrap_or_else(|| "?".into())), ("a1", &r.status.clone().unwrap_or_default())]),
                    None => t("Never run").into(),
                }
            };
            let row = widgets::row(task.name.as_deref().unwrap_or(""), Some(&sub), None);
            if running {
                let bar = widgets::progress(task.current_progress_percentage.unwrap_or(0.0) / 100.0, "accent");
                bar.set_size_request(60, -1);
                row.add_suffix(&bar);
            }
            let (w, id, r) = (win.clone(), task.id.clone(), reload.clone());
            row.add_suffix(&widgets::icon_button(if running { "media-playback-stop-symbolic" } else { "media-playback-start-symbolic" }, if running { t("Stop") } else { t("Run now") }, move |_| {
                let Ok(c) = client() else { return };
                let (id, r) = (id.clone(), r.clone());
                run(&w, async move { if running { c.stop_task(&id).await } else { c.start_task(&id).await } }, None, move || r());
            }));
            g.add(&row);
        }
        body.append(&g.root);
    }
    body.upcast()
}

// ---------------------------------------------------------------- plugins

pub fn open_plugins(win: &Window) {
    let w = win.clone();
    let (stack, _reload) = loader(|| async { client()?.plugins().await }, move |plugins, reload| plugins_list(&w, plugins, reload));
    let w = win.clone();
    let body = with_fab(&widgets::scroll(&stack), t("Get plugins"), "system-software-install-symbolic", move || open_catalog(&w));
    let (pg, _) = page(t("Plugins"), &body, true);
    win.push(&pg);
}

pub(super) fn plugins_list(win: &Window, plugins: Vec<PluginInfo>, reload: Reload) -> gtk::Widget {
    let body = widgets::column();
    body.set_margin_bottom(96);
    let g = Group::new(None);
    for p in plugins {
        let active = p.status.as_deref() == Some("Active");
        let mut sub = p.description.clone().filter(|d| !d.trim().is_empty()).unwrap_or_default();
        let bad = !matches!(p.status.as_deref(), Some("Active") | Some("Disabled"));
        if bad {
            if !sub.is_empty() {
                sub.push('\n');
            }
            sub.push_str(p.status.as_deref().unwrap_or(""));
        }
        let row = widgets::row(&format!("{}  {}", p.name.as_deref().unwrap_or(""), p.version), Some(&sub), None);
        row.set_subtitle_lines(3);
        let sw = gtk::Switch::builder().active(active).valign(gtk::Align::Center).build();
        {
            let (w, p, r) = (win.clone(), p.clone(), reload.clone());
            sw.connect_state_set(move |_, on| {
                if let Ok(c) = client() {
                    let (p, r) = (p.clone(), r.clone());
                    let done = if on { t("Enabled - restart the server to apply") } else { t("Disabled - restart the server to apply") };
                    run(&w, async move { if on { c.enable_plugin(&p).await } else { c.disable_plugin(&p).await } }, Some(done), move || r());
                }
                glib::Propagation::Proceed
            });
        }
        row.add_suffix(&sw);
        if p.can_uninstall {
            let (w, p, r) = (win.clone(), p.clone(), reload.clone());
            row.add_suffix(&widgets::icon_button("user-trash-symbolic", t("Uninstall"), move |_| {
                let (w2, p, r) = (w.clone(), p.clone(), r.clone());
                widgets::confirm(&w, &f("Uninstall {a0}?", &[("a0", &p.name.clone().unwrap_or_default())]), Some(t("The server needs a restart afterwards.")), t("Uninstall"), true, move || {
                    let Ok(c) = client() else { return };
                    let (p, r) = (p.clone(), r.clone());
                    run(&w2, async move { c.uninstall_plugin(&p).await }, Some(t("Uninstalled - restart the server to finish")), move || r());
                });
            }));
        }
        if bad {
            row.add_css_class("plugin-problem");
        }
        g.add(&row);
    }
    body.append(&g.root);
    body.upcast()
}

pub fn open_catalog(win: &Window) {
    let w = win.clone();
    let (stack, _) = loader(
        || async {
            let c = client()?;
            let installed: HashSet<String> = c.plugins().await?.into_iter().map(|p| p.id.replace('-', "").to_lowercase()).collect();
            let mut pkgs = c.packages().await?;
            pkgs.sort_by_key(|p| p.name.to_lowercase());
            Ok((pkgs, installed))
        },
        move |(pkgs, installed), _| catalog(&w, pkgs, installed),
    );
    let (pg, _) = page(t("Plugin catalog"), &stack, true);
    win.push(&pg);
}

pub(super) fn catalog(win: &Window, pkgs: Vec<PackageInfo>, installed: HashSet<String>) -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let search = gtk::SearchEntry::builder().placeholder_text(t("Search")).margin_start(16).margin_end(16).margin_top(12).margin_bottom(8).build();
    crate::ui::hint::fits(&search);
    crate::ui::widgets::said_as(&search, t("Search"));
    col.append(&search);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list", "group-body"]).valign(gtk::Align::Start).margin_bottom(24).build();
    let mut rows = vec![];
    for p in pkgs {
        let is_installed = installed.contains(&p.guid.replace('-', "").to_lowercase());
        let sub: Vec<String> = [p.category.clone(), p.overview.clone().or(p.description.clone())].into_iter().flatten().filter(|s| !s.is_empty()).collect();
        let (w, p2) = (win.clone(), p.clone());
        let row = widgets::button_row(&p.name, Some(&sub.join(" · ")), None, move || package_details(&w, &p2));
        row.set_subtitle_lines(2);
        if is_installed {
            row.add_suffix(&gtk::Label::builder().label(t("Installed")).css_classes(["caption", "accent-text"]).build());
        }
        list.append(&row);
        rows.push((row, format!("{} {}", p.name.to_lowercase(), p.category.clone().unwrap_or_default().to_lowercase())));
    }
    search.connect_search_changed(move |e| {
        let q = e.text().to_lowercase();
        for (r, hay) in &rows {
            r.set_visible(q.is_empty() || hay.contains(q.as_str()));
        }
    });
    col.append(&widgets::scroll(&list));
    col.upcast()
}

fn package_details(win: &Window, p: &PackageInfo) {
    let latest = p.versions.first().cloned();
    let mut text = vec![];
    if let Some(d) = &p.description {
        text.push(d.clone());
    }
    text.push(f("Latest: {a0}  ·  for Jellyfin {a1}", &[("a0", &latest.as_ref().map(|v| v.version.clone()).unwrap_or_else(|| "?".into())), ("a1", &latest.as_ref().and_then(|v| v.target_abi.clone()).unwrap_or_else(|| "?".into()))]));
    if let Some(o) = &p.owner {
        text.push(f("By {a0}", &[("a0", o)]));
    }
    if let Some(cl) = latest.as_ref().and_then(|v| v.changelog.clone()).filter(|c| !c.trim().is_empty()) {
        text.push(cl);
    }
    let d = adw::AlertDialog::new(Some(&p.name), Some(&text.join("\n\n")));
    let warn = widgets::text(t("Plugins run on the server with full access to it and to your media. Only install plugins from repositories you trust."), &["warning-text", "caption"]);
    d.set_extra_child(Some(&warn));
    d.add_responses(&[("close", t("Close")), ("install", t("Install"))]);
    d.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    d.set_response_enabled("install", latest.is_some());
    d.set_close_response("close");
    let (w, p) = (win.clone(), p.clone());
    d.connect_response(None, move |_, r| {
        if r != "install" {
            return;
        }
        let (Ok(c), Some(v)) = (client(), latest.clone()) else { return };
        let p = p.clone();
        let msg = f("Installing {a0} - restart the server when it finishes", &[("a0", &p.name)]);
        run(&w, async move { c.install_package(&p, &v.version).await }, Some(&msg), || {});
    });
    d.present(Some(win.widget()));
}

// ---------------------------------------------------------------- logs & activity

pub fn open_logs(win: &Window) {
    let w = win.clone();
    let (stack, _) = loader(
        || async {
            let mut logs = client()?.server_logs().await?;
            logs.sort_by(|a, b| b.date_modified.cmp(&a.date_modified));
            Ok(logs)
        },
        move |logs: Vec<LogFile>, _| {
            let body = widgets::column();
            let g = Group::new(None);
            for l in logs {
                let (w, n) = (w.clone(), l.name.clone());
                g.add(&widgets::nav_row(&l.name, Some(&format!("{}  ·  {}", fmt::date_time(l.date_modified.as_deref()).unwrap_or_default(), fmt::bytes(l.size))), None, move || open_log(&w, &n)));
            }
            body.append(&g.root);
            body.upcast()
        },
    );
    let (pg, _) = page(t("Logs"), &stack, false);
    win.push(&pg);
}

/// The last 3000 lines of a server log, with tokens and passwords masked.
pub fn open_log(win: &Window, name: &str) {
    let lines: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec![]));
    let n = name.to_string();
    let l2 = lines.clone();
    let (stack, _) = loader(
        move || {
            let n = n.clone();
            async move {
                let text = client()?.server_log(&n).await?;
                let all: Vec<&str> = text.lines().collect();
                let start = all.len().saturating_sub(3000);
                Ok(all[start..].iter().map(|l| crate::api::redact(l)).collect::<Vec<String>>())
            }
        },
        move |ls, _| {
            l2.replace(ls);
            log_view(&l2)
        },
    );
    let (pg, header) = page(name, &stack, true);
    let w = win.clone();
    header.pack_end(&widgets::icon_button("edit-copy-symbolic", t("Copy"), move |_| {
        let text = lines.borrow().join("\n");
        w.widget().clipboard().set_text(&text);
    }));
    win.push(&pg);
}

pub(super) fn log_view(lines: &Rc<RefCell<Vec<String>>>) -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let filter = gtk::SearchEntry::builder().placeholder_text(t("Filter")).margin_start(16).margin_end(16).margin_top(8).margin_bottom(8).build();
    crate::ui::hint::fits(&filter);
    crate::ui::widgets::said_as(&filter, t("Filter"));
    col.append(&filter);
    col.append(&gtk::Label::builder().label(t("For example ERR, WRN or a file name")).wrap(true).xalign(0.0).css_classes(["dim-label", "caption"]).margin_start(28).margin_end(28).margin_bottom(8).build());
    let view = gtk::TextView::builder().editable(false).cursor_visible(false).monospace(true).wrap_mode(gtk::WrapMode::None).left_margin(8).right_margin(8).css_classes(["log-view"]).build();
    let buf = view.buffer();
    // Errors in the error colour, warnings in the warning colour (the Ctrl palette's).
    let dark = adw::StyleManager::default().is_dark();
    buf.create_tag(Some("log-error"), &[("foreground", &(if dark { "#FB7185" } else { "#D12B4A" }))]);
    buf.create_tag(Some("log-warn"), &[("foreground", &(if dark { "#F2C38B" } else { "#9A5B00" }))]);
    let sc = gtk::ScrolledWindow::builder().vexpand(true).child(&view).build();
    col.append(&sc);
    let fill = {
        let (lines, buf, view) = (lines.clone(), buf.clone(), view.clone());
        Rc::new(move |q: &str| {
            buf.set_text("");
            let q = q.to_lowercase();
            let mut it = buf.end_iter();
            for l in lines.borrow().iter().filter(|l| q.is_empty() || l.to_lowercase().contains(&q)) {
                let tag = if l.contains("[ERR]") || l.contains("[FTL]") { Some("log-error") } else if l.contains("[WRN]") { Some("log-warn") } else { None };
                match tag {
                    Some(tg) => buf.insert_with_tags_by_name(&mut it, &format!("{l}\n"), &[tg]),
                    None => buf.insert(&mut it, &format!("{l}\n")),
                }
            }
            // Newest lines are at the bottom: start there.
            let v = view.clone();
            glib::idle_add_local_once(move || {
                let mut end = v.buffer().end_iter();
                v.scroll_to_iter(&mut end, 0.0, false, 0.0, 1.0);
            });
        })
    };
    {
        let f = fill.clone();
        filter.connect_search_changed(move |e| f(&e.text()));
    }
    fill("");
    col.upcast()
}

pub fn open_activity(win: &Window) {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list", "group-body"]).margin_top(14).margin_bottom(24).build();
    let empty = widgets::empty("dialog-information-symbolic", t("No activity yet"), None);
    empty.set_visible(false);
    let spinner = widgets::loading();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&list);
    col.append(&empty);
    col.append(&spinner);
    let sc = widgets::scroll(&col);
    let loaded = Rc::new(Cell::new(0i32));
    let total = Rc::new(Cell::new(-1i32));
    let busy = Rc::new(Cell::new(false));
    let w = win.clone();
    let load_more: Rc<dyn Fn()> = {
        let (list, empty, spinner, loaded, total, busy) = (list.clone(), empty.clone(), spinner.clone(), loaded.clone(), total.clone(), busy.clone());
        Rc::new(move || {
            if busy.get() || (total.get() >= 0 && loaded.get() >= total.get()) {
                return;
            }
            busy.set(true);
            spinner.set_visible(true);
            let start = loaded.get();
            let (list, empty, spinner, loaded, total, busy, w) = (list.clone(), empty.clone(), spinner.clone(), loaded.clone(), total.clone(), busy.clone(), w.clone());
            rt::spawn_local(async move {
                let r = rt::run(async move { client()?.activity_log(start, 100).await }).await;
                busy.set(false);
                spinner.set_visible(false);
                match r {
                    Ok(page) => {
                        total.set(page.total_record_count);
                        loaded.set(start + page.items.len() as i32);
                        if page.items.is_empty() {
                            total.set(loaded.get());
                        }
                        for a in page.items {
                            list.append(&activity_row(&a));
                        }
                        empty.set_visible(loaded.get() == 0);
                        list.set_visible(loaded.get() > 0);
                    }
                    Err(e) => w.toast(&crate::ui::util::humanize(&e)),
                }
            });
        })
    };
    {
        let lm = load_more.clone();
        sc.connect_edge_reached(move |_, pos| {
            if pos == gtk::PositionType::Bottom {
                lm();
            }
        });
    }
    load_more();
    let (pg, header) = page(t("Activity"), &sc, true);
    {
        let (list, loaded, total, lm) = (list.clone(), loaded.clone(), total.clone(), load_more.clone());
        header.pack_end(&widgets::icon_button("view-refresh-symbolic", t("Retry"), move |_| {
            list.remove_all();
            loaded.set(0);
            total.set(-1);
            lm();
        }));
    }
    win.push(&pg);
}

pub(super) fn activity_row(a: &ActivityLogEntry) -> adw::ActionRow {
    let sub: Vec<String> = [a.short_overview.clone().or(a.overview.clone()), fmt::date_time(a.date.as_deref())].into_iter().flatten().filter(|s| !s.is_empty()).collect();
    let row = widgets::row(a.name.as_deref().unwrap_or(""), Some(&sub.join("\n")), None);
    widgets::at_most_12(&row);
    let (icon, css) = match a.severity.as_deref() {
        Some("Error") | Some("Critical") => ("dialog-error-symbolic", "error-text"),
        Some("Warning") | Some("Warn") => ("dialog-warning-symbolic", "warning-text"),
        _ => ("dialog-information-symbolic", "dim-label"),
    };
    let i = gtk::Image::from_icon_name(icon);
    i.add_css_class(css);
    row.add_prefix(&i);
    row
}

// ---------------------------------------------------------------- devices & API keys

pub fn open_devices(win: &Window) {
    let w = win.clone();
    let (stack, _) = loader(
        || async {
            let c = client()?;
            let mut d = c.devices().await?;
            d.sort_by(|a, b| b.date_last_activity.cmp(&a.date_last_activity));
            Ok((d, c.device_id.clone()))
        },
        move |(devices, me), reload| devices_list(&w, devices, me, reload),
    );
    let (pg, _) = page(t("Devices"), &stack, false);
    win.push(&pg);
}

pub(super) fn devices_list(win: &Window, devices: Vec<DeviceInfo>, me: String, reload: Reload) -> gtk::Widget {
    let body = widgets::column();
    let g = Group::new(None);
    for d in devices {
        let is_this = d.id.as_deref() == Some(me.as_str());
        let name = d.custom_name.clone().or(d.name.clone()).unwrap_or_default();
        let title = if is_this { format!("{name}{}", t("  (this app)")) } else { name.clone() };
        let sub: Vec<String> = [Some(format!("{} {}", d.app_name.clone().unwrap_or_default(), d.app_version.clone().unwrap_or_default()).trim().to_string()), d.last_user_name.clone(), fmt::date_time(d.date_last_activity.as_deref())]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect();
        let row = widgets::row(&title, Some(&sub.join("  ·  ")), None);
        if let (false, Some(id)) = (is_this, d.id.clone()) {
            let (w, r, user) = (win.clone(), reload.clone(), d.last_user_name.clone());
            row.add_suffix(&widgets::icon_button("user-trash-symbolic", t("Sign out device"), move |_| {
                let body = match &user {
                    Some(u) => f("The device's session is ended and {a0} will need to sign in again on it.", &[("a0", u)]),
                    None => t("The device's session is ended and its user will need to sign in again on it.").into(),
                };
                let (w2, id, r) = (w.clone(), id.clone(), r.clone());
                widgets::confirm(&w, &f("Sign out {a0}?", &[("a0", &name)]), Some(&body), t("Sign out"), true, move || {
                    let Ok(c) = client() else { return };
                    let (id, r) = (id.clone(), r.clone());
                    run(&w2, async move { c.delete_device(&id).await }, Some(t("Device signed out")), move || r());
                });
            }));
        }
        g.add(&row);
    }
    body.append(&g.root);
    body.upcast()
}

pub fn open_keys(win: &Window) {
    let w = win.clone();
    let (stack, reload) = loader(|| async { client()?.api_keys().await }, move |keys, reload| keys_list(&w, keys, reload));
    let (w, r) = (win.clone(), reload.clone());
    let body = with_fab(&widgets::scroll(&stack), t("New key"), "list-add-symbolic", move || {
        let (w2, r) = (w.clone(), r.clone());
        widgets::prompt(&w, t("New API key"), None, "", t("App name"), t("Create"), gtk::InputPurpose::FreeForm, move |app| {
            let app = app.trim().to_string();
            if app.is_empty() {
                return;
            }
            let Ok(c) = client() else { return };
            let r = r.clone();
            run(&w2, async move { c.create_api_key(&app).await }, Some(t("Key created")), move || r());
        });
    });
    let (pg, _) = page(t("API keys"), &body, true);
    win.push(&pg);
}

pub(super) fn keys_list(win: &Window, keys: Vec<AuthenticationInfo>, reload: Reload) -> gtk::Widget {
    if keys.is_empty() {
        return widgets::empty("dialog-information-symbolic", t("No API keys"), Some(t("Keys let other apps and scripts use this server."))).upcast();
    }
    let body = widgets::column();
    body.set_margin_bottom(96);
    let g = Group::new(None);
    for k in keys {
        let token = k.access_token.clone();
        let short: String = token.chars().take(8).collect();
        let row = widgets::row(k.app_name.as_deref().unwrap_or(t("Key")), Some(&format!("{short}…  ·  {}", fmt::date_time(k.date_created.as_deref()).unwrap_or_default())), None);
        {
            let (w, token) = (win.clone(), token.clone());
            row.add_suffix(&widgets::icon_button("edit-copy-symbolic", t("Copy key"), move |_| widgets::copy(&w, &token)));
        }
        {
            let (w, r, app) = (win.clone(), reload.clone(), k.app_name.clone());
            row.add_suffix(&widgets::icon_button("user-trash-symbolic", t("Revoke"), move |_| {
                let title = app.as_deref().map(|a| f("Revoke {a0}?", &[("a0", &a)])).unwrap_or_else(|| t("Revoke this key?").into());
                let (w2, token, r) = (w.clone(), token.clone(), r.clone());
                widgets::confirm(&w, &title, Some(t("Any app or script using this key will stop working immediately. This can't be undone.")), t("Revoke"), true, move || {
                    let Ok(c) = client() else { return };
                    let (tk, r) = (token.clone(), r.clone());
                    run(&w2, async move { c.revoke_api_key(&tk).await }, Some(t("Key revoked")), move || r());
                });
            }));
        }
        g.add(&row);
    }
    body.append(&g.root);
    body.upcast()
}
