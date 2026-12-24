// SPDX-License-Identifier: GPL-3.0-only
//! Screen brightness for the player's left-side swipe, through logind (the session may set its own
//! backlight: org.freedesktop.login1.Session.SetBrightness, no root needed). The brightness from
//! before is put back when the player closes and while another app is in front (on Android it only
//! ever holds for the player's own window). Without a backlight, the player dims the picture instead.

use std::cell::Cell;
use std::path::PathBuf;

use gtk::gio;

thread_local! {
    /// The brightness before the first swipe, to put back.
    static SAVED: Cell<Option<u32>> = const { Cell::new(None) };
    /// The level chosen in the player, for when it is in front again.
    static CHOSEN: Cell<Option<f64>> = const { Cell::new(None) };
}

fn device() -> Option<(String, PathBuf)> {
    let rd = std::fs::read_dir("/sys/class/backlight").ok()?;
    let mut list: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    list.sort();
    let p = list.into_iter().next()?;
    Some((p.file_name()?.to_string_lossy().to_string(), p))
}

fn read(p: &PathBuf, name: &str) -> Option<u32> {
    std::fs::read_to_string(p.join(name)).ok()?.trim().parse().ok()
}

/// The brightness now, 0..1, if there is a backlight.
pub fn get() -> Option<f64> {
    let (_, p) = device()?;
    let (cur, max) = (read(&p, "brightness")?, read(&p, "max_brightness")?);
    (max > 0).then(|| cur as f64 / max as f64)
}

/// The user's session on the screen; "auto" is the caller's own session, which needn't have one.
fn session_path(conn: &gio::DBusConnection) -> String {
    static PATH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let args = ("org.freedesktop.login1.User", "Display").into();
        conn.call_sync(Some("org.freedesktop.login1"), "/org/freedesktop/login1/user/self", "org.freedesktop.DBus.Properties", "Get", Some(&args), None, gio::DBusCallFlags::NONE, 500, gio::Cancellable::NONE)
            .ok()
            .and_then(|r| r.child_value(0).as_variant())
            .and_then(|v| v.child_value(1).str().map(str::to_string))
            .filter(|p| p.starts_with("/org/freedesktop/login1/session/"))
            .unwrap_or_else(|| "/org/freedesktop/login1/session/auto".into())
    })
    .clone()
}

fn set_raw(name: &str, value: u32, wait: bool) {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) else { return };
    let args = ("backlight", name, value).into();
    let path = session_path(&conn);
    let (service, path, iface) = ("org.freedesktop.login1", path.as_str(), "org.freedesktop.login1.Session");
    if wait {
        // The app may be closing: gone before it returns.
        let _ = conn.call_sync(Some(service), path, iface, "SetBrightness", Some(&args), None, gio::DBusCallFlags::NONE, 500, gio::Cancellable::NONE);
    } else {
        conn.call(Some(service), path, iface, "SetBrightness", Some(&args), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE, |_| {});
    }
}

/// Sets the brightness (0..1; never fully dark). False when there is no backlight to set.
pub fn set(level: f64) -> bool {
    let Some((name, p)) = device() else { return false };
    let Some(max) = read(&p, "max_brightness").filter(|m| *m > 0) else { return false };
    if SAVED.with(|s| s.get()).is_none() {
        SAVED.with(|s| s.set(read(&p, "brightness")));
        restore_when_ended();
    }
    CHOSEN.with(|c| c.set(Some(level)));
    let v = ((level.clamp(0.01, 1.0) * max as f64).round() as u32).max(1);
    set_raw(&name, v, false);
    true
}

/// Ended by the system (log out, shut down): the brightness goes back first. Only from the first swipe on.
fn restore_when_ended() {
    use std::ffi::c_void;
    unsafe extern "C" {
        // Part of GLib, which GTK links anyway; the Rust crate no longer has it.
        fn g_unix_signal_add(signum: i32, handler: unsafe extern "C" fn(*mut c_void) -> i32, data: *mut c_void) -> u32;
    }
    /// Runs in the main loop, not in the signal itself.
    unsafe extern "C" fn ended(_: *mut c_void) -> i32 {
        restore();
        if let Some(app) = gio::Application::default() {
            gio::prelude::ApplicationExt::quit(&app);
        }
        1
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    const SIGTERM: i32 = 15;
    ONCE.call_once(|| {
        // SAFETY: the signature is GLib's own; the handler takes no data and lives as long as the program.
        unsafe { g_unix_signal_add(SIGTERM, ended, std::ptr::null_mut()) };
    });
}

/// The player's window came to the front or left it.
pub fn in_front(yes: bool) {
    match (yes, CHOSEN.with(|c| c.get())) {
        (true, Some(level)) => {
            set(level);
        }
        (false, Some(_)) => put_back(),
        _ => {}
    }
}

/// The player closes: the brightness from before the first swipe comes back.
pub fn restore() {
    CHOSEN.with(|c| c.take());
    put_back();
}

fn put_back() {
    if let Some(v) = SAVED.with(|s| s.take()) {
        if let Some((name, _)) = device() {
            set_raw(&name, v, true);
        }
    }
}

