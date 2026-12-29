// SPDX-License-Identifier: GPL-3.0-only
//! The one window: a navigation stack (tabs at the bottom, pushed screens on top), toasts, the
//! sign-in flow when there's no account yet, and the app lock watching when you leave and come back.

use crate::i18n::t;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

#[derive(Clone)]
pub struct Window(Rc<Inner>);

struct Inner {
    win: adw::ApplicationWindow,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    overlay: gtk::Overlay,
    tabs: RefCell<Option<adw::ViewStack>>,
    /// Where the mini player goes on pushed screens (under them) and on the tabs (above the tab bar).
    bottom_slot: gtk::Box,
    home_slot: RefCell<Option<gtk::glib::WeakRef<gtk::Box>>>,
    /// Whose library the home screen shows (rebuilt when the account changes).
    shown_account: RefCell<Option<String>>,
}

thread_local! {
    static CURRENT: RefCell<Option<Window>> = const { RefCell::new(None) };
}

impl Window {
    pub fn new(app: &adw::Application) -> Self {
        let nav = adw::NavigationView::new();
        let toasts = adw::ToastOverlay::new();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        nav.set_vexpand(true);
        column.append(&nav);
        let bottom_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bottom_slot.add_css_class("mini-slot");
        column.append(&bottom_slot);
        toasts.set_child(Some(&column));
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&toasts));
        let win = adw::ApplicationWindow::builder()
            .application(app)
            .title("JellyCtrl")
            .default_width(400)
            .default_height(800)
            .width_request(360)
            .height_request(120)
            .build();
        crate::ui::cover::install(&win, &overlay);
        crate::ui::calm::dialogs(&win);
        crate::ui::inview::pages(&win);
        crate::ui::touchtext::install(&win);
        crate::ui::room::only_with(&win, &bottom_slot);
        crate::rt::watch_touch(&win);
        // No text field takes the focus by itself (that pops up the phone's keyboard when a page
        // or tab opens): only after you touch the window or use its keys. A question that opens has its own field.
        {
            let touched = std::rc::Rc::new(std::cell::Cell::new(false));
            let click = gtk::GestureClick::new();
            click.set_propagation_phase(gtk::PropagationPhase::Capture);
            let t = touched.clone();
            click.connect_pressed(move |_, _, _, _| t.set(true));
            win.add_controller(click);
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            let t = touched.clone();
            keys.connect_key_pressed(move |_, _, _, _| {
                t.set(true);
                gtk::glib::Propagation::Proceed
            });
            win.add_controller(keys);
            win.connect_focus_widget_notify(move |w| {
                if !touched.get() && w.visible_dialog().is_none() && gtk::prelude::GtkWindowExt::focus(w).is_some_and(|f| f.is::<gtk::Text>()) {
                    gtk::prelude::GtkWindowExt::set_focus(w, None::<&gtk::Widget>);
                }
            });
        }
        // While music plays or downloads run, closing the window keeps them going in the background
        // (Android's media and download services).
        // Closed screens are freed (release.rs).
        crate::ui::release::watch(&win, &nav);
        win.connect_close_request(|w| {
            if crate::background_busy() {
                w.set_visible(false);
                crate::ui::lock::on_background();
                gtk::glib::Propagation::Stop
            } else {
                match w.application().and_downcast::<adw::Application>() {
                    Some(a) if !crate::quit(&a) => gtk::glib::Propagation::Stop,
                    _ => gtk::glib::Propagation::Proceed,
                }
            }
        });
        win.connect_is_active_notify(|w| {
            crate::set_foreground(w.is_active() || w.is_visible());
            if w.is_active() {
                crate::ui::lock::on_foreground();
            } else {
                crate::ui::lock::on_background();
            }
        });
        // The player's brightness only while JellyCtrl is in front.
        win.connect_is_active_notify(|w| crate::player::brightness::in_front(w.is_active() && crate::player::screen::on_screen()));
        win.connect_visible_notify(|w| crate::set_foreground(w.is_visible()));
        let this = Self(Rc::new(Inner { win, nav, toasts, overlay, tabs: RefCell::new(None), bottom_slot, home_slot: RefCell::new(None), shown_account: RefCell::new(None) }));
        CURRENT.with(|c| c.replace(Some(this.clone())));
        let w = this.clone();
        this.0.nav.connect_visible_page_notify(move |_| w.place_mini_player());
        this
    }

    pub fn current() -> Option<Window> {
        CURRENT.with(|c| c.borrow().clone())
    }
    pub fn present(&self) {
        // Locked before it's on the screen again, not once it is.
        crate::ui::lock::before_showing();
        self.0.win.present();
    }
    pub fn widget(&self) -> &adw::ApplicationWindow {
        &self.0.win
    }
    pub fn nav(&self) -> &adw::NavigationView {
        &self.0.nav
    }
    /// The layer over everything (the easter egg and the full-screen player play there).
    pub fn overlay(&self) -> &gtk::Overlay {
        &self.0.overlay
    }
    pub fn push(&self, p: &adw::NavigationPage) {
        self.0.nav.push(p);
    }
    pub fn pop(&self) {
        self.0.nav.pop();
    }
    /// Messages sit above the floating tab bar while the tabs show, not on it.
    fn lift_toasts(&self) {
        if self.0.nav.visible_page().and_then(|p| p.tag()).is_some_and(|t| t == "home") {
            self.0.toasts.add_css_class("above-bar");
        } else {
            self.0.toasts.remove_css_class("above-bar");
        }
    }
    pub fn toast(&self, t: &str) {
        // A long text wraps instead of being cut off at the edge of the message.
        let toast = adw::Toast::new("");
        // Fewer characters a line when the text is large, or the message is measured wider than the
        // screen, too low for its lines, and the first and last line are cut off.
        let chars = (30.0 * 98304.0 / gtk::Settings::default().map_or(98304, |s| s.gtk_xft_dpi()).max(98304) as f64) as i32;
        let label = gtk::Label::builder().label(t).wrap(t.chars().count() > chars as usize).wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(chars).justify(gtk::Justification::Center).build();
        toast.set_custom_title(Some(&label));
        toast.set_timeout(4);
        self.lift_toasts();
        self.0.toasts.add_toast(toast);
    }
    pub fn set_tabs(&self, s: Option<adw::ViewStack>) {
        self.0.tabs.replace(s);
    }
    /// Shows a main tab ("home", "search", "library"), closing pushed screens.
    pub fn select_tab(&self, name: &str) {
        self.0.nav.pop_to_tag("home");
        // Cloned out first: switching tabs runs handlers that may set the tabs again.
        let tabs = self.0.tabs.borrow().clone();
        if let Some(s) = tabs {
            s.set_visible_child_name(name);
        }
    }

    /// The home screen's place for the mini player, above the tab bar.
    pub fn set_home_mini_slot(&self, slot: &gtk::Box) {
        self.0.home_slot.replace(Some(slot.downgrade()));
        self.place_mini_player();
    }

    /// Puts the mini player above the tab bar on the tabs, under pushed screens, and nowhere on the
    /// Now playing screen, the video player and the lock screens.
    pub fn place_mini_player(&self) {
        let mini = crate::music::mini_player(self);
        let tag = self.0.nav.visible_page().and_then(|p| p.tag()).map(|t| t.to_string()).unwrap_or_default();
        let target: Option<gtk::Box> = match tag.as_str() {
            "home" => self.0.home_slot.borrow().as_ref().and_then(|w| w.upgrade()),
            "now-playing" | "lock" | "pin" | "blank" | "signin" => None,
            t if t.starts_with("player-") => None,
            _ => Some(self.0.bottom_slot.clone()),
        };
        let parent = mini.parent().and_downcast::<gtk::Box>();
        if parent.as_ref() == target.as_ref() {
            return;
        }
        if let Some(p) = parent {
            p.remove(&mini);
        }
        if let Some(t) = target {
            t.append(&mini);
        }
    }

    /// Builds the main screen for the account in use, or the sign-in flow when there is none, and
    /// the lock screen over it when the app lock is on and closed.
    pub fn start(&self) {
        if crate::data::lock::enabled() && !crate::data::lock::is_open() {
            // Nothing of the library is shown (or even fetched) while locked.
            self.0.shown_account.replace(None);
            self.0.nav.replace(&[blank()]);
            crate::ui::lock::lock_screen(self);
            return;
        }
        // The first screen waits for the keyring for a moment only: one that doesn't answer is no sign-out,
        // and `show_main` says so.
        if crate::data::accounts::list().is_empty() || crate::data::accounts::ask_keyring_first() {
            crate::data::accounts::activate_saved();
        }
        // For testing on a device: JELLYCTRL_SIGNIN="https://demo.jellyfin.org/stable|demo|" signs in
        // (address|user|password) when there's no account yet.
        #[cfg(feature = "testhooks")]
        if let Some(spec) = crate::hook!("JELLYCTRL_SIGNIN").ok().filter(|_| crate::data::accounts::list().is_empty()) {
            let parts: Vec<String> = spec.splitn(3, '|').map(str::to_string).collect();
            if parts.len() == 3 {
                let w = self.clone();
                crate::rt::spawn_local(async move {
                    let (url, user, pass) = (parts[0].clone(), parts[1].clone(), parts[2].clone());
                    // A test instance may use a plain-HTTP test server on this device (127.0.0.1).
                    if crate::test_mode() && url.starts_with("http://127.0.0.1:") {
                        crate::api::approve_cleartext(&url);
                    }
                    let device = crate::data::accounts::device_id_for(&url, &user);
                    let c = crate::data::accounts::anonymous_client(&url, Some(&device));
                    let r = crate::rt::run(async move {
                        let name = c.public_system_info().await.ok().and_then(|i| i.server_name).unwrap_or_else(|| "Jellyfin".into());
                        c.authenticate_by_name(&user, &pass).await.map(|a| (a, name))
                    })
                    .await;
                    match r.and_then(|(a, name)| crate::data::accounts::add_account(&url, &name, &a, &device)) {
                        Ok(_) => w.show_main(),
                        Err(e) => tracing::warn!("test sign-in failed: {}", crate::ui::util::humanize(&e)),
                    }
                });
            }
        }
        self.show_main();
    }

    /// After the lock screen: the library again (rebuilt if the account changed meanwhile).
    pub fn unlocked(&self) {
        let key = crate::data::accounts::active().map(|s| s.account.key());
        // Pages that were open stay as they were.
        if key.is_none() || *self.0.shown_account.borrow() != key || self.0.nav.find_page("home").is_none() {
            self.show_main();
        }
    }

    /// Asks the keyring again until it answers, then goes on as at the start.
    fn wait_for_keyring(&self) {
        thread_local! {
            static ASKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }
        if ASKING.with(|a| a.replace(true)) {
            return;
        }
        let w = self.clone();
        crate::rt::spawn_local(async move {
            loop {
                gtk::glib::timeout_future_seconds(3).await;
                let answers = crate::rt::run(async { tokio::task::spawn_blocking(crate::data::accounts::ask_keyring).await.unwrap_or(false) }).await;
                // (The lock screen came over it: unlocking goes on from there.)
                let mine = w.0.nav.visible_page().and_then(|p| p.tag()).is_some_and(|t| t == "waiting");
                if answers || !mine {
                    ASKING.with(|a| a.set(false));
                    if answers && mine {
                        crate::data::accounts::activate_saved();
                        w.show_main();
                    }
                    return;
                }
            }
        });
    }

    /// The home screen for the account in use, or the sign-in flow.
    pub fn show_main(&self) {
        let session = crate::data::accounts::active();
        self.0.shown_account.replace(session.as_ref().map(|s| s.account.key()));
        self.set_tabs(None);
        match session {
            Some(_) => self.0.nav.replace(&[crate::ui::home::page(self)]),
            None if crate::data::accounts::silent() && !crate::data::accounts::list().is_empty() => {
                self.0.nav.replace(&[waiting()]);
                self.wait_for_keyring();
            }
            None => self.0.nav.replace(&[crate::ui::signin::page(self, false)]),
        }
        crate::data::accounts::changed();
        tell_unreadable(self.widget());
        let me = self.clone();
        crate::saved::on_failure(move || {
            let now = me.widget().is_visible() && !(crate::data::lock::enabled() && !crate::data::lock::is_open());
            if now {
                me.toast(crate::i18n::t("This couldn't be saved. Is this phone's storage full?"));
            }
            now
        });
        crate::saved::later();
    }
}

/// The keyring doesn't answer, so the saved sign-ins can't be read: never the sign-in screen.
fn waiting() -> adw::NavigationPage {
    let s = crate::ui::widgets::empty_with_button(
        "system-lock-screen-symbolic",
        t("Your sign-in can't be read now"),
        Some(t("This phone's keyring isn't answering, and it keeps your sign-in. You're not signed out: JellyCtrl goes on by itself when the keyring answers.")),
        t("Try again"),
        crate::data::guard::ask_again,
    );
    adw::NavigationPage::builder().title("JellyCtrl").tag("waiting").child(&s).build()
}

fn blank() -> adw::NavigationPage {
    adw::NavigationPage::builder().title("JellyCtrl").tag("blank").child(&gtk::Box::new(gtk::Orientation::Vertical, 0)).build()
}

/// Says once what of the app's own files couldn't be read.
pub fn tell_unreadable(win: &impl IsA<gtk::Widget>) {
    // Behind the app lock the note stays where it is: unlocking calls this again.
    if win.as_ref().downcast_ref::<adw::ApplicationWindow>().is_some_and(crate::ui::cover::shown) {
        return;
    }
    crate::ui::unreadable::tell(win, &[
        (crate::data::accounts::path(), t("Saved sign-ins: an account may be missing. Sign in to it again.")),
        (crate::data::downloads::list_path(), t("Downloads: some may be missing in the list.")),
        (crate::data::downloads::progress_path(), t("What you watched offline: some positions may not reach the server.")),
        (crate::data::prefs::path(), t("Settings: some are back to what they were at the start. Check them.")),
        (crate::data::lock::lost_file(), t("App lock: what it saved was damaged, so the lock is off now. Set a PIN again, and sign in again where the app asks for it.")),
    ]);
}
