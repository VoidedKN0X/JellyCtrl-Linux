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
            // (Its text, the initial, is its name otherwise.)
            b.reset_relation(gtk::AccessibleRelation::LabelledBy);
            b.update_property(&[gtk::accessible::Property::Label(t("You"))]);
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
    let h = adw::HeaderBar::builder().css_classes(["tab-top"]).build();
    h.set_show_title(false);
    h.pack_start(&gtk::Label::builder().label("JellyCtrl").css_classes(["ctrl-wordmark"]).margin_start(4).build());
    h.pack_end(&avatar_button(win));
    let cast = gtk::Button::builder().icon_name("video-display-symbolic").tooltip_text(t("Control another device")).css_classes(["square-button"]).valign(gtk::Align::Center).build();
    let w = win.clone();
    cast.connect_clicked(move |_| crate::ui::remote::open(&w));
    h.pack_end(&cast);
    h
}

/// The floating tab bar (CtrlBottomBar): a pill only as wide as its tabs, centred, in the see-through
/// bar tone with a thin edge and a soft shadow. The selected tab is a soft pill of a deeper accent tone
/// with its icon and name; the others show just their icon. A light tick on change.
fn tab_bar(stack: &adw::ViewStack, tabs: &[(&'static str, &'static str, &'static str)]) -> gtk::Box {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    bar.add_css_class("ctrl-tabbar");
    // Large text: the room goes to the name of the tab.
    if gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() > 98304 * 6 / 5) {
        bar.add_css_class("large");
    }
    bar.set_halign(gtk::Align::Center);
    let mut parts: Vec<(&'static str, gtk::Button, gtk::Label)> = vec![];
    for (name, title, icon_name) in tabs {
        let img = gtk::Image::builder().icon_name(*icon_name).pixel_size(20).build();
        // Shrinks (ellipsized) when a long name in large text would make the bar wider than the screen.
        let label = gtk::Label::builder().label(*title).css_classes(["ctrl-tab-label"]).ellipsize(gtk::pango::EllipsizeMode::End).build();
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        inner.set_halign(gtk::Align::Center);
        inner.append(&img);
        inner.append(&label);
        let b = gtk::Button::builder().child(&inner).css_classes(["ctrl-tab"]).tooltip_text(*title).build();
        b.update_property(&[gtk::accessible::Property::Label(title)]);
        let (st, n) = (stack.clone(), *name);
        b.connect_clicked(move |_| {
            if st.visible_child_name().as_deref() != Some(n) {
                crate::ui::widgets::haptic(crate::haptic::TOUCH);
            } else if let Some(page) = st.visible_child() {
                // The tab you are on: back to the top of its list.
                to_top(&page);
            }
            st.set_visible_child_name(n);
        });
        bar.append(&b);
        super::widgets::tab_fits(&bar, &label);
        parts.push((name, b, label));
    }
    let update = move |st: &adw::ViewStack| {
        let cur = st.visible_child_name();
        for (name, b, label) in &parts {
            let sel = cur.as_deref() == Some(*name);
            if sel {
                b.add_css_class("selected");
            } else {
                b.remove_css_class("selected");
            }
            label.set_visible(sel);
            b.set_has_tooltip(!sel);
        }
    };
    update(stack);
    stack.connect_visible_child_name_notify(update);
    bar
}

pub fn page(win: &Window) -> adw::NavigationPage {
    let stack = adw::ViewStack::new();
    // (Each tab as high as it needs to be, not as the highest of them.)
    stack.set_vhomogeneous(false);
    let tabs: [(&'static str, &'static str, &'static str); 3] = [
        ("home", t("Home"), "go-home-symbolic"),
        ("search", t("Search"), "system-search-symbolic"),
        ("library", t("Library"), "folder-videos-symbolic"),
    ];
    let mut headers = vec![];
    for (name, title, icon) in tabs.iter().copied() {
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
    let bar = tab_bar(&stack, &tabs);
    // The mini player sits just above the tab bar (it moves to the bottom of pushed screens).
    let bottom = crate::ui::through::vertical(10);
    bottom.set_valign(gtk::Align::End);
    let mini_slot = crate::ui::through::vertical(0);
    mini_slot.add_css_class("mini-slot-home");
    bottom.append(&mini_slot);
    // The bar floats over the page with the page blurred behind it (blurbar.rs).
    // What the bar blurs gets the page colour, so nothing sharp shows through the blur.
    stack.add_css_class("ctrl-blur-source");
    let side = if bar.has_css_class("large") { 8 } else { 20 };
    let bar = crate::ui::blurbar::BlurBar::new(&bar, &stack, 999.0, false);
    // The open tab's list scrolls under the bar: the bar follows it with the blur it has and blurs
    // again when it stops (blurbar v5 tracker), instead of a GPU round trip every frame.
    track_tab_list(&bar, &stack);
    bar.set_halign(gtk::Align::Center);
    // (Room around the bar, here and not in the CSS: a CSS margin lies inside the BlurBar, which would take the taps there.)
    bar.set_margin_start(side);
    bar.set_margin_end(side);
    bar.set_margin_bottom(12);
    bottom.append(&bar);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    overlay.add_overlay(&bottom);
    crate::ui::room::bar(win.widget(), &bottom);
    // JELLYCTRL_TEST_FRAMES=12 (test instances): after 12 s, scrolls the visible tab for 4 s and prints
    // the frame times (with or without blur: CTRL_BLUR=0).
    #[cfg(feature = "testhooks")]
    if crate::test_mode() {
        crate::ui::frametest::schedule(&stack, "JELLYCTRL_TEST_FRAMES");
    }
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
    if let Ok(t) = crate::hook!("JELLYCTRL_TAB") {
        stack.set_visible_child_name(&t);
    }
    if let Ok(p) = crate::hook!("JELLYCTRL_PAGE") {
        let w = win.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || crate::ui::open_target(&w, &p));
    }
    // JELLYCTRL_TEST_SOAK=<secs> (test builds): every few seconds the next tab or screen, for long runs.
    #[cfg(feature = "testhooks")]
    if crate::test_mode() {
        use crate::ui::soak::Step;
        use std::rc::Rc;
        let mut steps: Vec<Step> = vec![];
        for tab in ["home", "search", "library"] {
            let s = stack.clone();
            steps.push((tab, Rc::new(move || s.set_visible_child_name(tab))));
        }
        for p in ["item/m003", "library/lib1", "you", "settings", "item/m017", "favorites", "downloads", "home-layout", "menu/m005", "accounts", "item/m040", "library/lib2", "admin", "admin/sample-dash", "admin/sample-users", "admin/sample-user", "admin/sample-libraries", "admin/sample-tasks", "admin/sample-plugins", "admin/sample-catalog", "admin/sample-log", "admin/sample-devices", "admin/sample-keys", "admin/sample-activity", "admin/sample-metadata", "admin/sample", "admin/logs", "admin/config/network", "livetv", "livetv/guide", "livetv/recorded", "livetv/scheduled", "remote", "syncplay", "quick-connect", "signin", "music/m040/np", "now-playing"] {
            let (w, s) = (win.clone(), stack.clone());
            steps.push((p, Rc::new(move || {
                s.set_visible_child_name("home");
                crate::ui::open_target(&w, p);
            })));
        }
        crate::ui::soak::start(win.widget(), "JELLYCTRL_TEST_SOAK", "JELLYCTRL_TEST_FONT", steps);
    }
    adw::NavigationPage::builder().title("JellyCtrl").tag("home").child(&overlay).build()
}

/// The bar's blur follows the list of the open tab while it scrolls (blurbar v5 tracker).
fn track_tab_list(bar: &crate::ui::blurbar::BlurBar, stack: &adw::ViewStack) {
    let st = stack.downgrade();
    let cache: std::cell::RefCell<Option<(String, gtk::glib::WeakRef<gtk::ScrolledWindow>)>> = Default::default();
    bar.set_tracker(move || {
        let st = st.upgrade()?;
        let name = st.visible_child_name()?.to_string();
        let known = cache.borrow().as_ref().filter(|(n, _)| *n == name).and_then(|(_, w)| w.upgrade()).filter(|sw| sw.is_mapped());
        let sw = match known {
            Some(sw) => sw,
            None => {
                let sw = vertical_scroller(&st.visible_child()?)?;
                cache.replace(Some((name.clone(), sw.downgrade())));
                sw
            }
        };
        let key = name.bytes().fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
        Some((0.0, -sw.vadjustment().value(), key))
    });
}

/// The first list on screen that scrolls up and down in `w`.
fn vertical_scroller(w: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
    if let Some(sw) = w.downcast_ref::<gtk::ScrolledWindow>() {
        if sw.is_mapped() && sw.vscrollbar_policy() != gtk::PolicyType::Never {
            return Some(sw.clone());
        }
    }
    let mut c = w.first_child();
    while let Some(ch) = c {
        if ch.is_mapped() {
            if let Some(sw) = vertical_scroller(&ch) {
                return Some(sw);
            }
        }
        c = ch.next_sibling();
    }
    None
}

/// Scrolls the tab's main list back to its top (a tap on the tab that is already open): the first
/// scrolled list on screen under `page` that isn't at its top. Animated over a quarter of a second;
/// at once when animations are off or the way is long. At the top already: nothing happens.
fn to_top(page: &gtk::Widget) {
    use adw::prelude::*;
    let mut queue = std::collections::VecDeque::from([page.clone()]);
    while let Some(w) = queue.pop_front() {
        if !w.is_mapped() {
            continue;
        }
        if let Some(sc) = w.downcast_ref::<gtk::ScrolledWindow>() {
            let adj = sc.vadjustment();
            let from = adj.value();
            if from > adj.lower() {
                let animate = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations()) && from - adj.lower() < 20.0 * adj.page_size().max(1.0);
                if animate {
                    let (a2, to) = (adj.clone(), adj.lower());
                    let target = adw::CallbackAnimationTarget::new(move |v| a2.set_value(v));
                    adw::TimedAnimation::builder().widget(sc).value_from(from).value_to(to).duration(250).easing(adw::Easing::EaseOutCubic).target(&target).build().play();
                } else {
                    adj.set_value(adj.lower());
                }
                return;
            }
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            c = x.next_sibling();
            queue.push_back(x);
        }
    }
}
