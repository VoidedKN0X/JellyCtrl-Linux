// SPDX-License-Identifier: GPL-3.0-only
//! JellyCtrl for Linux phones: your Jellyfin library, with a player that plays everything, on
//! GTK4/libadwaita.

/// A test or debug hook from the environment (`JELLYCTRL_PAGE`, …): only in builds with the
/// `testhooks` feature; release builds neither read nor contain them.
#[macro_export]
macro_rules! hook {
    ($name:literal) => {{
        #[cfg(feature = "testhooks")]
        let v = std::env::var($name);
        #[cfg(not(feature = "testhooks"))]
        let v: Result<String, std::env::VarError> = Err(std::env::VarError::NotPresent);
        v
    }};
}

mod api;
mod data;
mod direct;
mod haptic;
mod i18n;
mod intact;
mod music;
mod player;
mod rt;
mod saved;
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
    *T.get_or_init(|| hook!("JELLYCTRL_TEST").is_ok())
}

/// The application ID (also the keyring items' "application" attribute).
pub fn app_id() -> &'static str {
    #[cfg(feature = "testhooks")]
    if test_mode() {
        return "com.vknxworks.JellyCtrl.Test";
    }
    APP_ID
}

/// The command that starts JellyCtrl at login: the installed ~/.local/bin/jellyctrl when it's there
/// (never "/path (deleted)", which /proc/self/exe gives while an update replaces the binary).
pub fn exe_path() -> String {
    let installed = gtk::glib::home_dir().join(".local/bin/jellyctrl");
    if installed.is_file() && !test_mode() {
        return installed.display().to_string();
    }
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "jellyctrl".into());
    exe.strip_suffix(" (deleted)").unwrap_or(&exe).to_string()
}

pub fn set_foreground(on: bool) {
    if FOREGROUND.swap(on, Ordering::SeqCst) != on {
        data::socket::poke();
    }
}

pub fn is_foreground() -> bool {
    FOREGROUND.load(Ordering::SeqCst)
}

/// Music or downloads keep JellyCtrl running with the window closed (Android's media and download
/// services), unless "Run in the background" is off.
pub fn background_busy() -> bool {
    data::prefs::load().background && (music::is_running() || data::downloads::busy())
}

/// Ends the app. What plays stops first and the server still hears how far it was: the window goes at once, the app
/// when the last report is through (or takes too long). True: it ended right away.
pub fn quit(app: &adw::Application) -> bool {
    if let Some(p) = player::active() {
        p.close();
    }
    if music::is_running() {
        music::stop();
    }
    if data::reports::idle() {
        app.quit();
        return true;
    }
    let app = app.clone();
    rt::spawn_local(async move {
        if let Some(w) = ui::window::Window::current() {
            // Out of full screen first (a film was open): hidden before the phone answered to that, it came back
            // shifted when the app was opened again.
            for _ in 0..20 {
                if !w.widget().is_fullscreen() {
                    break;
                }
                gtk::glib::timeout_future(std::time::Duration::from_millis(20)).await;
            }
            w.widget().set_visible(false);
        }
        ui::lock::on_background();
        data::reports::finished().await;
        // (Opened again meanwhile: it stays.)
        if !ui::window::Window::current().is_some_and(|w| w.widget().is_visible()) {
            app.quit();
        }
    });
    false
}

/// How long a keyring (Secret Service) call may take before giving up, instead of hanging the
/// window when the keyring is locked and its prompt never shows.
pub const KEYRING_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// The keyring, opened and unlocked, or None after [KEYRING_WAIT].
pub async fn keyring_open() -> Option<oo7::Keyring> {
    let kr = tokio::time::timeout(KEYRING_WAIT, oo7::Keyring::new()).await.ok()?.ok()?;
    let _ = tokio::time::timeout(KEYRING_WAIT, kr.unlock()).await;
    Some(kr)
}

fn main() -> gtk::glib::ExitCode {
    // First of all: nothing else runs yet.
    direct::keep();
    tracing_subscriber::fmt()
        // Quiet by default: warnings and errors only (RUST_LOG=jellyctrl=debug for more).
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .init();
    data::guard::harden_process();
    // The app's own folders are for this user only (0700): what is in them can't be read by other
    // accounts on the phone, whatever each file's own permissions are.
    for base in [gtk::glib::user_config_dir(), gtk::glib::user_data_dir(), gtk::glib::user_cache_dir()] {
        let dir = base.join("jellyctrl");
        if dir.is_dir() {
            let _ = data::guard::private_dir(&dir);
        }
    }
    let _ = rt::rt();
    // How the lock's file is, before anything is written.
    data::lock::init();
    // "Forgot PIN?" that was cut off is finished before anything shows.
    data::reset::finish();
    // The app lock's state in the keyring and in the app's files are brought in line, off the start
    // path (it asks the keyring). A lock that was taken off by deleting a file comes back on.
    std::thread::spawn(|| {
        let turned_on = data::lock::reconcile();
        gtk::glib::MainContext::default().invoke(move || ui::lock::settled(turned_on));
    });
    gio::resources_register_include!("jellyctrl.gresource").expect("bundled resources");
    let app = adw::Application::builder().application_id(app_id()).flags(gio::ApplicationFlags::HANDLES_OPEN | gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    app.connect_startup(|app| {
        player::brightness::recover();
        // The phone locks its screen or goes to sleep: JellyCtrl locks with it.
        data::guard::on_screen_lock(|| {
            if data::lock::enabled() && data::lock::is_open() {
                ui::lock::lock_now();
            }
        });
        let p = data::prefs::load();
        // For checking screens on a device: JELLYCTRL_THEME=light|dark|black overrides the setting.
        let theme = hook!("JELLYCTRL_THEME").unwrap_or(p.theme.clone());
        // Icons ship inside the binary, so the phone's icon theme needn't have them.
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::IconTheme::for_display(&display).add_resource_path("/com/vknxworks/JellyCtrl/icons");
        }
        #[cfg(feature = "testhooks")]
        ui::soak::font("JELLYCTRL_TEST_FONT");
        theme::init("/com/vknxworks/JellyCtrl", &theme, p.wallpaper_colour, p.reduce_transparency);
        // Music, a video or downloads keep the sign-in in memory while the app is locked.
        // The download list is read and unfinished downloads continue (also at login, --background).
        data::downloads::start();
        data::accounts::set_media_busy(|| music::is_running() || player::is_open() || data::downloads::busy());
        // The live connection for remote control and Watch together.
        data::socket::start();
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| {
            crate::quit(&a);
        });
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
    let code = app.run_with_args(&args);
    // Closed with the player open: the brightness from before.
    player::brightness::restore();
    code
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
        if !visible && !background_busy() && quit(&a) {
            return gtk::glib::ControlFlow::Break;
        }
        gtk::glib::ControlFlow::Continue
    });
}
