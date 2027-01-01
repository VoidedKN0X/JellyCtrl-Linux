// SPDX-License-Identifier: GPL-3.0-only
//! Ctrl building blocks shared by every screen (Ui.kt, Ctrl.kt, Cards.kt): pages with a header,
//! groups of rows with a label and footer, switches, choices, confirmations, empty and error states,
//! chips, progress bars and the server chips.

use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::i18n::t;
use crate::rt;
use crate::ui::window::Window;

/// Space under a tab's content for the floating tab bar.
const BOTTOM_CLEARANCE: i32 = 88;

/// The room under a tab's content: `extra`, the floating tab bar, and the mini player while there is one (it lay on the last row).
pub fn clear_of_bars(body: &gtk::Box, extra: i32) {
    let weak = body.downgrade();
    let set = move |playing: bool| {
        if let Some(b) = weak.upgrade() {
            b.set_margin_bottom(extra + BOTTOM_CLEARANCE + if playing { crate::music::mini_height() + 8 } else { 0 });
        }
    };
    set(crate::music::state().has_media());
    crate::music::watch(body, move |s| set(s.has_media()));
}

/// An [empty] or [error_view] on a tab: its last line and its buttons can be scrolled out from under the floating bars.
pub fn above_bars(p: adw::StatusPage) -> adw::StatusPage {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    if let Some(c) = p.child() {
        p.set_child(None::<&gtk::Widget>);
        b.append(&c);
    }
    clear_of_bars(&b, -24);
    p.set_child(Some(&b));
    p
}

/// The top bar of a sheet. A title that doesn't fit on one line (large text, a long name) wraps instead of being cut off.
pub fn sheet_bar(title: &str) -> adw::HeaderBar {
    let l = gtk::Label::builder().label(title).max_width_chars(40).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).justify(gtk::Justification::Center).css_classes(["title"]).valign(gtk::Align::Center).build();
    let holder = title_slot::Slot::default();
    l.set_parent(&holder);
    adw::HeaderBar::builder().title_widget(&holder).build()
}

// ---------------------------------------------------------------- pages

/// A pushed screen: Android's sub top bar (square back button, the title on the left), `content`
/// below (put it in [scroll] yourself when it should scroll). Returns the page and its header (for
/// actions: pack_end).
pub fn page(title: &str, content: &impl IsA<gtk::Widget>) -> (adw::NavigationPage, adw::HeaderBar) {
    let header = back_bar(title);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(content));
    (adw::NavigationPage::builder().title(if title.is_empty() { "JellyCtrl" } else { title }).child(&tv).build(), header)
}

/// Around the title of a top bar. The bar asks how wide the title must be at the bar's height; the answer was the whole
/// second line, so that a wide title lay under the button at the other end. Here it only hears what fits beside it.
mod title_slot {
    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct Imp;

    #[glib::object_subclass]
    impl ObjectSubclass for Imp {
        const NAME: &'static str = "CtrlTitleSlot";
        type Type = Slot;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Imp {
        fn dispose(&self) {
            while let Some(c) = self.obj().first_child() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for Imp {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, o: gtk::Orientation, size: i32) -> (i32, i32, i32, i32) {
            let Some(l) = self.obj().first_child().filter(|l| l.should_layout()) else { return (0, 0, -1, -1) };
            let (min, natural, ..) = l.measure(o, if o == gtk::Orientation::Horizontal { -1 } else { size });
            (min, natural, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            if let Some(l) = self.obj().first_child().filter(|l| l.should_layout()) {
                l.allocate(width, height, -1, None);
            }
        }
    }

    glib::wrapper! {
        pub struct Slot(ObjectSubclass<Imp>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
    }

    impl Default for Slot {
        fn default() -> Self {
            glib::Object::new()
        }
    }
}

/// Smaller letters when the widest word of `l` is wider than `room`.
pub fn word_fits(l: &gtk::Label, room: i32) {
    l.set_attributes(None);
    l.set_wrap_mode(gtk::pango::WrapMode::Word);
    let mut scale = 1.0;
    for _ in 0..3 {
        let word = l.measure(gtk::Orientation::Horizontal, -1).0;
        if word <= room || room <= 0 {
            break;
        }
        scale = f64::max(scale * room as f64 / word as f64 * 0.98, 0.65);
        let small = gtk::pango::AttrList::new();
        small.insert(gtk::pango::AttrFloat::new_scale(scale));
        l.set_attributes(Some(&small));
    }
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
}

/// The name in the tab bar's pill: smaller letters when the bar, with the icons beside it, would be wider than the window.
pub fn tab_fits(bar: &gtk::Box, name: &gtk::Label) {
    let bar = bar.downgrade();
    crate::ui::fit::when_sized(name, move |l, width| {
        let Some(bar) = bar.upgrade() else { return };
        l.set_attributes(None);
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        let wide = |w: &gtk::Widget| w.measure(gtk::Orientation::Horizontal, -1).0;
        word_fits(l, width - 52 - (wide(bar.upcast_ref()) - wide(l.upcast_ref())));
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    });
}

/// At large text, a long name of a field stands above it, with as many lines as it needs. Before the field is
/// added to `list`.
///
/// The name is the header of its row: a row of its own between the fields made Tab skip them.
pub fn name_above(list: &gtk::ListBox, e: &impl IsA<adw::EntryRow>) {
    const NAMED: &str = "field ";
    let e: &adw::EntryRow = e.as_ref();
    e.set_widget_name(&format!("{NAMED}{}", e.title()));
    list.set_header_func(|row, _| {
        let name = row.widget_name();
        let (Some(name), None) = (name.strip_prefix(NAMED), row.header()) else { return };
        let l = text(name, &["dim-label"]);
        l.set_use_markup(row.downcast_ref::<adw::EntryRow>().is_some_and(|e| e.uses_markup()));
        l.set_margin_top(10);
        l.set_margin_start(12);
        l.set_margin_end(12);
        row.set_header(Some(&l));
    });
    let name = e.title();
    let plain = gtk::pango::parse_markup(&name, '\0').ok().filter(|_| e.uses_markup()).map(|(_, t, _)| t);
    // (Only after this: an empty title empties the name that is read out as well.)
    e.set_title("");
    e.upcast_ref::<gtk::ListBoxRow>().update_property(&[gtk::accessible::Property::Label(plain.as_ref().unwrap_or(&name))]);
    said_as(e, plain.as_ref().unwrap_or(&name));
}

/// Another name for a field, wherever it stands now: in the field or above it ([name_above]).
pub fn rename(e: &adw::EntryRow, name: &str) {
    match e.header().and_downcast::<gtk::Label>() {
        Some(above) if e.title().is_empty() => {
            above.set_label(&glib::markup_escape_text(name));
            e.upcast_ref::<gtk::ListBoxRow>().update_property(&[gtk::accessible::Property::Label(name)]);
            said_as(e, name);
        }
        _ => e.set_title(&glib::markup_escape_text(name)),
    }
}

/// The name of a field for a screen reader, where the field shows it as a hint only, or above it.
pub fn said_as(e: &impl IsA<gtk::Editable>, name: &str) {
    let e: &gtk::Editable = e.as_ref();
    // (An entry has the focus itself; in an entry row it is the text in it, named by a label that may be empty.)
    e.update_property(&[gtk::accessible::Property::Label(name)]);
    if let Some(typed) = e.delegate().and_downcast::<gtk::Text>() {
        typed.reset_relation(gtk::AccessibleRelation::LabelledBy);
        typed.update_property(&[gtk::accessible::Property::Label(name)]);
    }
}

/// The name of a field gets smaller letters when it is wider than the field.
pub fn name_fits(e: &impl IsA<adw::EntryRow>) {
    fn names(w: &gtk::Widget, title: &str, found: &mut Vec<gtk::Label>) {
        let mut c = w.first_child();
        while let Some(ch) = c {
            match ch.downcast_ref::<gtk::Label>() {
                Some(l) if l.text() == title => found.push(l.clone()),
                _ => names(&ch, title, found),
            }
            c = ch.next_sibling();
        }
    }
    let mut found = vec![];
    let e: &adw::EntryRow = e.as_ref();
    names(e.upcast_ref(), &e.title(), &mut found);
    for l in found {
        crate::ui::fit::when_sized(&l, |l, _| {
            let l = l.clone();
            glib::idle_add_local_once(move || {
                // (The pencil stands in the same box: the typed text has the room beside it, and so has the name.)
                let text = l.parent().and_then(|p| std::iter::successors(p.first_child(), |c| c.next_sibling()).find(|c| c.is::<gtk::Text>()));
                let room = text.or(l.parent()).map_or(0, |w| w.width());
                l.set_attributes(None);
                l.set_ellipsize(gtk::pango::EllipsizeMode::None);
                let whole = l.measure(gtk::Orientation::Horizontal, -1).1;
                l.set_ellipsize(gtk::pango::EllipsizeMode::End);
                if room > 0 && whole > room {
                    let small = gtk::pango::AttrList::new();
                    small.insert(gtk::pango::AttrFloat::new_scale(f64::max(room as f64 / whole as f64 * 0.97, 0.65)));
                    l.set_attributes(Some(&small));
                }
            });
        });
    }
}

/// The title of a top bar: up to three lines at large text, two else, then "…". A word that alone is wider than the room
/// the buttons leave gets smaller letters first, and breaks only when they'd be too small. `bar`: what stands in the bar.
fn title_fits(title: &gtk::Label, bar: &adw::HeaderBar) {
    fn fit(l: &gtk::Label, room: i32) {
        use gtk::pango::{AttrFloat, AttrList, EllipsizeMode, WrapMode};
        l.set_attributes(None);
        if room <= 0 {
            return;
        }
        l.set_lines(if gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() > 98304) { 3 } else { 2 });
        l.set_ellipsize(EllipsizeMode::None);
        l.set_wrap_mode(WrapMode::Word);
        let mut scale = 1.0;
        for _ in 0..3 {
            let word = l.measure(gtk::Orientation::Horizontal, -1).0;
            if word <= room {
                break;
            }
            scale = f64::max(scale * room as f64 / word as f64 * 0.98, 0.65);
            let small = AttrList::new();
            small.insert(AttrFloat::new_scale(scale));
            l.set_attributes(Some(&small));
        }
        l.set_wrap_mode(WrapMode::WordChar);
        l.set_ellipsize(EllipsizeMode::End);
    }
    // (The bar's own padding, and the gaps between what stands in it.)
    fn beside(l: &gtk::Label, bar: &adw::HeaderBar) -> i32 {
        fn walk(w: &gtk::Widget, title: &gtk::Widget) -> i32 {
            if w == title || !w.is_visible() {
                return 0;
            }
            if w.is::<gtk::Button>() || w.is::<gtk::MenuButton>() {
                return w.measure(gtk::Orientation::Horizontal, -1).1 + 7;
            }
            let (mut sum, mut c) = (0, w.first_child());
            while let Some(x) = c {
                sum += walk(&x, title);
                c = x.next_sibling();
            }
            sum
        }
        walk(bar.upcast_ref(), l.upcast_ref()) + 40
    }
    let b = bar.downgrade();
    let again = move |l: &gtk::Label, width: i32| {
        if let Some(b) = b.upgrade().filter(|_| width > 0) {
            fit(l, width - beside(l, &b));
        }
    };
    let b2 = again.clone();
    crate::ui::fit::when_sized(title, move |l, width| again(l, width));
    title.connect_label_notify(move |l| {
        if l.is_mapped() {
            b2(l, l.root().map_or(0, |r| r.width()));
        }
    });
}

/// The top bar of a pushed screen (CtrlSubTopBar): a 44 square back button with a thin edge, then
/// the title in bold on the left; actions go on the right (pack_end). The back button hides on the
/// first page (nothing to go back to).
pub fn back_bar(title: &str) -> adw::HeaderBar {
    let hb = adw::HeaderBar::builder().show_back_button(false).show_start_title_buttons(false).show_end_title_buttons(false).css_classes(["ctrl-backbar"]).build();
    hb.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
    let back = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text(t("Back")).css_classes(["square-button"]).valign(gtk::Align::Center).action_name("navigation.pop").build();
    hb.pack_start(&back);
    if !title.is_empty() {
        let tl = gtk::Label::builder().label(title).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["back-title"]).valign(gtk::Align::Center).build();
        let holder = title_slot::Slot::default();
        tl.set_parent(&holder);
        hb.pack_start(&holder);
        title_fits(&tl, &hb);
    }
    hb.connect_map(move |hb| {
        let page = hb.ancestor(adw::NavigationPage::static_type()).and_downcast::<adw::NavigationPage>();
        let nav = hb.ancestor(adw::NavigationView::static_type()).and_downcast::<adw::NavigationView>();
        let can = match (page, nav) {
            (Some(p), Some(n)) => n.previous_page(&p).is_some(),
            _ => true,
        };
        back.set_visible(can);
    });
    hb
}

/// A light tick through feedbackd, like Android's haptic feedback (switches, the tab bar).
pub fn haptic(event: &'static str) {
    crate::haptic::haptic(crate::app_id(), event);
}

/// A vertical box in a scrolled, width-clamped column (the usual screen body).
pub fn scroll(body: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::builder().maximum_size(720).tightening_threshold(560).child(body).build();
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&clamp).build()
}

/// A vertical box for a screen body, with the usual bottom padding.
pub fn column() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.set_margin_bottom(24);
    b
}

/// Big tab title ("Movies").
pub fn tab_title(win: &crate::ui::window::Window, text: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).css_classes(["tab-title"]).build();
    crate::ui::room::only_with(win.widget(), &l);
    l
}

/// Mono, upper-case section label in the muted colour.
pub fn label(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text.to_uppercase()).xalign(0.0).css_classes(["ctrl-label"]).ellipsize(gtk::pango::EllipsizeMode::End).build()
}

// ---------------------------------------------------------------- groups and rows

/// A group of rows: optional label above, a rounded list, optional footer below.
#[derive(Clone)]
pub struct Group {
    pub root: gtk::Box,
    pub list: gtk::ListBox,
    footer: gtk::Label,
}

impl Group {
    pub fn new(title: Option<&str>) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let title_l = label(title.unwrap_or(""));
        title_l.add_css_class("group-title");
        title_l.set_wrap(true);
        title_l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        title_l.set_natural_wrap_mode(gtk::NaturalWrapMode::None);
        title_l.set_lines(3);
        title_l.set_visible(title.is_some());
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        list.add_css_class("group-body");
        let footer = gtk::Label::builder().wrap(true).xalign(0.0).css_classes(["group-footer"]).visible(false).build();
        root.append(&title_l);
        root.append(&list);
        root.append(&footer);
        root.set_margin_top(if title.is_some() { 0 } else { 14 });
        Self { root, list, footer }
    }
    pub fn with_footer(self, text: &str) -> Self {
        self.set_footer(Some(text));
        self
    }
    pub fn set_footer(&self, text: Option<&str>) {
        self.footer.set_label(text.unwrap_or(""));
        self.footer.set_visible(text.is_some_and(|t| !t.is_empty()));
    }
    /// Adds a row (any widget).
    pub fn add(&self, w: &impl IsA<gtk::Widget>) {
        self.list.append(w);
    }
    pub fn is_empty(&self) -> bool {
        self.list.first_child().is_none()
    }
    /// Hides the whole group (label, list and footer).
    pub fn set_visible(&self, v: bool) {
        self.root.set_visible(v);
    }
}

/// A row's icon in its small rounded tile (GroupRow: 36, corners 12, the raised tone, icon 18).
pub fn row_tile(name: &str) -> gtk::Image {
    let i = gtk::Image::from_icon_name(name);
    i.add_css_class("row-tile");
    i.set_valign(gtk::Align::Center);
    i
}

fn prefix_icon(row: &adw::ActionRow, icon: Option<&str>) {
    if let Some(i) = icon {
        row.add_prefix(&row_tile(i));
    }
}

/// For a row whose description comes from a server or a file: that one may be a page long, so it ends after twelve lines.
pub fn at_most_12(r: &adw::ActionRow) {
    if large_text() {
        r.set_subtitle_lines(12);
    }
}

/// Text so large (above 1.35 times) that what stands side by side goes under each other, and a longer text gets the lines it needs.
pub fn large_text() -> bool {
    gtk::Settings::default().map_or(98304, |s| s.gtk_xft_dpi()) > 98304 * 27 / 20
}

/// Two buttons stand side by side where their whole words fit next to each other, and below each other where they don't
/// (large text, longer languages). `outer`: the margins beside them.
pub fn side_by_side(b: &gtk::Box, outer: i32) {
    // (Below each other until the width is known: side by side they could ask for more than the screen.)
    if gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() > 98304) {
        b.set_orientation(gtk::Orientation::Vertical);
    }
    crate::ui::fit::when_sized(b, move |b, width| {
        b.set_orientation(gtk::Orientation::Horizontal);
        if b.measure(gtk::Orientation::Horizontal, -1).1 > width - outer {
            b.set_orientation(gtk::Orientation::Vertical);
        }
    });
}

/// A row with a title and optional subtitle and icon. Not tappable.
pub fn row(title: &str, subtitle: Option<&str>, icon: Option<&str>) -> adw::ActionRow {
    let r = adw::ActionRow::builder().title(glib::markup_escape_text(title)).build();
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        r.set_subtitle(&glib::markup_escape_text(s));
    }
    r.set_subtitle_lines(if large_text() { 0 } else { 4 });
    prefix_icon(&r, icon);
    r
}

/// A tappable row with a chevron.
pub fn nav_row(title: &str, subtitle: Option<&str>, icon: Option<&str>, on: impl Fn() + 'static) -> adw::ActionRow {
    let r = row(title, subtitle, icon);
    r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    r.set_activatable(true);
    r.connect_activated(move |_| on());
    r
}

/// A tappable row without a chevron.
pub fn button_row(title: &str, subtitle: Option<&str>, icon: Option<&str>, on: impl Fn() + 'static) -> adw::ActionRow {
    let r = row(title, subtitle, icon);
    r.set_activatable(true);
    r.connect_activated(move |_| on());
    r
}

/// A switch row; `on` gets the new value when you flip it.
pub fn switch_row(title: &str, subtitle: Option<&str>, icon: Option<&str>, active: bool, on: impl Fn(bool) + 'static) -> adw::SwitchRow {
    let r = adw::SwitchRow::builder().title(glib::markup_escape_text(title)).active(active).build();
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        r.set_subtitle(&glib::markup_escape_text(s));
    }
    if let Some(i) = icon {
        r.add_prefix(&row_tile(i));
    }
    r.connect_active_notify(move |r| {
        // A light tick when flipped, like the system switches (islandToggle).
        haptic(if r.is_active() { crate::haptic::ON } else { crate::haptic::OFF });
        on(r.is_active())
    });
    r
}

/// A row showing the current choice; tapping it opens [choose].
pub fn choice_row<T: Clone + PartialEq + 'static>(win: &Window, title: &str, icon: Option<&str>, options: Vec<(T, String)>, selected: T, on: impl Fn(T) + 'static) -> adw::ActionRow {
    let current = options.iter().find(|(v, _)| *v == selected).map(|(_, l)| l.clone()).unwrap_or_default();
    let r = row(title, Some(&current), icon);
    r.add_suffix(&gtk::Image::from_icon_name("pan-down-symbolic"));
    r.set_activatable(true);
    let state = Rc::new(RefCell::new(selected));
    let on = Rc::new(on);
    let (w, t2) = (win.clone(), title.to_string());
    r.connect_activated(move |row| {
        let (row, state, on, options) = (row.clone(), state.clone(), on.clone(), options.clone());
        let sel = state.borrow().clone();
        choose(&w, &t2, None, options.clone(), Some(sel), move |v| {
            row.set_subtitle(&glib::markup_escape_text(&options.iter().find(|(x, _)| *x == v).map(|(_, l)| l.clone()).unwrap_or_default()));
            state.replace(v.clone());
            on(v);
        });
    });
    r
}

// ---------------------------------------------------------------- dialogs

/// A bottom sheet / dialog listing `options`; the chosen one goes to `on` (ChoiceSheet).
pub fn choose<T: Clone + PartialEq + 'static>(win: &Window, title: &str, body: Option<&str>, options: Vec<(T, String)>, selected: Option<T>, on: impl Fn(T) + 'static) {
    let d = adw::Dialog::builder().title(title).content_width(420).build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let on = Rc::new(on);
    let mut group: Option<gtk::CheckButton> = None;
    for (v, l) in options {
        let r = adw::ActionRow::builder().title(glib::markup_escape_text(&l)).activatable(true).build();
        let check = gtk::CheckButton::new();
        if let Some(g) = &group {
            check.set_group(Some(g));
        } else {
            group = Some(check.clone());
        }
        check.set_active(selected.as_ref() == Some(&v));
        check.set_can_target(false);
        r.add_prefix(&check);
        let (d, on) = (d.clone(), on.clone());
        r.connect_activated(move |_| {
            d.close();
            on(v.clone());
        });
        list.append(&r);
    }
    let body_box = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body_box.set_margin_start(12);
    body_box.set_margin_end(12);
    body_box.set_margin_bottom(18);
    if let Some(b) = body {
        body_box.append(&gtk::Label::builder().label(b).wrap(true).xalign(0.0).css_classes(["dim-label"]).build());
    }
    body_box.append(&list);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(560).child(&body_box).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&sheet_bar(title));
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

/// The buttons of a question show their whole text, on two lines when it's long in large text.
pub fn whole_buttons(w: &gtk::Widget) {
    if let Some(l) = w.downcast_ref::<gtk::Button>().and_then(|b| b.child()).and_downcast::<gtk::Label>() {
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        l.set_wrap(true);
        l.set_justify(gtk::Justification::Center);
        // (The dialog counts with one line: the room for a second one is asked for when its width is known.)
        l.add_tick_callback(|l, _| {
            if l.width() == 0 {
                return gtk::glib::ControlFlow::Continue;
            }
            l.set_height_request(-1); // (what was asked for a longer text)
            l.set_height_request(l.measure(gtk::Orientation::Vertical, l.width()).1);
            gtk::glib::ControlFlow::Break
        });
        return;
    }
    let mut c = w.first_child();
    while let Some(ch) = c {
        whole_buttons(&ch);
        c = ch.next_sibling();
    }
}

/// Asks before doing something. `destructive` paints the confirm button red.
pub fn confirm(win: &Window, title: &str, body: Option<&str>, confirm_label: &str, destructive: bool, on: impl Fn() + 'static) {
    let d = adw::AlertDialog::new(Some(title), body);
    d.add_responses(&[("cancel", t("Cancel")), ("ok", confirm_label)]);
    d.set_response_appearance("ok", if destructive { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested });
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            on();
        }
    });
    d.present(Some(win.widget()));
}

/// Asks for a line of text.
pub fn prompt(win: &Window, title: &str, body: Option<&str>, initial: &str, placeholder: &str, confirm_label: &str, purpose: gtk::InputPurpose, on: impl Fn(String) + 'static) {
    let d = adw::AlertDialog::new(Some(title), body);
    let e = gtk::Entry::builder().text(initial).placeholder_text(placeholder).input_purpose(purpose).activates_default(true).build();
    crate::ui::hint::fits(&e);
    crate::ui::widgets::said_as(&e, title);
    d.set_extra_child(Some(&e));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", confirm_label)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let e2 = e.clone();
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            on(e2.text().to_string());
        }
    });
    d.present(Some(win.widget()));
    e.grab_focus();
}

// ---------------------------------------------------------------- states

/// A centred message with an icon and optional button (MessageView).
pub fn empty(icon: &str, title: &str, body: Option<&str>) -> adw::StatusPage {
    let s = adw::StatusPage::builder().icon_name(icon).title(title).build();
    if let Some(b) = body {
        s.set_description(Some(&glib::markup_escape_text(b)));
    }
    s.add_css_class("compact");
    s
}

/// An [empty] for a page that scrolls: as tall as its text. By itself it would shrink to its icon when there is little height.
pub fn as_tall_as_text(p: adw::StatusPage) -> adw::StatusPage {
    if let Some(inner) = p.first_child().and_downcast::<gtk::ScrolledWindow>() {
        inner.set_vscrollbar_policy(gtk::PolicyType::Never);
    }
    p
}

pub fn empty_with_button(icon: &str, title: &str, body: Option<&str>, button: &str, on: impl Fn() + 'static) -> adw::StatusPage {
    let s = empty(icon, title, body);
    let b = gtk::Button::builder().label(button).halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build();
    crate::ui::fit::button(&b);
    b.connect_clicked(move |_| on());
    s.set_child(Some(&b));
    s
}

pub fn loading() -> gtk::Widget {
    let s = adw::Spinner::new();
    s.set_size_request(40, 40);
    s.set_halign(gtk::Align::Center);
    s.set_valign(gtk::Align::Center);
    s.set_vexpand(true);
    s.set_margin_top(40);
    s.set_margin_bottom(40);
    s.upcast()
}

/// "Couldn't load this" with the reason and a Retry button; with "Sign in again" when the server refused the sign-in.
pub fn error_view(err: &anyhow::Error, retry: impl Fn() + 'static) -> adw::StatusPage {
    let retry = move || {
        crate::api::ask_again();
        retry();
    };
    let page = empty_with_button("dialog-warning-symbolic", t("Couldn't load this"), Some(&crate::ui::util::humanize(err)), t("Retry"), retry);
    if crate::ui::util::is_unauthorized(err) {
        if let Some(b) = page.child() {
            page.set_child(None::<&gtk::Widget>);
            let both = gtk::Box::new(gtk::Orientation::Vertical, 10);
            let again = gtk::Button::builder().label(t("Sign in again")).halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build();
            crate::ui::fit::button(&again);
            again.connect_clicked(|_| {
                if let Some(w) = crate::ui::window::Window::current() {
                    crate::ui::signin::open_add(&w);
                }
            });
            b.remove_css_class("suggested-action");
            both.append(&again);
            both.append(&b);
            page.set_child(Some(&both));
        }
    }
    page
}

/// A screen area that is loading, failed, or shows content. `load` runs on Tokio; `show` builds the
/// content on the main loop. Call [Loader::reload] again to refresh.
pub struct Loader<T: Send + 'static> {
    pub stack: gtk::Stack,
    load: Rc<dyn Fn() -> std::pin::Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send>>>,
    show: Rc<dyn Fn(T) -> gtk::Widget>,
    quiet: std::cell::Cell<bool>,
    /// The content of a tab: the floating bars lie over it.
    pub in_tab: std::cell::Cell<bool>,
}

impl<T: Send + 'static> Loader<T> {
    pub fn new<F, Fut, S>(load: F, show: S) -> Rc<Self>
    where
        F: Fn() -> Fut + 'static,
        Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
        S: Fn(T) -> gtk::Widget + 'static,
    {
        let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).transition_type(gtk::StackTransitionType::Crossfade).build();
        stack.add_named(&loading(), Some("loading"));
        let me = Rc::new(Self { stack, load: Rc::new(move || Box::pin(load())), show: Rc::new(show), quiet: std::cell::Cell::new(false), in_tab: std::cell::Cell::new(false) });
        me.reload();
        me
    }

    /// Loads again; keeps the current content on screen while it loads (no spinner) once shown.
    pub fn reload(self: &Rc<Self>) {
        let fut = (self.load)();
        let me = self.clone();
        if self.stack.child_by_name("content").is_none() || !self.quiet.get() {
            if self.stack.child_by_name("content").is_none() {
                self.stack.set_visible_child_name("loading");
            }
        }
        rt::spawn_local(async move {
            let r = rt::run(fut).await;
            rt::finger_up().await;
            me.quiet.set(true);
            match r {
                Ok(v) => {
                    let w = (me.show)(v);
                    if let Some(old) = me.stack.child_by_name("content") {
                        me.stack.remove(&old);
                    }
                    me.stack.add_named(&w, Some("content"));
                    me.stack.set_visible_child_name("content");
                }
                Err(e) => {
                    if let Some(old) = me.stack.child_by_name("error") {
                        me.stack.remove(&old);
                    }
                    let m2 = me.clone();
                    let v = error_view(&e, move || m2.reload());
                    let v = if me.in_tab.get() { above_bars(v) } else { v };
                    me.stack.add_named(&v, Some("error"));
                    me.stack.set_visible_child_name("error");
                }
            }
        });
    }
}

// ---------------------------------------------------------------- small pieces

/// A 6px progress bar; `kind` "" (light), "accent", "error" or "warning".
pub fn progress(fraction: f64, kind: &str) -> gtk::ProgressBar {
    let p = gtk::ProgressBar::builder().fraction(fraction.clamp(0.0, 1.0)).css_classes(["ctrl-progress"]).valign(gtk::Align::Center).build();
    if !kind.is_empty() {
        p.add_css_class(kind);
    }
    p
}

/// An 8px square status dot; `kind` "", "on", "error" or "warning".
pub fn dot(kind: &str) -> gtk::Box {
    let b = gtk::Box::builder().css_classes(["status-dot"]).valign(gtk::Align::Center).halign(gtk::Align::Center).build();
    if !kind.is_empty() {
        b.add_css_class(kind);
    }
    b
}

/// A wrapped body text label.
pub fn text(s: &str, css: &[&str]) -> gtk::Label {
    let l = gtk::Label::builder().label(s).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).build();
    for c in css {
        l.add_css_class(c);
    }
    l
}

/// The main call to action: accent fill, 52px tall.
pub fn cta(label: &str, icon: Option<&str>, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().css_classes(["cta"]).build();
    // An AdwButtonContent without an icon shows GTK's "missing picture" in its place.
    match icon {
        Some(i) => b.set_child(Some(&adw::ButtonContent::builder().label(label).icon_name(i).build())),
        None => b.set_child(Some(&gtk::Label::builder().label(label).ellipsize(gtk::pango::EllipsizeMode::End).build())),
    }
    crate::ui::fit::button(&b);
    b.connect_clicked(on);
    b
}

/// A header button with an icon and a tooltip.
pub fn icon_button(icon: &str, tooltip: &str, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["flat"]).build();
    b.connect_clicked(on);
    b
}

/// The chosen chip is always in view, also one past the edge (large text, a page opened on it).
fn keep_chosen_in_view(sc: &gtk::ScrolledWindow, chips: &gtk::Box) {
    let show = {
        let (sc, chips) = (sc.downgrade(), chips.downgrade());
        Rc::new(move || {
            let (Some(sc), Some(chips)) = (sc.upgrade(), chips.upgrade()) else { return };
            let mut c = chips.first_child();
            while let Some(w) = c {
                if w.downcast_ref::<gtk::ToggleButton>().is_some_and(|b| b.is_active()) {
                    if let Some(r) = w.compute_bounds(&chips) {
                        let room = (chips.margin_start() + chips.margin_end()) as f32;
                        sc.hadjustment().clamp_page(r.x() as f64, (r.x() + r.width() + room) as f64);
                    }
                    return;
                }
                c = w.next_sibling();
            }
        })
    };
    // (Laid out for the first time, or for another width.)
    let s2 = show.clone();
    sc.hadjustment().connect_changed(move |_| {
        let s = s2.clone();
        glib::idle_add_local_once(move || s());
    });
    let mut c = chips.first_child();
    while let Some(w) = c {
        if let Some(b) = w.downcast_ref::<gtk::ToggleButton>() {
            let s = show.clone();
            b.connect_toggled(move |b| {
                if b.is_active() {
                    s();
                }
            });
        }
        c = w.next_sibling();
    }
}

/// A row of toggle chips, one per item, exactly one checked (server chips, filter chips).
pub fn chips<T: Clone + PartialEq + 'static>(items: Vec<(T, String)>, selected: Option<T>, on: impl Fn(T) + 'static) -> gtk::ScrolledWindow {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    b.add_css_class("filter-chips");
    b.set_margin_start(14);
    b.set_margin_end(14);
    b.set_margin_top(4);
    b.set_margin_bottom(6);
    let on = Rc::new(on);
    let mut first: Option<gtk::ToggleButton> = None;
    for (v, l) in items {
        let tb = gtk::ToggleButton::builder().label(&l).build();
        // (A name from the server can be longer than the screen is wide.)
        if let Some(x) = tb.child().and_downcast::<gtk::Label>().filter(|_| l.chars().count() > 28) {
            x.set_ellipsize(gtk::pango::EllipsizeMode::End);
            x.set_max_width_chars(28);
            tb.set_tooltip_text(Some(&l));
        }
        if let Some(f) = &first {
            tb.set_group(Some(f));
        } else {
            first = Some(tb.clone());
        }
        tb.set_active(selected.as_ref() == Some(&v));
        let on = on.clone();
        tb.connect_toggled(move |tb| {
            if tb.is_active() {
                on(v.clone());
            }
        });
        b.append(&tb);
    }
    let sc = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&b).build();
    keep_chosen_in_view(&sc, &b);
    sc
}

/// Runs `fut` on Tokio; its result goes to `ok` on the main loop, an error becomes a toast.
pub fn spawn<T: Send + 'static>(win: &Window, fut: impl Future<Output = anyhow::Result<T>> + Send + 'static, ok: impl FnOnce(T) + 'static) {
    let w = win.clone();
    rt::spawn_local(async move {
        match rt::run(fut).await {
            Ok(v) => ok(v),
            Err(e) => w.toast(&crate::ui::util::humanize(&e)),
        }
    });
}

/// Like [spawn], with a toast `done` on success.
pub fn act(win: &Window, fut: impl Future<Output = anyhow::Result<()>> + Send + 'static, done: &str, after: impl FnOnce() + 'static) {
    let (w, done) = (win.clone(), done.to_string());
    spawn(win, fut, move |_| {
        if !done.is_empty() {
            w.toast(&done);
        }
        after();
    });
}

/// Copies `text` to the clipboard and says so.
pub fn copy(win: &Window, text: &str) {
    win.widget().clipboard().set_text(text);
    win.toast(t("Copied"));
}

/// Opens a web link in the browser.
pub fn open_url(win: &Window, url: &str) {
    crate::ui::lock::expect_return();
    let launcher = gtk::UriLauncher::new(url);
    launcher.launch(Some(win.widget()), gtk::gio::Cancellable::NONE, |_| {});
}

/// A text view knows how tall its text is only once it has its width, and what it stands in doesn't ask again: after the
/// screen was turned, the last lines of a text were gone or had a gap below them. So it asks when its width changes.
pub fn follows_width(view: &gtk::TextView) {
    use gtk::prelude::*;
    let Some(a) = view.hadjustment() else { return };
    let (width, view) = (std::cell::Cell::new(0.0), view.downgrade());
    a.connect_page_size_notify(move |a| {
        let before = width.replace(a.page_size());
        if let (Some(v), true) = (view.upgrade(), before != a.page_size()) {
            // (After this layout.)
            v.add_tick_callback(|v, _| {
                v.queue_resize();
                gtk::glib::ControlFlow::Break
            });
        }
    });
}

/// A text view without a scroller of its own only knows its own lines: while you type past the edge, its page stays where it
/// is and you no longer see what you write. So after each change you make, the page follows the line with the cursor, if that
/// is out of sight or under the floating tab bar.
pub fn follows_cursor(view: &gtk::TextView) {
    use gtk::prelude::*;
    let (view, asked) = (view.downgrade(), std::rc::Rc::new(std::cell::Cell::new(false)));
    let Some(buffer) = view.upgrade().map(|v| v.buffer()) else { return };
    // (Typing, Enter, deleting and pasting; not a text the app puts in.)
    buffer.connect_end_user_action(move |_| {
        let Some(v) = view.upgrade().filter(|v| v.has_focus() && !asked.replace(true)) else { return };
        // The text, and with it the page, gets its new height in the frames after this.
        let (asked, height, frames) = (asked.clone(), std::cell::Cell::new(-1.0), std::cell::Cell::new(0));
        v.add_tick_callback(move |v, _| {
            frames.set(frames.get() + 1);
            let page = v.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>();
            let upper = page.as_ref().map_or(0.0, |p| p.vadjustment().upper());
            if frames.get() < 3 || (height.replace(upper) != upper && frames.get() < 12) {
                return gtk::glib::ControlFlow::Continue;
            }
            asked.set(false);
            if let Some(page) = page {
                line_in_sight(v, &page);
            }
            gtk::glib::ControlFlow::Break
        });
    });
}

fn line_in_sight(v: &gtk::TextView, page: &gtk::ScrolledWindow) {
    use gtk::prelude::*;
    let line = v.cursor_locations(None).0;
    let (x, y) = v.buffer_to_window_coords(gtk::TextWindowType::Widget, line.x(), line.y());
    let at = |w: &gtk::Widget, x: i32, y: i32| v.compute_point(w, &gtk::graphene::Point::new(x as f32, y as f32));
    let Some(top) = at(page.upcast_ref(), x, y).map(|p| f64::from(p.y())) else { return };
    let (a, bottom) = (page.vadjustment(), top + f64::from(line.height()));
    let room = a.page_size();
    // The tab bar lies over the middle of the end of the page.
    let covered = || {
        let root = v.root()?.upcast::<gtk::Widget>();
        let p = at(&root, v.width() / 2, y + line.height() / 2)?;
        let on = root.pick(f64::from(p.x()), f64::from(p.y()), gtk::PickFlags::INSENSITIVE)?;
        Some(on != *v.upcast_ref::<gtk::Widget>() && !on.is_ancestor(v) && !v.is_ancestor(&on))
    };
    let by = if top < 0.0 {
        top - 8.0
    } else if bottom > room {
        bottom + 8.0 - room
    } else if top > room / 2.0 && covered().unwrap_or(false) {
        (bottom + 96.0 - room).clamp(0.0, top)
    } else {
        return;
    };
    a.set_value(a.value() + by);
}
