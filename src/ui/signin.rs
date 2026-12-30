// SPDX-License-Identifier: GPL-3.0-only
//! Adding a server and signing in (ServerSetupFlow.kt, ServerSetupViewModel.kt): servers found on
//! your network, an address typed in (https first; plain HTTP only after a clear warning), the
//! server's users, password sign-in or Quick Connect with a code.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use crate::api::models::{PublicSystemInfo, UserDto};
use crate::data::{accounts, discovery};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::util::humanize;
use crate::ui::widgets;
use crate::ui::window::Window;

/// The sign-in flow. `adding`: another account from the Accounts screen (a pushed page you can
/// leave); otherwise the first screen of the app.
pub fn page(win: &Window, adding: bool) -> adw::NavigationPage {
    let (page, _) = widgets::page("", &server_step(win, adding));
    page.set_tag(Some("signin"));
    page.set_title("JellyCtrl");
    page.set_can_pop(adding);
    page
}

/// Opens the flow on top (Accounts › Add account).
pub fn open_add(win: &Window) {
    win.push(&page(win, true));
}

fn heading(title: &str, body: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
    b.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["tab-title", "flush"]).build());
    b.append(&widgets::text(body, &["dim-label"]));
    b
}

fn server_step(win: &Window, adding: bool) -> gtk::Widget {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_top(12);
    body.set_margin_bottom(24);
    // An account is there, and only its sign-in is gone: said so, with its address filled in.
    let gone = if adding { None } else { accounts::gone() };
    let about = match &gone {
        Some(a) => f("Your sign-in to {server} isn't in this phone's keyring any more. Sign in again.", &[("server", &a.server_url.split_once("://").map_or(a.server_url.as_str(), |(_, h)| h))]),
        None => t("Enter the address of your Jellyfin server, the same one you'd type in a browser.").to_string(),
    };
    body.append(&heading("JellyCtrl", &about));
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let address = adw::EntryRow::builder().title(t("Server address")).input_purpose(gtk::InputPurpose::Url).build();
    crate::ui::hint::fits(&address);
    crate::ui::widgets::name_fits(&address);
    list.append(&address);
    body.append(&list);
    let error = gtk::Label::builder().wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).css_classes(["error-text"]).visible(false).build();
    body.append(&error);
    let go = widgets::cta(t("Continue"), None, |_| {});
    go.set_sensitive(false);
    body.append(&go);
    let spinner = adw::Spinner::builder().visible(false).halign(gtk::Align::Center).build();
    body.append(&spinner);

    // Servers on this network.
    let nearby_head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    nearby_head.set_margin_top(14);
    let nl = widgets::label(t("On this network"));
    nl.set_hexpand(true);
    nearby_head.append(&nl);
    let looking = adw::Spinner::new();
    nearby_head.append(&looking);
    let again = gtk::Button::builder().icon_name("view-refresh-symbolic").tooltip_text(t("Look again")).css_classes(["flat"]).visible(false).build();
    nearby_head.append(&again);
    body.append(&nearby_head);
    let nearby = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).visible(false).build();
    body.append(&nearby);
    let none = widgets::text(t("No servers found nearby. That's normal if your server is on another network."), &["dim-label"]);
    none.set_visible(false);
    body.append(&none);

    let checking = Rc::new(Cell::new(false));
    let probe: Rc<dyn Fn(Vec<String>, Option<String>)> = {
        let (win, error, go, spinner, checking) = (win.clone(), error.clone(), go.clone(), spinner.clone(), checking.clone());
        let me: Rc<RefCell<Option<Rc<dyn Fn(Vec<String>, Option<String>)>>>> = Rc::new(RefCell::new(None));
        let me2 = me.clone();
        let f: Rc<dyn Fn(Vec<String>, Option<String>)> = Rc::new(move |candidates: Vec<String>, offer_http_for: Option<String>| {
            if checking.replace(true) {
                return;
            }
            error.set_visible(false);
            go.set_sensitive(false);
            spinner.set_visible(true);
            let (win, error, go, spinner, checking, me) = (win.clone(), error.clone(), go.clone(), spinner.clone(), checking.clone(), me2.clone());
            rt::spawn_local(async move {
                let r = rt::run(async move {
                    let mut last: Option<anyhow::Error> = None;
                    for url in candidates {
                        let c = accounts::anonymous_client(&url, None);
                        match c.public_system_info().await {
                            Ok(info) if info.id.as_deref().is_some_and(|i| !i.is_empty()) => {
                                let users = c.public_users().await;
                                let qc = c.quick_connect_enabled().await;
                                return Ok((c.base_url.clone(), info, users, qc));
                            }
                            Ok(_) => last = Some(crate::ui::util::Message(t("That address isn't a Jellyfin server").into()).into()),
                            Err(e) => last = Some(e),
                        }
                    }
                    Err(last.unwrap_or_else(|| anyhow::anyhow!("{}", t("Couldn't connect"))))
                })
                .await;
                checking.set(false);
                spinner.set_visible(false);
                go.set_sensitive(true);
                match r {
                    Ok((url, info, users, qc)) => win.push(&login_page(&win, adding, url, info, users, qc)),
                    Err(e) => {
                        // Never fall back to plain HTTP after a certificate problem: that's what an attacker would cause.
                        if let Some(raw) = offer_http_for.filter(|_| !crate::ui::util::is_tls_problem(&e) && crate::ui::util::is_connect_problem(&e)) {
                            let host = raw.split('/').next().unwrap_or(&raw).to_string();
                            let d = adw::AlertDialog::new(Some(t("Use an unencrypted connection?")), Some(&f("{a0} didn't answer over HTTPS. JellyCtrl can try plain HTTP instead, but then your password, sign-in token and everything you watch are sent unencrypted. Only do this on a network you trust.", &[("a0", &host)])));
                            d.add_responses(&[("cancel", t("Cancel")), ("http", t("Use HTTP"))]);
                            d.set_response_appearance("http", adw::ResponseAppearance::Destructive);
                            d.set_close_response("cancel");
                            let (error, me) = (error.clone(), me.clone());
                            d.connect_response(None, move |_, r| {
                                if r == "http" {
                                    let mut c = vec![format!("http://{raw}")];
                                    if !raw.rsplit(']').next().unwrap_or(&raw).contains(':') {
                                        c.push(format!("http://{raw}:8096"));
                                    }
                                    for u in &c {
                                        crate::api::approve_cleartext(u);
                                    }
                                    if let Some(p) = me.borrow().clone() {
                                        p(c, None);
                                    }
                                } else {
                                    error.set_label(t("Couldn't connect securely. Check the address, or type http:// in front of it to use an unencrypted connection."));
                                    error.set_visible(true);
                                }
                            });
                            d.present(Some(win.widget()));
                        } else {
                            error.set_label(&humanize(&e));
                            error.set_visible(true);
                        }
                    }
                }
            });
        });
        me.replace(Some(f.clone()));
        f
    };
    let connect: Rc<dyn Fn(String)> = {
        let probe = probe.clone();
        Rc::new(move |input: String| {
            let raw = input.trim().to_string();
            if raw.is_empty() {
                return;
            }
            let lower = raw.to_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                // An http:// address you typed (or picked) is your choice; the sign-in step warns before a password is sent.
                if lower.starts_with("http://") {
                    crate::api::approve_cleartext(&raw);
                }
                probe(vec![raw], None);
            } else {
                probe(vec![format!("https://{raw}")], Some(raw));
            }
        })
    };
    {
        let go = go.clone();
        address.connect_changed(move |e| go.set_sensitive(!e.text().trim().is_empty()));
    }
    if let Some(a) = &gone {
        address.set_text(&a.server_url);
    }
    {
        let (c, a) = (connect.clone(), address.clone());
        go.connect_clicked(move |_| c(a.text().to_string()));
    }
    {
        let c = connect.clone();
        address.connect_entry_activated(move |e| c(e.text().to_string()));
    }

    let discover: Rc<dyn Fn()> = {
        let (nearby, none, looking, again, connect, address) = (nearby.clone(), none.clone(), looking.clone(), again.clone(), connect.clone(), address.clone());
        Rc::new(move || {
            looking.set_visible(true);
            again.set_visible(false);
            let (nearby, none, looking, again, connect, address) = (nearby.clone(), none.clone(), looking.clone(), again.clone(), connect.clone(), address.clone());
            rt::spawn_local(async move {
                let found = rt::run(discovery::discover(Duration::from_secs(3))).await;
                looking.set_visible(false);
                again.set_visible(true);
                nearby.remove_all();
                nearby.set_visible(!found.is_empty());
                none.set_visible(found.is_empty());
                for s in found {
                    let r = widgets::button_row(if s.name.is_empty() { "Jellyfin" } else { &s.name }, Some(&s.address), Some("network-server-symbolic"), {
                        let (connect, address, a) = (connect.clone(), address.clone(), s.address.clone());
                        move || {
                            address.set_text(&a);
                            connect(a.clone());
                        }
                    });
                    nearby.append(&r);
                }
            });
        })
    };
    {
        let d = discover.clone();
        again.connect_clicked(move |_| d());
    }
    discover();
    widgets::scroll(&body).upcast()
}

fn login_page(win: &Window, adding: bool, url: String, info: PublicSystemInfo, users: Vec<UserDto>, quick_connect: bool) -> adw::NavigationPage {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_top(12);
    body.set_margin_bottom(24);
    let to = info.server_name.as_deref().map(|n| f("to {a0}", &[("a0", &n)])).unwrap_or_else(|| t("to your Jellyfin server").into());
    body.append(&heading(t("Sign in"), &to));
    let secure = url.to_lowercase().starts_with("https://");
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("ctrl-card");
    if !secure {
        card.add_css_class("warning-card");
    }
    card.append(&gtk::Label::builder().label(&url).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build());
    card.append(&widgets::text(
        &if secure { f("Jellyfin {a0}, encrypted connection", &[("a0", &info.version.clone().unwrap_or_default())]) } else { t("Not encrypted (HTTP). Your password is sent in the clear. Fine on your home network, risky anywhere else.").into() },
        &[if secure { "dim-label" } else { "warning-text" }],
    ));
    body.append(&card);

    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let user = adw::EntryRow::builder().title(t("Username")).build();
    crate::ui::hint::fits(&user);
    crate::ui::widgets::name_fits(&user);
    if let Some(a) = accounts::gone().filter(|a| !adding && a.server_url == url) {
        user.set_text(&a.user_name);
    }
    let pass = adw::PasswordEntryRow::builder().title(t("Password")).build();
    crate::ui::hint::fits(&pass);
    crate::ui::widgets::name_fits(&pass);
    list.append(&user);
    list.append(&pass);

    // The server's public users: tap one to fill in the name.
    if !users.is_empty() {
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        let anon = accounts::anonymous_client(&url, None);
        for u in &users {
            let name = u.name.clone().unwrap_or_default();
            let b = gtk::Button::builder().css_classes(["flat", "user-pick"]).build();
            let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
            let img = u.primary_image_tag.as_deref().map(|tag| anon.user_image_url(&u.id, Some(tag)));
            col.append(&crate::ui::images::avatar(img.as_deref(), &name, 56));
            col.append(&gtk::Label::builder().label(&name).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(8).css_classes(["caption"]).build());
            b.set_child(Some(&col));
            let (user, pass) = (user.clone(), pass.clone());
            b.connect_clicked(move |_| {
                user.set_text(&name);
                pass.grab_focus();
            });
            strip.append(&b);
        }
        body.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).child(&strip).build());
    }
    body.append(&list);
    let error = gtk::Label::builder().wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).css_classes(["error-text"]).visible(false).build();
    body.append(&error);
    let sign_in = widgets::cta(t("Sign in"), None, |_| {});
    body.append(&sign_in);
    let server_name = info.server_name.clone().unwrap_or_else(|| "Jellyfin".into());
    let done: Rc<dyn Fn()> = {
        let win = win.clone();
        Rc::new(move || {
            if adding {
                win.show_main();
            } else {
                win.show_main();
            }
        })
    };
    let busy = Rc::new(Cell::new(false));
    let submit: Rc<dyn Fn()> = {
        let (user, pass, error, sign_in, url, server_name, done, busy) = (user.clone(), pass.clone(), error.clone(), sign_in.clone(), url.clone(), server_name.clone(), done.clone(), busy.clone());
        Rc::new(move || {
            let name = user.text().trim().to_string();
            if name.is_empty() {
                error.set_label(t("Enter your username"));
                error.set_visible(true);
                return;
            }
            if busy.replace(true) {
                return;
            }
            error.set_visible(false);
            sign_in.set_sensitive(false);
            let password = pass.text().to_string();
            let (error, sign_in, url, server_name, done, busy, pass) = (error.clone(), sign_in.clone(), url.clone(), server_name.clone(), done.clone(), busy.clone(), pass.clone());
            rt::spawn_local(async move {
                let device_id = accounts::device_id_for(&url, &name);
                let c = accounts::anonymous_client(&url, Some(&device_id));
                let r = rt::run(async move { c.authenticate_by_name(&name, &password).await }).await;
                busy.set(false);
                sign_in.set_sensitive(true);
                match r.and_then(|auth| accounts::add_account(&url, &server_name, &auth, &device_id)) {
                    Ok(_) => {
                        pass.set_text("");
                        done();
                    }
                    Err(e) => {
                        error.set_label(&if crate::ui::util::is_unauthorized(&e) { t("Wrong username or password").to_string() } else { humanize(&e) });
                        error.set_visible(true);
                    }
                }
            });
        })
    };
    {
        let s = submit.clone();
        sign_in.connect_clicked(move |_| s());
    }
    {
        let s = submit.clone();
        pass.connect_entry_activated(move |_| s());
    }
    {
        let pass = pass.clone();
        user.connect_entry_activated(move |_| {
            pass.grab_focus();
        });
    }

    // Quick Connect: a code to approve on a device that's already signed in.
    if quick_connect {
        let qc_button = gtk::Button::builder().label(t("Sign in with a code instead")).css_classes(["flat"]).halign(gtk::Align::Center).build();
        crate::ui::fit::button(&qc_button);
        body.append(&qc_button);
        let qc_card = gtk::Box::new(gtk::Orientation::Vertical, 8);
        qc_card.add_css_class("ctrl-card");
        qc_card.set_visible(false);
        qc_card.append(&widgets::label(t("Your code")));
        let code = gtk::Label::builder().xalign(0.0).css_classes(["big-number", "accent-text"]).selectable(true).build();
        qc_card.append(&code);
        qc_card.append(&widgets::text(t("On a device that's already signed in, open your profile, choose Quick Connect and enter this code. This screen continues by itself."), &["dim-label"]));
        let cancel = gtk::Button::builder().label(t("Cancel")).css_classes(["flat"]).halign(gtk::Align::Start).build();
        qc_card.append(&cancel);
        body.append(&qc_card);
        let job: Rc<RefCell<Option<crate::rt::TaskGuard>>> = Rc::new(RefCell::new(None));
        {
            let (job, qc_card, qc_button) = (job.clone(), qc_card.clone(), qc_button.clone());
            cancel.connect_clicked(move |_| {
                job.replace(None);
                qc_card.set_visible(false);
                qc_button.set_visible(true);
            });
        }
        let (url, server_name, error, done) = (url.clone(), server_name.clone(), error.clone(), done.clone());
        qc_button.connect_clicked(move |b| {
            error.set_visible(false);
            b.set_visible(false);
            qc_card.set_visible(true);
            code.set_label("…");
            let device_id = uuid::Uuid::new_v4().to_string();
            let c = accounts::anonymous_client(&url, Some(&device_id));
            enum Ev {
                Code(String),
                Done(crate::api::models::AuthenticationResult),
                Fail(String),
            }
            let (code, qc_card, b, error, url, server_name, done, job2) = (code.clone(), qc_card.clone(), b.clone(), error.clone(), url.clone(), server_name.clone(), done.clone(), job.clone());
            let guard = rt::forward(
                move || {
                    async_stream(c)
                },
                move |ev: Ev| match ev {
                    Ev::Code(s) => {
                    if !s.is_empty() {
                        code.set_label(&s)
                    }
                }
                    Ev::Done(auth) => {
                        job2.replace(None);
                        match accounts::add_account(&url, &server_name, &auth, &device_id) {
                            Ok(_) => done(),
                            Err(e) => {
                                error.set_label(&humanize(&e));
                                error.set_visible(true);
                            }
                        }
                    }
                    Ev::Fail(m) => {
                        qc_card.set_visible(false);
                        b.set_visible(true);
                        error.set_label(&m);
                        error.set_visible(true);
                    }
                },
            );
            job.replace(Some(guard));

            /// Starts Quick Connect, then asks every 3 s whether the code was approved, for 10 minutes at most.
            fn async_stream(c: crate::api::Client) -> impl futures_util::Stream<Item = Ev> {
                futures_util::stream::unfold((c, None::<String>, 0u32), |(c, secret, n)| async move {
                    match secret {
                        None => match c.quick_connect_initiate().await {
                            Ok(start) => {
                                let s = start.secret.clone();
                                Some((Ev::Code(start.code), (c, Some(s), 0)))
                            }
                            Err(e) => Some((Ev::Fail(humanize(&e)), (c, Some(String::new()), u32::MAX))),
                        },
                        Some(s) => {
                            if n == u32::MAX {
                                return None;
                            }
                            tokio::time::sleep(Duration::from_secs(3)).await;
                            if n >= 200 {
                                return Some((Ev::Fail(t("The Quick Connect code expired. Start again to get a new one.").into()), (c, Some(s), u32::MAX)));
                            }
                            match c.quick_connect_state(&s).await {
                                Ok(st) if st.authenticated => match c.authenticate_with_quick_connect(&s).await {
                                    Ok(auth) => Some((Ev::Done(auth), (c, Some(s), u32::MAX))),
                                    Err(e) => Some((Ev::Fail(humanize(&e)), (c, Some(s), u32::MAX))),
                                },
                                Ok(_) => {
                                    // Nothing yet: keep asking (without emitting anything new).
                                    Some((Ev::Code(String::new()), (c, Some(s), n + 1)))
                                }
                                Err(e) => Some((Ev::Fail(humanize(&e)), (c, Some(s), u32::MAX))),
                            }
                        }
                    }
                })
            }
        });
    }
    let (page, _) = widgets::page(t("Sign in"), &widgets::scroll(&body));
    let _ = glib::MainContext::default();
    page
}
