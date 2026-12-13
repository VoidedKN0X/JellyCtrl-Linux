// SPDX-License-Identifier: GPL-3.0-only
//! Home, Search and Library on the floating tab bar, the mini player above it, and the top bar
//! with the remote-control button and your profile picture (AppRoot.kt, CtrlTopBar).

use adw::prelude::*;

use crate::data::accounts;
use crate::i18n::t;
use crate::ui::window::Window;

/// Your profile picture (or initials), top right on every main screen; opens You.
pub fn avatar_button(win: &Window) -> gtk::Widget {
    let b = gtk::Button::builder().tooltip_text(t("You")).css_classes(["square-button", "avatar-button"]).valign(gtk::Align::Center).build();
    let fill = {
        let b = b.clone();
        move || {
            let s = accounts::active();
            match s {
                Some(s) => {
                    let url = s.account.user_image_tag.as_deref().map(|tag| s.client.user_image_url(&s.account.user_id, Some(tag)));
                    let a = crate::ui::images::avatar(url.as_deref(), &s.account.user_name, 32);
                    b.set_child(Some(&a));
                }
                None => b.set_icon_name("avatar-default-symbolic"),
            }
        }
    };
    fill();
    accounts::watch(&b, fill);
    let w = win.clone();
    b.connect_clicked(move |_| crate::ui::you::open(&w));
    let o = gtk::Overlay::new();
    o.set_child(Some(&b));
    let badge = gtk::Box::builder().css_classes(["avatar-badge"]).halign(gtk::Align::End).valign(gtk::Align::End).can_target(false).build();
    o.add_overlay(&badge);
    o.upcast()
}

/// A header with the JellyCtrl wordmark, the remote-control button and the profile picture.
pub fn top_bar(win: &Window) -> adw::HeaderBar {
    let h = adw::HeaderBar::new();
    h.set_show_title(false);
    h.pack_start(&gtk::Label::builder().label("JellyCtrl").css_classes(["ctrl-wordmark"]).build());
    h.pack_end(&avatar_button(win));
    let cast = gtk::Button::builder().icon_name("video-display-symbolic").tooltip_text(t("Control another device")).css_classes(["square-button"]).valign(gtk::Align::Center).build();
    let w = win.clone();
    cast.connect_clicked(move |_| crate::ui::remote::open(&w));
    h.pack_end(&cast);
    h
}

pub fn page(win: &Window) -> adw::NavigationPage {
    let stack = adw::ViewStack::new();
    let tabs: [(&str, &str, &str); 3] = [
        ("home", t("Home"), "go-home-symbolic"),
        ("search", t("Search"), "system-search-symbolic"),
        ("library", t("Library"), "folder-videos-symbolic"),
    ];
    let mut headers = vec![];
    for (name, title, icon) in tabs {
        let h = top_bar(win);
        let content: gtk::Widget = match name {
            "home" => crate::ui::home_tab::tab(win),
            "search" => crate::ui::search::tab(win),
            _ => crate::ui::library::libraries_tab(win),
        };
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&h);
        tv.set_content(Some(&content));
        stack.add_titled_with_icon(&tv, Some(name), title, icon);
        headers.push(h);
    }
    let switcher = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Narrow).build();
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bar.add_css_class("ctrl-tabbar");
    bar.set_halign(gtk::Align::Center);
    bar.append(&switcher);
    // The mini player sits just above the tab bar (it moves to the bottom of pushed screens).
    let bottom = gtk::Box::new(gtk::Orientation::Vertical, 10);
    bottom.set_valign(gtk::Align::End);
    let mini_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
    mini_slot.add_css_class("mini-slot-home");
    bottom.append(&mini_slot);
    bottom.append(&bar);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    overlay.add_overlay(&bottom);
    // Tablets and foldables: the tabs move to the header, the floating bar goes.
    let wide = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MinWidth, 700.0, adw::LengthUnit::Sp));
    wide.add_setter(&bar, "visible", Some(&false.to_value()));
    for h in &headers {
        let top = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).visible(false).build();
        h.set_title_widget(Some(&top));
        h.set_show_title(true);
        wide.add_setter(&top, "visible", Some(&true.to_value()));
    }
    win.widget().add_breakpoint(wide);
    win.set_tabs(Some(stack.clone()));
    win.set_home_mini_slot(&mini_slot);
    // For checking screens on a device: JELLYCTRL_TAB=search, JELLYCTRL_PAGE=you|settings|item/<id>|…
    if let Ok(t) = std::env::var("JELLYCTRL_TAB") {
        stack.set_visible_child_name(&t);
    }
    if let Ok(p) = std::env::var("JELLYCTRL_PAGE") {
        let w = win.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || crate::ui::open_target(&w, &p));
    }
    adw::NavigationPage::builder().title("JellyCtrl").tag("home").child(&overlay).build()
}
