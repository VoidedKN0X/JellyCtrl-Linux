// SPDX-License-Identifier: GPL-3.0-only
//! The server dashboard (AdminDashboardScreen.kt, AdminCommon.kt): server info with Scan, Restart
//! and Shut down, tasks running now, links to every admin screen, who's watching now and the
//! recent activity. Only for administrators. Android keeps the API key, user, settings and log
//! screens out of screenshots; Phosh has no way for an app to do that.

mod config;
mod libraries;
mod metadata;
mod misc;
mod policy_names;
mod users;
#[cfg(feature = "testhooks")]
mod samples;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};

use crate::api::Client;
use crate::api::admin::{ActivityLogEntry, TaskInfo};
use crate::api::models::{SessionInfo, SystemInfo, ticks_to_ms};
use crate::data::accounts;
use crate::i18n::{f, p, t};
use crate::ui::util::fail;
use crate::ui::widgets::{self, Group, Loader};
use crate::ui::window::Window;
use crate::ui::{fmt, images};

pub use metadata::edit_metadata;

/// Something that loads the screen again.
pub type Reload = Rc<dyn Fn()>;

/// A loading / error / content area whose `show` can reload it.
pub(crate) fn loader<T, F, Fut, S>(load: F, show: S) -> (gtk::Stack, Reload)
where
    T: Send + 'static,
    F: Fn() -> Fut + 'static,
    Fut: std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
    S: Fn(T, Reload) -> gtk::Widget + 'static,
{
    let slot: Rc<RefCell<Weak<Loader<T>>>> = Rc::new(RefCell::new(Weak::new()));
    let s2 = slot.clone();
    let reload: Reload = Rc::new(move || {
        if let Some(l) = s2.borrow().upgrade() {
            l.reload();
        }
    });
    let r2 = reload.clone();
    let l = Loader::new(load, move |v| show(v, r2.clone()));
    slot.replace(Rc::downgrade(&l));
    let stack = l.stack.clone();
    // The loader lives as long as its widget.
    unsafe { stack.set_data("jellyctrl-admin-loader", l) };
    (stack, reload)
}

/// The signed-in client, or an error to show.
pub(crate) fn client() -> anyhow::Result<Client> {
    accounts::require()
}

/// A pushed admin screen; `content` goes in a scrolled, width-clamped column (keeping its place
/// across reloads) unless `raw`.
pub(crate) fn page(title: &str, content: &impl IsA<gtk::Widget>, raw: bool) -> (adw::NavigationPage, adw::HeaderBar) {
    let body: gtk::Widget = if raw { content.clone().upcast() } else { widgets::scroll(content).upcast() };
    widgets::page(title, &body)
}

/// Reloads every `secs` seconds while `w` is on screen (WhileOnScreen); stops once it's gone.
pub(crate) fn refresh_while_shown(w: &impl IsA<gtk::Widget>, secs: u32, reload: Reload) {
    let weak = w.upcast_ref::<gtk::Widget>().downgrade();
    let seen = std::cell::Cell::new(false);
    glib::timeout_add_seconds_local(secs, move || {
        let Some(w) = weak.upgrade() else { return glib::ControlFlow::Break };
        if w.root().is_none() {
            return if seen.get() { glib::ControlFlow::Break } else { glib::ControlFlow::Continue };
        }
        seen.set(true);
        // Only while JellyCtrl is on screen, not in the background.
        if w.is_mapped() && crate::is_foreground() {
            reload();
        }
        glib::ControlFlow::Continue
    });
}

/// The extended floating button (Add user, Add library, Get plugins, New key) over `content`.
pub(crate) fn with_fab(content: &impl IsA<gtk::Widget>, label: &str, icon: &str, on: impl Fn() + 'static) -> gtk::Overlay {
    let o = gtk::Overlay::new();
    o.set_child(Some(content));
    let b = gtk::Button::builder().css_classes(["admin-fab"]).halign(gtk::Align::End).valign(gtk::Align::End).margin_end(18).margin_bottom(18).build();
    b.set_child(Some(&adw::ButtonContent::builder().icon_name(icon).label(label).build()));
    crate::ui::fit::button(&b);
    b.connect_clicked(move |_| on());
    o.add_overlay(&b);
    o
}

/// Runs `fut`, then `after`; a toast with `done` on success, or the error in plain words.
pub(crate) fn run(win: &Window, fut: impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static, done: Option<&str>, after: impl FnOnce() + 'static) {
    widgets::act(win, fut, done.unwrap_or(""), after);
}

// ---------------------------------------------------------------- JSON settings (AdminCommon.kt)

const ACRONYMS: [(&str, &str); 35] = [
    ("tv", "TV"), ("hls", "HLS"), ("url", "URL"), ("urls", "URLs"), ("api", "API"), ("dlna", "DLNA"), ("upnp", "UPnP"), ("https", "HTTPS"), ("http", "HTTP"), ("ssl", "SSL"), ("ffmpeg", "FFmpeg"),
    ("vaapi", "VA-API"), ("qsv", "QSV"), ("nvenc", "NVENC"), ("hevc", "HEVC"), ("av1", "AV1"), ("ip", "IP"), ("ipv4", "IPv4"), ("ipv6", "IPv6"), ("lan", "LAN"), ("id", "ID"), ("ids", "IDs"),
    ("uri", "URI"), ("cpu", "CPU"), ("gpu", "GPU"), ("hdr", "HDR"), ("vpp", "VPP"), ("h264", "H.264"), ("h265", "H.265"), ("vp9", "VP9"), ("mpeg2", "MPEG-2"), ("vc1", "VC-1"), ("nfo", "NFO"),
    ("ui", "UI"), ("css", "CSS"),
];

/// "EnableRemoteAccess" → "Enable remote access", "EnableHlsCopy" → "Enable HLS copy" (humanize).
pub fn humanize_key(key: &str) -> String {
    // (Capitals of their own, that the words below would take apart: "Enable i pv4", "Enable u pn p".)
    let key = &key.replace("IPv", "Ipv").replace("UPnP", "Upnp");
    let c: Vec<char> = key.chars().collect();
    let mut s = String::new();
    for i in 0..c.len() {
        if i > 0 && c[i].is_uppercase() {
            let prev = c[i - 1];
            let next_lower = c.get(i + 1).is_some_and(|n| n.is_lowercase());
            if prev.is_lowercase() || prev.is_ascii_digit() || (prev.is_uppercase() && next_lower) {
                s.push(' ');
            }
        }
        s.push(c[i]);
    }
    s.split(' ')
        .filter(|w| !w.is_empty())
        .enumerate()
        .map(|(i, w)| {
            let lw = w.to_lowercase();
            if let Some((_, a)) = ACRONYMS.iter().find(|(k, _)| *k == lw) {
                a.to_string()
            } else if i == 0 {
                let mut ch = lw.chars();
                ch.next().map(|f| f.to_uppercase().collect::<String>() + ch.as_str()).unwrap_or_default()
            } else {
                lw
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Settings whose value is a credential (CertificatePassword…) are masked.
pub fn is_secret_key(key: &str) -> bool {
    let k = key.to_lowercase();
    ["password", "passwd", "secret", "token", "apikey", "api_key", "privatekey", "private_key", "passphrase"].iter().any(|s| k.contains(s))
}

/// What the editor offers for one field.
#[derive(Debug, PartialEq)]
enum FieldKind {
    Bool,
    Number,
    /// A whole number that may also be left empty (null for the server).
    MaybeNumber,
    Secret,
    Text,
    TextList,
    /// Null, and not known what the server takes there: shown, not edited.
    Unset,
    /// Kept by the server itself: shown, not edited.
    Kept,
    Skipped,
}

/// The settings of these pages that are a whole number or nothing (Jellyfin 12: UserPolicy, ServerConfiguration, LiveTvOptions).
const MAYBE_NUMBERS: [&str; 4] = ["MaxParentalRating", "MaxParentalSubRating", "ActivityLogRetentionDays", "GuideDays"];

/// The settings of these pages that are a text, which may be null (the last four: in older servers).
const TEXTS: [&str; 27] = [
    "MetadataPath", "PreferredMetadataLanguage", "MetadataCountryCode", "ServerName", "UICulture", "TranscodingTempPath", "FallbackFontPath", "EncoderAppPath", "EncoderAppPathDisplay",
    "VaapiDevice", "QsvDevice", "BaseUrl", "CertificatePath", "RecordingPath", "MovieRecordingPath", "SeriesRecordingPath", "RecordingPostProcessor", "RecordingPostProcessorArguments",
    "LoginDisclaimer", "CustomCss", "SplashscreenLocation", "AuthenticationProviderId", "PasswordResetProviderId", "CachePath", "EncoderPreset", "HardwareAccelerationType", "OpenclDevice",
];

fn field_kind(key: &str, v: &Value) -> FieldKind {
    match v {
        _ if KEPT.contains(&key) => FieldKind::Kept,
        Value::Number(_) | Value::Null if MAYBE_NUMBERS.contains(&key) => FieldKind::MaybeNumber,
        Value::Bool(_) => FieldKind::Bool,
        Value::Number(_) => FieldKind::Number,
        Value::String(_) | Value::Null if is_secret_key(key) => FieldKind::Secret,
        Value::Null if !TEXTS.contains(&key) => FieldKind::Unset,
        Value::String(_) | Value::Null => FieldKind::Text,
        Value::Array(a) if a.iter().all(|e| e.is_string()) => FieldKind::TextList,
        _ => FieldKind::Skipped,
    }
}

/// "12" → 12, "1.5" and "1,5" → 1.5, anything else → None (the field is marked).
pub fn parse_number(t: &str) -> Option<Value> {
    let t = &t.trim().replace(',', ".");
    if let Ok(i) = t.parse::<i64>() {
        return Some(json!(i));
    }
    t.parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| json!(f))
}

thread_local! {
    /// The version of the server whose dashboard was shown last (every page with these settings is opened from it).
    static VERSION: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Whether the server is known to be `least` (major, minor) or newer.
fn at_least(version: Option<&str>, least: (u32, u32)) -> bool {
    let mut parts = version.unwrap_or_default().split('.').map(|p| p.parse::<u32>().ok());
    matches!((parts.next().flatten(), parts.next().flatten()), (Some(a), Some(b)) if (a, b) >= least)
}

/// The rights that are shown also when they aren't set. (The sub-rating is there since Jellyfin 10.11.)
pub(super) fn rights_also() -> &'static [&'static str] {
    if VERSION.with_borrow(|v| at_least(v.as_deref(), (10, 11))) { &["MaxParentalRating", "MaxParentalSubRating"] } else { &["MaxParentalRating"] }
}

/// The settings Jellyfin leaves out of its answer while they aren't set: shown all the same, and only sent with a value.
pub(super) fn config_also(section: &str) -> &'static [&'static str] {
    match section {
        "" => &["ActivityLogRetentionDays", "CachePath"],
        "encoding" => &["TranscodingTempPath", "FallbackFontPath"],
        "livetv" => &["GuideDays", "RecordingPath", "MovieRecordingPath", "SeriesRecordingPath", "RecordingPostProcessor"],
        "branding" => &["LoginDisclaimer", "CustomCss"],
        _ => &[],
    }
}

/// Jellyfin keeps these itself: it refuses a whole save that changes the first, and the others only tell something.
const KEPT: [&str; 3] = ["EncoderAppPath", "EncoderAppPathDisplay", "SplashscreenLocation"];

/// "12" → 12, empty → null, anything else → None (the field is marked).
fn parse_maybe(t: &str) -> Option<Value> {
    if t.trim().is_empty() { Some(Value::Null) } else { t.trim().parse::<i32>().ok().map(|i| json!(i)) }
}

/// "a, b,,c" → ["a","b","c"].
pub fn parse_list(t: &str) -> Value {
    Value::Array(t.split(',').map(str::trim).filter(|s| !s.is_empty()).map(|s| json!(s)).collect())
}

/// Marks a field whose text is no number (or no date).
pub(super) fn mark_number(e: &adw::EntryRow, right: bool) {
    if right {
        e.remove_css_class("error");
    } else {
        e.add_css_class("error");
    }
    e.upcast_ref::<gtk::Widget>().update_state(&[gtk::accessible::State::Invalid(if right { gtk::AccessibleInvalidState::False } else { gtk::AccessibleInvalidState::True })]);
}

/// The first field of the page that is marked.
fn marked(w: &gtk::Widget) -> Option<adw::EntryRow> {
    if let Some(e) = w.downcast_ref::<adw::EntryRow>().filter(|e| e.has_css_class("error")) {
        return Some(e.clone());
    }
    std::iter::successors(w.first_child(), |c| c.next_sibling()).find_map(|c| marked(&c))
}

/// Whether every number of the page is one; else the field is shown and nothing is to be saved.
pub(super) fn numbers_right(win: &Window, page: &impl IsA<gtk::Widget>) -> bool {
    let Some(e) = marked(page.upcast_ref()) else { return true };
    e.grab_focus();
    win.toast(match e.input_purpose() {
        gtk::InputPurpose::Digits => t("Enter a whole number"),
        gtk::InputPurpose::Number => t("Enter a number"),
        _ => t("Enter the date as year-month-day, like 2020-05-01"),
    });
    false
}

/// A field's long name stands above it at large text; else it fits in the field, in smaller letters if need be.
pub(super) fn name_room(group: &Group, e: &impl IsA<adw::EntryRow>) {
    if widgets::large_text() && e.as_ref().title().chars().count() > 20 {
        widgets::name_above(&group.list, e);
    } else {
        widgets::name_fits(e);
    }
}

fn unset_name(name: &str) -> String {
    format!("{name} · {}", t("Not set"))
}

/// "Not set" stands beside the name of a field only while nothing is in it.
fn say_unset(e: &impl IsA<adw::EntryRow>, name: String) {
    let empty = Cell::new(true);
    e.as_ref().connect_changed(move |e| {
        if empty.replace(e.text().is_empty()) != empty.get() {
            widgets::rename(e, &if empty.get() { unset_name(&name) } else { name.clone() });
        }
    });
}

/// Edits the simple fields (switches, numbers, text, lists of text) of a JSON settings object in
/// place. Nested objects aren't shown and are kept as they are, so saving never drops a setting.
/// `name`: what a field is called on the page. `also`: shown as not set when the answer leaves them out (Jellyfin does
/// that with an empty one); they are only sent when something was typed.
pub(crate) fn json_fields_editor(obj: Rc<RefCell<Value>>, hidden: &[&str], also: &[&str], name: fn(&str) -> String, on_change: Reload) -> gtk::Box {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let group = Group::new(None);
    let snapshot = obj.borrow().clone();
    let Some(given) = snapshot.as_object() else { return root };
    let mut map = given.clone();
    for key in also {
        map.entry(*key).or_insert(Value::Null);
    }
    let mut entries: Vec<(&String, &Value)> = map.iter().filter(|(k, _)| !hidden.contains(&k.as_str())).collect();
    entries.sort_by_key(|(k, v)| (if v.is_boolean() { 0 } else { 1 }, (*k).clone()));
    let mut skipped = 0i64;
    for (key, value) in entries {
        let title = name(key);
        let set: Rc<dyn Fn(Value)> = {
            let (obj, key, on_change, left_out) = (obj.clone(), key.clone(), on_change.clone(), !given.contains_key(key));
            Rc::new(move |v: Value| {
                if let Some(m) = obj.borrow_mut().as_object_mut() {
                    if left_out && v.is_null() {
                        m.remove(&key);
                    } else {
                        m.insert(key.clone(), v);
                    }
                }
                on_change();
            })
        };
        match field_kind(key, value) {
            FieldKind::Bool => {
                let s = set.clone();
                group.add(&widgets::switch_row(&title, None, None, value.as_bool().unwrap_or(false), move |on| s(json!(on))));
            }
            FieldKind::Number => {
                let r = adw::EntryRow::builder().title(glib::markup_escape_text(&title)).text(value.to_string()).input_purpose(gtk::InputPurpose::Number).build();
                crate::ui::hint::fits(&r);
                name_room(&group, &r);
                let (s, old) = (set.clone(), value.clone());
                r.connect_changed(move |e| {
                    let n = parse_number(&e.text());
                    mark_number(e, n.is_some());
                    // (No number: the value from before, never one of the keys typed on the way.)
                    s(n.unwrap_or_else(|| old.clone()));
                });
                group.add(&r);
            }
            FieldKind::MaybeNumber => {
                let (name, title) = (title.clone(), if value.is_null() { unset_name(&title) } else { title });
                let text = if value.is_null() { String::new() } else { value.to_string() };
                let r = adw::EntryRow::builder().title(glib::markup_escape_text(&title)).text(text).input_purpose(gtk::InputPurpose::Digits).build();
                crate::ui::hint::fits(&r);
                name_room(&group, &r);
                if value.is_null() {
                    say_unset(&r, name);
                }
                let (s, old) = (set.clone(), value.clone());
                r.connect_changed(move |e| {
                    let n = parse_maybe(&e.text());
                    mark_number(e, n.is_some());
                    s(n.unwrap_or_else(|| old.clone()));
                });
                group.add(&r);
            }
            FieldKind::Kept => group.add(&adw::ActionRow::builder().title(glib::markup_escape_text(&title)).subtitle(glib::markup_escape_text(value.as_str().filter(|v| !v.is_empty()).unwrap_or(t("Not set")))).build()),
            FieldKind::Unset => group.add(&adw::ActionRow::builder().title(glib::markup_escape_text(&title)).subtitle(t("Not set")).build()),
            FieldKind::Secret => {
                let (name, title) = (title.clone(), if value.is_null() { unset_name(&title) } else { title });
                let r = adw::PasswordEntryRow::builder().title(glib::markup_escape_text(&title)).text(value.as_str().unwrap_or("")).build();
                crate::ui::hint::fits(&r);
                name_room(&group, &r);
                if value.is_null() {
                    say_unset(&r, name);
                }
                let s = set.clone();
                r.connect_changed(move |e| s(json!(e.text().to_string())));
                group.add(&r);
            }
            FieldKind::Text => {
                let (name, title) = (title.clone(), if value.is_null() { unset_name(&title) } else { title });
                let r = adw::EntryRow::builder().title(glib::markup_escape_text(&title)).text(value.as_str().unwrap_or("")).build();
                crate::ui::hint::fits(&r);
                name_room(&group, &r);
                if value.is_null() {
                    say_unset(&r, name);
                }
                let (s, unset) = (set.clone(), value.is_null());
                r.connect_changed(move |e| s(if unset && e.text().is_empty() { Value::Null } else { json!(e.text().to_string()) }));
                group.add(&r);
            }
            FieldKind::TextList => {
                let text = value.as_array().map(|a| a.iter().filter_map(|e| e.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                let r = adw::EntryRow::builder().title(glib::markup_escape_text(&f("{a0} (comma separated)", &[("a0", &title)]))).text(text).build();
                crate::ui::hint::fits(&r);
                name_room(&group, &r);
                let s = set.clone();
                r.connect_changed(move |e| s(parse_list(&e.text())));
                group.add(&r);
            }
            FieldKind::Skipped => skipped += 1,
        }
    }
    if !group.is_empty() {
        root.append(&group.root);
    }
    if skipped > 0 {
        root.append(&widgets::text(
            &p("{n} advanced setting isn't shown here and is kept as it is. Use the web dashboard for it.", "{n} advanced settings aren't shown here and are kept as they are. Use the web dashboard for those.", skipped, &[]),
            &["group-footer"],
        ));
    }
    root
}

/// The upper-case section label (SectionTitle).
pub(crate) fn section_title(text: &str) -> gtk::Label {
    let l = widgets::label(text);
    l.add_css_class("group-title");
    l
}

// ---------------------------------------------------------------- the dashboard

pub(super) struct Dash {
    pub(super) info: SystemInfo,
    pub(super) sessions: Vec<SessionInfo>,
    pub(super) activity: Vec<ActivityLogEntry>,
    pub(super) tasks: Vec<TaskInfo>,
}

/// The server dashboard.
pub fn open(win: &Window) {
    let w = win.clone();
    let (stack, reload) = loader(
        || async {
            let c = client()?;
            // The admin flag may have changed on the server since signing in.
            if let Ok(me) = c.current_user().await {
                let admin = me.policy.as_ref().is_some_and(|p| p.is_administrator);
                accounts::update_admin_flag(admin);
                if !admin {
                    return fail(t("Not allowed for this user"));
                }
            }
            let (info, sessions, activity, tasks) = futures_util::join!(c.system_info(), c.sessions(false, Some(960)), c.activity_log(0, 6), c.scheduled_tasks());
            Ok(Dash {
                info: info?,
                sessions: sessions?.into_iter().filter(|s| s.now_playing_item.is_some() || s.is_active).collect(),
                activity: activity.map(|a| a.items).unwrap_or_default(),
                tasks: tasks.unwrap_or_default().into_iter().filter(|t| t.state.as_deref() == Some("Running")).collect(),
            })
        },
        move |d, reload| dashboard(&w, d, reload),
    );
    let (pg, _) = page(t("Server"), &stack, false);
    refresh_while_shown(&stack, 10, reload);
    win.push(&pg);
}

fn round_action(icon: &str, label: &str, on: impl Fn() + 'static) -> gtk::Box {
    // (Beside its button when the text is so large that three don't fit beside each other.)
    let large = widgets::large_text();
    let b = if large { gtk::Box::new(gtk::Orientation::Horizontal, 12) } else { gtk::Box::new(gtk::Orientation::Vertical, 6) };
    let btn = gtk::Button::builder().icon_name(icon).tooltip_text(label).css_classes(["circular", "admin-round"]).halign(gtk::Align::Center).build();
    btn.connect_clicked(move |_| on());
    b.append(&btn);
    b.append(&gtk::Label::builder().label(label).css_classes(["caption"]).justify(if large { gtk::Justification::Left } else { gtk::Justification::Center }).wrap(true).max_width_chars(if large { 20 } else { 12 }).build());
    b.set_hexpand(true);
    b
}

pub(super) fn dashboard(win: &Window, d: Dash, reload: Reload) -> gtk::Widget {
    let body = widgets::column();
    let head = gtk::Box::new(gtk::Orientation::Vertical, 6);
    head.set_margin_start(18);
    head.set_margin_end(18);
    head.set_margin_top(12);
    head.set_margin_bottom(12);
    head.append(&gtk::Label::builder().label(d.info.server_name.clone().unwrap_or_else(|| "Jellyfin".into())).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["title-1"]).build());
    VERSION.set(d.info.version.clone());
    let line: Vec<String> = [Some(f("Jellyfin {a0}", &[("a0", &d.info.version.clone().unwrap_or_default())])), d.info.operating_system_display_name.clone().or(d.info.operating_system.clone()), d.info.system_architecture.clone()]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    head.append(&widgets::text(&line.join(", "), &["dim-label"]));
    if d.info.has_pending_restart {
        head.append(&widgets::text(t("Restart the server to finish applying changes"), &["warning-text"]));
    }
    if d.info.has_update_available {
        head.append(&widgets::text(t("A Jellyfin update is available"), &["accent-text"]));
    }
    let actions = gtk::Box::new(if widgets::large_text() { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }, 8);
    actions.set_margin_top(12);
    {
        let w = win.clone();
        actions.append(&round_action("system-search-symbolic", t("Scan libraries"), move || {
            if let Ok(c) = client() {
                run(&w, async move { c.scan_all_libraries().await }, Some(t("Scanning libraries")), || {});
            }
        }));
    }
    if d.info.can_self_restart {
        let w = win.clone();
        actions.append(&round_action("view-refresh-symbolic", t("Restart"), move || {
            let w2 = w.clone();
            widgets::confirm(&w, t("Restart the server?"), Some(t("Everyone's playback stops for a minute or two while it restarts.")), t("Restart"), true, move || {
                if let Ok(c) = client() {
                    run(&w2, async move { c.restart_server().await }, Some(t("Restarting")), || {});
                }
            });
        }));
    }
    {
        let w = win.clone();
        actions.append(&round_action("system-shutdown-symbolic", t("Shut down"), move || {
            let w2 = w.clone();
            widgets::confirm(&w, t("Shut down the server?"), Some(t("The server stops completely. You'll need to start it again on the machine it runs on.")), t("Shut down"), true, move || {
                if let Ok(c) = client() {
                    run(&w2, async move { c.shutdown_server().await }, Some(t("Shutting down")), || {});
                }
            });
        }));
    }
    head.append(&actions);
    body.append(&head);

    if !d.tasks.is_empty() {
        let g = Group::new(Some(t("Running now")));
        for task in &d.tasks {
            let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
            col.set_margin_start(16);
            col.set_margin_end(16);
            col.set_margin_top(10);
            col.set_margin_bottom(10);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.append(&gtk::Label::builder().label(task.name.clone().unwrap_or_default()).xalign(0.0).hexpand(true).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).build());
            row.append(&gtk::Label::builder().label(task.current_progress_percentage.map(|p| format!("{p:.0}%")).unwrap_or_default()).css_classes(["numeric"]).build());
            col.append(&row);
            col.append(&widgets::progress(task.current_progress_percentage.unwrap_or(0.0) / 100.0, "accent"));
            g.add(&col);
        }
        body.append(&g.root);
    }

    type Link = (&'static str, &'static str, Box<dyn Fn(&Window)>);
    let cfg = |section: &'static str, label: &'static str| -> Box<dyn Fn(&Window)> { Box::new(move |w: &Window| config::open(w, section, label)) };
    let groups: Vec<(&str, Vec<Link>)> = vec![
        (
            t("Manage"),
            vec![
                ("system-users-symbolic", t("Users"), Box::new(users::open)),
                ("drive-harddisk-symbolic", t("Libraries"), Box::new(libraries::open)),
                ("alarm-symbolic", t("Scheduled tasks"), Box::new(misc::open_tasks)),
                ("application-x-addon-symbolic", t("Plugins"), Box::new(misc::open_plugins)),
            ],
        ),
        (
            t("Activity and access"),
            vec![
                ("document-open-recent-symbolic", t("Activity log"), Box::new(misc::open_activity)),
                ("text-x-generic-symbolic", t("Logs"), Box::new(misc::open_logs)),
                ("phone-symbolic", t("Devices"), Box::new(misc::open_devices)),
                ("dialog-password-symbolic", t("API keys"), Box::new(misc::open_keys)),
            ],
        ),
        (
            t("Settings"),
            vec![
                ("preferences-system-symbolic", t("General"), cfg("", t("General"))),
                ("video-x-generic-symbolic", t("Playback and transcoding"), cfg("encoding", t("Playback and transcoding"))),
                ("network-wired-symbolic", t("Networking"), cfg("network", t("Networking"))),
                ("system-search-symbolic", t("Metadata"), cfg("metadata", t("Metadata"))),
                ("tv-symbolic", t("Live TV"), cfg("livetv", t("Live TV"))),
                ("applications-graphics-symbolic", t("Branding"), cfg("branding", t("Branding"))),
            ],
        ),
    ];
    for (title, links) in groups {
        let g = Group::new(Some(title));
        for (icon, label, go) in links {
            let w = win.clone();
            g.add(&widgets::nav_row(label, None, Some(icon), move || go(&w)));
        }
        body.append(&g.root);
    }

    body.append(&crate::ui::cards::section_header(if d.sessions.is_empty() { t("Nobody's watching right now") } else { t("Watching now") }, None));
    if let Ok(c) = client() {
        for s in &d.sessions {
            let card = session_card(win, &c, s, true, reload.clone());
            card.set_margin_start(18);
            card.set_margin_end(18);
            card.set_margin_bottom(12);
            body.append(&card);
        }
    }
    if !d.activity.is_empty() {
        let w = win.clone();
        body.append(&crate::ui::cards::section_header(t("Recent activity"), Some(Rc::new(move || misc::open_activity(&w)))));
        let g = Group::new(None);
        g.root.set_margin_top(0);
        for a in &d.activity {
            g.add(&widgets::row(a.name.as_deref().unwrap_or(""), fmt::date_time(a.date.as_deref()).as_deref(), None));
        }
        body.append(&g.root);
    }
    body.upcast()
}

/// A device with what it plays, its controls and Send message (SessionCard in RemoteScreen.kt).
pub(crate) fn session_card(win: &Window, client: &Client, s: &SessionInfo, show_user: bool, on_changed: Reload) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 10);
    card.add_css_class("ctrl-card");
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let icon = gtk::Image::from_icon_name("phone-symbolic");
    icon.add_css_class("accent-text");
    top.append(&icon);
    let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
    names.set_hexpand(true);
    names.append(&gtk::Label::builder().label(s.device_name.clone().unwrap_or_else(|| t("Device").into())).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["heading"]).build());
    let meta: Vec<String> = [s.client.clone(), s.application_version.clone(), if show_user { s.user_name.clone() } else { None }, s.remote_end_point.clone()].into_iter().flatten().filter(|x| !x.is_empty()).collect();
    names.append(&gtk::Label::builder().label(meta.join("  ·  ")).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption", "dim-label"]).build());
    top.append(&names);
    if s.supports_remote_control {
        let (w, c, id, dev, ch) = (win.clone(), client.clone(), s.id.clone(), s.device_name.clone(), on_changed.clone());
        top.append(&widgets::icon_button("mail-send-symbolic", t("Send message"), move |_| {
            let title = dev.as_deref().map(|d| f("Message {a0}", &[("a0", &d)])).unwrap_or_else(|| t("Message device").into());
            let (w2, c, id, ch) = (w.clone(), c.clone(), id.clone(), ch.clone());
            widgets::prompt(&w, &title, None, "", t("Message"), t("Send"), gtk::InputPurpose::FreeForm, move |text| {
                if text.trim().is_empty() {
                    return;
                }
                let (c, id, ch) = (c.clone(), id.clone(), ch.clone());
                run(&w2, async move { c.session_message(&id, "JellyCtrl", &text).await }, None, move || ch());
            });
        }));
    }
    card.append(&top);
    if let Some(np) = &s.now_playing_item {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.append(&images::art(client.landscape_image(np, 300).as_deref(), 96, 54, None, "session-art"));
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        col.set_hexpand(true);
        col.set_valign(gtk::Align::Center);
        let title = if np.kind() == "Episode" { format!("{} · {}", np.series_name.as_deref().unwrap_or(""), np.name()) } else { np.name().to_string() };
        col.append(&gtk::Label::builder().label(&title).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).build());
        let pos = ticks_to_ms(s.play_state.as_ref().and_then(|p| p.position_ticks).unwrap_or(0));
        let dur = ticks_to_ms(np.run_time_ticks.unwrap_or(0));
        let mut line = format!("{} / {}", fmt::clock(pos), fmt::clock(dur));
        if let Some(m) = s.play_state.as_ref().and_then(|p| p.play_method.clone()) {
            line.push_str(&format!("  ·  {m}"));
        }
        if let Some(tr) = &s.transcoding_info {
            let codecs: Vec<String> = [tr.video_codec.clone(), tr.audio_codec.clone()].into_iter().flatten().collect();
            line.push_str(&format!("  ·  {}", codecs.join("/")));
        }
        col.append(&gtk::Label::builder().label(&line).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["caption", "dim-label", "numeric"]).build());
        if dur > 0 {
            col.append(&widgets::progress(pos as f64 / dur as f64, "accent"));
        }
        row.append(&col);
        card.append(&row);
        if s.supports_media_control {
            let ctl = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
            let paused = s.play_state.as_ref().is_some_and(|p| p.is_paused);
            let cmds: [(&str, &str, &'static str); 4] = [
                ("media-skip-backward-symbolic", t("Previous"), "PreviousTrack"),
                (if paused { "media-playback-start-symbolic" } else { "media-playback-pause-symbolic" }, if paused { t("Play") } else { t("Pause") }, if paused { "Unpause" } else { "Pause" }),
                ("media-playback-stop-symbolic", t("Stop"), "Stop"),
                ("media-skip-forward-symbolic", t("Next"), "NextTrack"),
            ];
            for (icon, label, cmd) in cmds {
                let (w, c, id, ch) = (win.clone(), client.clone(), s.id.clone(), on_changed.clone());
                ctl.append(&widgets::icon_button(icon, label, move |_| {
                    let (c, id, ch) = (c.clone(), id.clone(), ch.clone());
                    run(&w, async move { c.session_playstate(&id, cmd, None).await }, None, move || ch());
                }));
            }
            card.append(&ctl);
        }
    }
    card
}

/// Test targets: "admin", "admin/users", "admin/user/<id>", "admin/libraries", "admin/tasks",
/// "admin/plugins", "admin/catalog", "admin/logs", "admin/log/<name>", "admin/activity",
/// "admin/devices", "admin/keys", "admin/config/<section>", "admin/metadata/<id>",
/// "admin/sample" (the field editor with fixed sample data, no network).
pub fn open_target(win: &Window, parts: &[&str]) {
    let arg = parts.get(2).copied().unwrap_or("");
    match parts.get(1).copied().unwrap_or("") {
        "users" => users::open(win),
        "user" => users::open_user(win, arg),
        "libraries" => libraries::open(win),
        "tasks" => misc::open_tasks(win),
        "plugins" => misc::open_plugins(win),
        "catalog" => misc::open_catalog(win),
        "logs" => misc::open_logs(win),
        "log" => misc::open_log(win, arg),
        "activity" => misc::open_activity(win),
        "devices" => misc::open_devices(win),
        "keys" => misc::open_keys(win),
        "config" => {
            let section: &'static str = match arg {
                "encoding" => "encoding",
                "network" => "network",
                "metadata" => "metadata",
                "livetv" => "livetv",
                "branding" => "branding",
                _ => "",
            };
            config::open(win, section, t("General"))
        }
        "metadata" => edit_metadata(win, arg),
        #[cfg(feature = "testhooks")]
        "sample" => config::open_sample(win),
        #[cfg(feature = "testhooks")]
        "sample-dash" | "sample-users" | "sample-user" | "sample-libraries" | "sample-tasks" | "sample-plugins" | "sample-catalog" | "sample-log" | "sample-devices" | "sample-keys" | "sample-activity" | "sample-metadata" => samples::open(win, parts[1]),
        #[cfg(feature = "testhooks")]
        "folders" => libraries::open_folder_picker_test(win),
        _ => open(win),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn humanizes_keys() {
        assert_eq!(humanize_key("EnableRemoteAccess"), "Enable remote access");
        assert_eq!(humanize_key("EnableHlsCopy"), "Enable HLS copy");
        assert_eq!(humanize_key("HTTPServerPortNumber"), "HTTP server port number");
        assert_eq!(humanize_key("EnableIPv6"), "Enable IPv6");
        assert_eq!(humanize_key("EnableUPnP"), "Enable UPnP");
        assert_eq!(humanize_key("MaxMuxingQueueSize"), "Max muxing queue size");
    }

    #[test]
    fn field_kinds() {
        assert_eq!(field_kind("CertificatePassword", &json!("x")), FieldKind::Secret);
        assert_eq!(field_kind("CertificatePassword", &Value::Null), FieldKind::Secret);
        assert_eq!(field_kind("EnableX", &json!(true)), FieldKind::Bool);
        assert_eq!(field_kind("Port", &json!(8096)), FieldKind::Number);
        assert_eq!(field_kind("Names", &json!(["a"])), FieldKind::TextList);
        assert_eq!(field_kind("Paths", &json!([{"A": 1}])), FieldKind::Skipped);
        assert_eq!(field_kind("Nested", &json!({"A": 1})), FieldKind::Skipped);
        for key in MAYBE_NUMBERS {
            assert_eq!(field_kind(key, &Value::Null), FieldKind::MaybeNumber);
            assert_eq!(field_kind(key, &json!(0)), FieldKind::MaybeNumber);
        }
        for (v, right) in [(None, false), (Some("x"), false), (Some("10.9"), false), (Some("10.10.7"), false), (Some("10.11.0"), true), (Some("12.0"), true)] {
            assert_eq!(at_least(v, (10, 11)), right, "{v:?}");
        }
        assert_eq!(field_kind("RecordingPath", &Value::Null), FieldKind::Text);
        assert_eq!(field_kind("SomethingNew", &Value::Null), FieldKind::Unset);
        for key in KEPT {
            assert_eq!((field_kind(key, &Value::Null), field_kind(key, &json!("/a"))), (FieldKind::Kept, FieldKind::Kept));
        }
        // What is shown although the server left it out can be filled in.
        for key in ["", "encoding", "livetv", "branding"].into_iter().flat_map(config_also) {
            assert!(matches!(field_kind(key, &Value::Null), FieldKind::Text | FieldKind::MaybeNumber), "{key}");
        }
        assert_eq!(field_kind("SomethingNew", &json!("x")), FieldKind::Text);
        assert_eq!(parse_maybe(" 12 "), Some(json!(12)));
        assert_eq!(parse_maybe("0"), Some(json!(0)));
        assert_eq!(parse_maybe(" "), Some(Value::Null));
        for wrong in ["x", "12x", "1,5", "1.5", "1e5", "9999999999"] {
            assert_eq!(parse_maybe(wrong), None, "{wrong}");
        }
        assert_eq!(parse_number("12"), Some(json!(12)));
        assert_eq!(parse_number("1.5"), Some(json!(1.5)));
        assert_eq!(parse_number(" 12,75 "), Some(json!(12.75)));
        for wrong in ["x", "", "12x", "1,2,3", "inf", "NaN"] {
            assert_eq!(parse_number(wrong), None, "{wrong}");
        }
        assert_eq!(parse_list(" a, b,,c "), json!(["a", "b", "c"]));
    }
}
