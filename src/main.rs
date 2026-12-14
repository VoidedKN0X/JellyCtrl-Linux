// SPDX-License-Identifier: GPL-3.0-only
//! JellyCtrl for Linux phones: your Jellyfin library, with a player that plays everything, on
//! GTK4/libadwaita.

mod api;
mod data;
mod i18n;
mod music;
mod player;
mod rt;
mod theme;
mod ui;

use std::sync::atomic::{AtomicBool, Ordering};

use adw::prelude::*;
use gtk::gio;

/// Started with --background (at login, to pick up unfinished downloads): no window.
static BACKGROUND: AtomicBool = AtomicBool::new(false);

/// JellyCtrl is on screen (or its window is open).
static FOREGROUND: AtomicBool = AtomicBool::new(false);

pub const APP_ID: &str = "com.vknxworks.JellyCtrl";

/// JELLYCTRL_TEST=1: a separate instance for testing (its own app ID and keyring items; point
/// XDG_DATA_HOME, XDG_CONFIG_HOME and XDG_CACHE_HOME at a temporary folder too). It never
/// touches the JellyCtrl you use or its sign-ins.
pub fn test_mode() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var_os("JELLYCTRL_TEST").is_some())
}

/// The application ID (also the keyring items' "application" attribute).
pub fn app_id() -> &'static str {
    if test_mode() { "com.vknxworks.JellyCtrl.Test" } else { APP_ID }
}

pub fn set_foreground(on: bool) {
    FOREGROUND.store(on, Ordering::SeqCst);
}

pub fn is_foreground() -> bool {
    FOREGROUND.load(Ordering::SeqCst)
}

/// Music or downloads keep JellyCtrl running with the window closed (Android's media and download services).
pub fn background_busy() -> bool {
    music::is_running() || data::downloads::busy()
}

fn main() -> gtk::glib::ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_env("JELLYCTRL_LOG").unwrap_or_else(|_| "warn,jellyctrl=info".into()))
        .init();
    let _ = rt::rt();
    let _ = gst::init();
    gio::resources_register_include!("jellyctrl.gresource").expect("bundled resources");
    let app = adw::Application::builder().application_id(app_id()).flags(gio::ApplicationFlags::HANDLES_OPEN | gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    app.connect_startup(|app| {
        let p = data::prefs::load();
        // For checking screens on a device: JELLYCTRL_THEME=light|dark|black overrides the setting.
        let theme = std::env::var("JELLYCTRL_THEME").unwrap_or(p.theme.clone());
        // Icons ship inside the binary, so the phone's icon theme needn't have them.
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::IconTheme::for_display(&display).add_resource_path("/com/vknxworks/JellyCtrl/icons");
        }
        theme::init("/com/vknxworks/JellyCtrl", &theme);
        theme::set_options(p.system_accent, p.reduce_transparency);
        // Music, a video or downloads keep the sign-in in memory while the app is locked.
        // The download list is read and unfinished downloads continue (also at login, --background).
        data::downloads::start();
        data::accounts::set_media_busy(|| music::is_running() || player::is_open() || data::downloads::busy());
        // The live connection for remote control and Watch together.
        data::socket::start();
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| a.quit());
        app.add_action(&quit);
        // A tapped notification or media control: "now-playing", "downloads", …
        let open = gio::SimpleAction::new("open", Some(gtk::glib::VariantTy::STRING));
        let a = app.clone();
        open.connect_activate(move |_, v| {
            if let Some(target) = v.and_then(|v| v.str().map(str::to_owned)) {
                activate(&a, true);
                if let Some(w) = ui::window::Window::current() {
                    ui::open_target(&w, &target);
                }
            }
        });
        app.add_action(&open);
    });
    app.connect_command_line(|app, cl| {
        let args: Vec<String> = cl.arguments().iter().map(|a| a.to_string_lossy().to_string()).collect();
        let background = args.iter().any(|a| a == "--background");
        activate(app, !background && !BACKGROUND.swap(false, Ordering::SeqCst));
        let files: Vec<gio::File> = args.iter().skip(1).filter(|a| !a.starts_with("--")).map(|a| cl.create_file_for_arg(a)).collect();
        if !files.is_empty() {
            app.open(&files, "");
        }
        0.into()
    });
    app.connect_activate(|app| activate(app, !BACKGROUND.swap(false, Ordering::SeqCst)));
    // jellyctrl://item?… from ArrCtrl ("Play in JellyCtrl").
    app.connect_open(|app, files, _| {
        activate(app, true);
        let Some(w) = ui::window::Window::current() else { return };
        for f in files {
            let uri = f.uri().to_string();
            if uri.to_lowercase().starts_with("jellyctrl:") {
                ui::links::open_external(&w, &uri);
            }
        }
    });
    let mut args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--background") {
        args.remove(i);
        BACKGROUND.store(true, Ordering::SeqCst);
    }
    app.run_with_args(&args)
}

fn activate(app: &adw::Application, show: bool) {
    if let Some(w) = ui::window::Window::current() {
        if show {
            w.present();
        }
        return;
    }
    let win = ui::window::Window::new(app);
    // Stay alive while the window is hidden (music, downloads); quits when nothing keeps it.
    std::mem::forget(app.hold());
    win.start();
    if show {
        win.present();
    }
    // With the window closed (or never opened, at login): quit once music and downloads are done.
    let a = app.clone();
    gtk::glib::timeout_add_seconds_local(20, move || {
        let visible = ui::window::Window::current().is_some_and(|w| w.widget().is_visible());
        if !visible && !background_busy() {
            a.quit();
            return gtk::glib::ControlFlow::Break;
        }
        gtk::glib::ControlFlow::Continue
    });
}
