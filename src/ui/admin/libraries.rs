// SPDX-License-Identifier: GPL-3.0-only
//! Libraries (AdminLibrariesScreen.kt): every library with its folders and scan progress; scan,
//! add a folder, rename, remove; Add library with a browser for the server's folders.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use super::{Reload, client, loader, page, run, with_fab};
use crate::api::admin::{FileSystemEntry, VirtualFolderInfo};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::util::humanize;
use crate::ui::widgets;
use crate::ui::window::Window;

/// Content types a library can have (COLLECTION_TYPES); "mixed" is sent as no type.
fn collection_types() -> Vec<(&'static str, &'static str)> {
    vec![
        ("movies", t("Movies")),
        ("tvshows", t("Shows")),
        ("music", t("Music")),
        ("musicvideos", t("Music videos")),
        ("homevideos", t("Home videos & photos")),
        ("boxsets", t("Collections")),
        ("books", t("Books")),
        ("mixed", t("Mixed movies & shows")),
    ]
}

pub fn open(win: &Window) {
    let w = win.clone();
    let (stack, reload) = loader(|| async { client()?.virtual_folders().await }, move |libs, reload| list(&w, libs, reload));
    let (w, r) = (win.clone(), reload.clone());
    let body = with_fab(&widgets::scroll(&stack), t("Add library"), "list-add-symbolic", move || add_library(&w, r.clone()));
    let (pg, header) = page(t("Libraries"), &body, true);
    let (w, r) = (win.clone(), reload.clone());
    header.pack_end(&widgets::icon_button("view-refresh-symbolic", t("Scan all"), move |_| {
        let Ok(c) = client() else { return };
        let r = r.clone();
        run(&w, async move { c.scan_all_libraries().await }, Some(t("Scan started")), move || r());
    }));
    win.push(&pg);
}

#[derive(Clone, PartialEq)]
enum LibAction {
    Scan,
    AddFolder,
    Rename,
    Remove,
}

pub(super) fn list(win: &Window, libs: Vec<VirtualFolderInfo>, reload: Reload) -> gtk::Widget {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_start(16);
    body.set_margin_end(16);
    body.set_margin_top(16);
    body.set_margin_bottom(96);
    // While a library scans, look again every 3 s so its progress moves.
    if libs.iter().any(|l| l.refresh_status.as_deref() == Some("Active")) {
        let (r, weak) = (reload.clone(), body.downgrade());
        glib::timeout_add_seconds_local_once(3, move || {
            if weak.upgrade().is_some_and(|b| b.is_mapped()) {
                r();
            }
        });
    }
    for lib in libs {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.add_css_class("ctrl-card");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let icon = gtk::Image::from_icon_name("drive-harddisk-symbolic");
        icon.add_css_class("accent-text");
        top.append(&icon);
        let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
        names.set_hexpand(true);
        let name = lib.name.clone().unwrap_or_default();
        names.append(&gtk::Label::builder().label(&name).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build());
        let kind = collection_types().into_iter().find(|(k, _)| Some(*k) == lib.collection_type.as_deref()).map(|(_, l)| l.to_string()).or(lib.collection_type.clone()).unwrap_or_else(|| t("Mixed").into());
        names.append(&gtk::Label::builder().label(&kind).xalign(0.0).css_classes(["caption", "dim-label"]).build());
        top.append(&names);
        {
            let (w, lib, reload) = (win.clone(), lib.clone(), reload.clone());
            top.append(&widgets::icon_button("view-more-symbolic", t("More"), move |_| {
                let options = vec![(LibAction::Scan, t("Scan this library").to_string()), (LibAction::AddFolder, t("Add folder").to_string()), (LibAction::Rename, t("Rename").to_string()), (LibAction::Remove, t("Remove library").to_string())];
                let (w2, lib, reload) = (w.clone(), lib.clone(), reload.clone());
                let title = lib.name.clone().unwrap_or_default();
                widgets::choose(&w, &title, None, options, None, move |a| library_action(&w2, &lib, a, reload.clone()));
            }));
        }
        card.append(&top);
        if lib.refresh_status.as_deref() == Some("Active") {
            card.append(&widgets::progress(lib.refresh_progress.unwrap_or(0.0) / 100.0, "accent"));
        }
        let many = lib.locations.len() > 1;
        for path in &lib.locations {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let fi = gtk::Image::from_icon_name("folder-symbolic");
            fi.add_css_class("dim-label");
            row.append(&fi);
            row.append(&gtk::Label::builder().label(path).xalign(0.0).hexpand(true).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption", "mono"]).build());
            if many {
                let (w, lib_name, path, reload) = (win.clone(), name.clone(), path.clone(), reload.clone());
                row.append(&widgets::icon_button("user-trash-symbolic", t("Remove folder"), move |_| {
                    let (w2, lib_name, path, reload) = (w.clone(), lib_name.clone(), path.clone(), reload.clone());
                    let body = f("{a0} will no longer be part of {a1}, and its items will drop out of the library. The files on disk are not touched.", &[("a0", &path), ("a1", &lib_name)]);
                    widgets::confirm(&w, t("Remove folder?"), Some(&body), t("Remove"), true, move || {
                        let Ok(c) = client() else { return };
                        let (n, p, r) = (lib_name.clone(), path.clone(), reload.clone());
                        run(&w2, async move { c.remove_library_path(&n, &p).await }, Some(t("Folder removed")), move || r());
                    });
                }));
            }
            card.append(&row);
        }
        body.append(&card);
    }
    body.upcast()
}

fn library_action(win: &Window, lib: &VirtualFolderInfo, action: LibAction, reload: Reload) {
    let name = lib.name.clone().unwrap_or_default();
    let Ok(c) = client() else { return };
    match action {
        LibAction::Scan => {
            if let Some(id) = lib.item_id.clone() {
                run(win, async move { c.refresh_item(&id, false).await }, Some(t("Scan started")), move || reload());
            }
        }
        LibAction::AddFolder => {
            let w = win.clone();
            folder_picker(win, move |path| {
                let (c, n, r) = (c.clone(), name.clone(), reload.clone());
                run(&w, async move { c.add_library_path(&n, &path).await }, Some(t("Folder added")), move || r());
            });
        }
        LibAction::Rename => {
            let w = win.clone();
            let initial = name.clone();
            widgets::prompt(win, t("Rename library"), None, &initial, t("Name"), t("Rename"), gtk::InputPurpose::FreeForm, move |new_name| {
                let new_name = new_name.trim().to_string();
                if new_name.is_empty() {
                    return;
                }
                let (c, n, r) = (c.clone(), name.clone(), reload.clone());
                run(&w, async move { c.rename_virtual_folder(&n, &new_name).await }, Some(t("Renamed")), move || r());
            });
        }
        LibAction::Remove => {
            let w = win.clone();
            widgets::confirm(win, &f("Remove {a0}?", &[("a0", &name)]), Some(t("The library is removed from Jellyfin along with its watch history. Your media files on disk are not touched.")), t("Remove"), true, move || {
                let (c, n, r) = (c.clone(), name.clone(), reload.clone());
                run(&w, async move { c.remove_virtual_folder(&n).await }, Some(t("Library removed")), move || r());
            });
        }
    }
}

/// Add library: content type, display name and a folder on the server.
fn add_library(win: &Window, reload: Reload) {
    let d = adw::Dialog::builder().title(t("Add library")).content_width(420).build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_bottom(18);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let kind = Rc::new(RefCell::new("movies".to_string()));
    let path: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let name = adw::EntryRow::builder().title(t("Display name")).build();
    crate::ui::hint::fits(&name);
    crate::ui::widgets::name_fits(&name);
    let k2 = kind.clone();
    let types: Vec<(String, String)> = collection_types().into_iter().map(|(k, l)| (k.to_string(), l.to_string())).collect();
    list.append(&widgets::choice_row(win, t("Content type"), None, types, "movies".to_string(), move |k| {
        k2.replace(k);
    }));
    list.append(&name);
    let folder = widgets::nav_row(t("Choose a folder on the server"), None, Some("folder-symbolic"), || {});
    list.append(&folder);
    body.append(&list);
    let add = gtk::Button::builder().label(t("Add")).css_classes(["suggested-action", "pill"]).halign(gtk::Align::End).sensitive(false).build();
    body.append(&add);
    let update = {
        let (add, name, path) = (add.clone(), name.clone(), path.clone());
        Rc::new(move || add.set_sensitive(!name.text().trim().is_empty() && path.borrow().is_some()))
    };
    {
        let u = update.clone();
        name.connect_changed(move |_| u());
    }
    {
        let (w, path, name, u, folder) = (win.clone(), path.clone(), name.clone(), update.clone(), folder.clone());
        folder.clone().connect_activated(move |_| {
            let (path, name, u, folder) = (path.clone(), name.clone(), u.clone(), folder.clone());
            folder_picker(&w, move |picked| {
                if name.text().trim().is_empty() {
                    let last = picked.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("").to_string();
                    name.set_text(&last);
                }
                folder.set_title(&glib::markup_escape_text(&picked));
                path.replace(Some(picked));
                u();
            });
        });
    }
    {
        let (w, d2) = (win.clone(), d.clone());
        add.connect_clicked(move |_| {
            let Some(p) = path.borrow().clone() else { return };
            let Ok(c) = client() else { return };
            let n = name.text().trim().to_string();
            let k = kind.borrow().clone();
            let r = reload.clone();
            d2.close();
            run(&w, async move { c.add_virtual_folder(&n, if k == "mixed" { None } else { Some(&k) }, &[p]).await }, Some(t("Library added - scanning")), move || r());
        });
    }
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&widgets::sheet_bar(&d.title()));
    // (It scrolls: on its side the last rows and the button were out of reach.)
    tv.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).child(&body).build()));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

/// Browses the server's file system (not the phone's) to pick a media folder (FolderPickerDialog).
pub fn folder_picker(win: &Window, on_pick: impl Fn(String) + 'static) {
    let d = adw::Dialog::builder().title(t("Server folder")).content_width(440).content_height(600).build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_bottom(14);
    let top = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let typed = adw::EntryRow::builder().title(t("Path")).show_apply_button(false).build();
    crate::ui::hint::fits(&typed);
    crate::ui::widgets::name_fits(&typed);
    let go = gtk::Button::builder().label(t("Go")).css_classes(["flat"]).valign(gtk::Align::Center).build();
    typed.add_suffix(&go);
    top.append(&typed);
    body.append(&top);
    let spinner = adw::Spinner::builder().visible(false).halign(gtk::Align::Center).build();
    body.append(&spinner);
    let error = gtk::Label::builder().wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).css_classes(["error-text"]).visible(false).build();
    body.append(&error);
    let entries = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&entries).build();
    body.append(&sc);
    let use_it = gtk::Button::builder().label(t("Use this folder")).css_classes(["suggested-action", "pill"]).sensitive(false).build();
    crate::ui::fit::button(&use_it);
    body.append(&use_it);
    let current: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    type Nav = Rc<RefCell<Option<Rc<dyn Fn(Option<String>)>>>>;
    let nav: Nav = Rc::new(RefCell::new(None));
    let navigate: Rc<dyn Fn(Option<String>)> = {
        let (typed, spinner, error, entries, use_it, current, nav) = (typed.clone(), spinner.clone(), error.clone(), entries.clone(), use_it.clone(), current.clone(), nav.clone());
        Rc::new(move |path: Option<String>| {
            spinner.set_visible(true);
            error.set_visible(false);
            let (typed, spinner, error, entries, use_it, current, nav) = (typed.clone(), spinner.clone(), error.clone(), entries.clone(), use_it.clone(), current.clone(), nav.clone());
            rt::spawn_local(async move {
                let p2 = path.clone();
                let r: anyhow::Result<Vec<FileSystemEntry>> = rt::run(async move {
                    let c = client()?;
                    match p2 {
                        Some(p) => c.directory_contents(&p).await,
                        None => c.drives().await,
                    }
                })
                .await;
                spinner.set_visible(false);
                match r {
                    Ok(list) => {
                        current.replace(path.clone());
                        typed.set_text(path.as_deref().unwrap_or(""));
                        use_it.set_sensitive(path.is_some());
                        entries.remove_all();
                        let go = nav.borrow().clone();
                        let Some(go) = go else { return };
                        if let Some(p) = path.clone() {
                            let go2 = go.clone();
                            entries.append(&widgets::button_row("..", None, Some("go-previous-symbolic"), move || {
                                // The server works out the parent (paths may be Windows or Unix style).
                                let (go2, p) = (go2.clone(), p.clone());
                                rt::spawn_local(async move {
                                    let parent = rt::run(async move { client().ok()?.parent_path(&p).await }).await;
                                    go2(parent);
                                });
                            }));
                        }
                        for e in list {
                            let go = go.clone();
                            let target = e.path.clone();
                            entries.append(&widgets::button_row(e.name.as_deref().unwrap_or(&e.path), None, Some("folder-symbolic"), move || go(Some(target.clone()))));
                        }
                    }
                    Err(e) => {
                        error.set_label(&humanize(&e));
                        error.set_visible(true);
                    }
                }
            });
        })
    };
    nav.replace(Some(navigate.clone()));
    {
        let (n, typed) = (navigate.clone(), typed.clone());
        go.connect_clicked(move |_| {
            let p = typed.text().trim().to_string();
            n(if p.is_empty() { None } else { Some(p) });
        });
    }
    {
        let n = navigate.clone();
        typed.connect_entry_activated(move |e| {
            let p = e.text().trim().to_string();
            n(if p.is_empty() { None } else { Some(p) });
        });
    }
    {
        let d2 = d.clone();
        use_it.connect_clicked(move |_| {
            if let Some(p) = current.borrow().clone() {
                d2.close();
                on_pick(p);
            }
        });
    }
    // The dialog owns the navigation closure; drop the cycle when it closes.
    {
        let nav = nav.clone();
        d.connect_closed(move |_| {
            nav.replace(None);
        });
    }
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&widgets::sheet_bar(&d.title()));
    tv.set_content(Some(&body));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
    navigate(None);
}

/// Test target: the folder browser on its own (errors on a server you're not admin of).
#[cfg(feature = "testhooks")]
pub fn open_folder_picker_test(win: &Window) {
    let w = win.clone();
    folder_picker(win, move |p| w.toast(&p));
}
