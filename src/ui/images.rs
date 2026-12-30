// SPDX-License-Identifier: GPL-3.0-only
//! Posters, backdrops, logos and profile pictures, always from your own server (never straight
//! from TMDB and the like), with the sign-in in a header. Kept in memory and in
//! ~/.cache/jellyctrl/images (named by a hash, not by title).

use std::cell::RefCell;
use std::collections::HashMap;

use adw::prelude::*;
use gtk::{gdk, glib};
use sha2::Digest;

use crate::i18n::t;
use crate::rt;

thread_local! {
    static MEMORY: RefCell<HashMap<String, gdk::Texture>> = RefCell::new(HashMap::new());
    static ORDER: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// At most this many pictures, and at most [MEMORY_BYTES] of them decoded, kept in memory.
const MEMORY_MAX: usize = 400;
const MEMORY_BYTES: usize = 64 << 20;

thread_local! {
    static MEMORY_USED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn size_of(t: &gdk::Texture) -> usize {
    t.width().max(0) as usize * t.height().max(0) as usize * 4
}

fn cache_dir() -> std::path::PathBuf {
    glib::user_cache_dir().join("jellyctrl").join("images")
}

fn cache_file(url: &str) -> std::path::PathBuf {
    // The address without the server part's secrets (there are none: the token is a header).
    cache_dir().join(hex::encode(sha2::Sha256::digest(url.as_bytes())))
}

fn remember(url: &str, tex: &gdk::Texture) {
    if let Some(old) = MEMORY.with(|m| m.borrow_mut().insert(url.to_string(), tex.clone())) {
        MEMORY_USED.with(|u| u.set(u.get().saturating_sub(size_of(&old))));
        ORDER.with(|o| o.borrow_mut().retain(|u| u != url));
    }
    MEMORY_USED.with(|u| u.set(u.get() + size_of(tex)));
    ORDER.with(|o| {
        let mut o = o.borrow_mut();
        o.push(url.to_string());
        // The oldest go first, by count and by decoded size (a long list of big posters).
        while o.len() > 1 && (o.len() > MEMORY_MAX || MEMORY_USED.with(|u| u.get()) > MEMORY_BYTES) {
            let old = o.remove(0);
            if let Some(t) = MEMORY.with(|m| m.borrow_mut().remove(&old)) {
                MEMORY_USED.with(|u| u.set(u.get().saturating_sub(size_of(&t))));
            }
        }
    });
}

/// The picture at `url` (on the signed-in server), from memory, the disk cache or the server.
pub async fn texture(url: String) -> Option<gdk::Texture> {
    if let Some(t) = MEMORY.with(|m| m.borrow().get(&url).cloned()) {
        return Some(t);
    }
    let bytes = fetch(&url, &SMALL).await?;
    if !crate::picsize::sent_opens(&bytes) {
        return None;
    }
    let tex = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()?;
    remember(&url, &tex);
    Some(tex)
}

/// A whole photo, for the viewer: not kept in memory after it, one decoded at a time and beside the window.
/// Else what to say in its place (also when `wanted` says that nobody looks at it any more).
pub async fn photo(url: &str, wanted: impl Fn() -> bool) -> Result<gdk::Texture, &'static str> {
    static ONE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let failed = t("Couldn't load this");
    if !wanted() {
        return Err(failed);
    }
    // (Fetched outside the turn: a slow one that was swiped away doesn't hold up the next.)
    let bytes = fetch(url, &WHOLE).await.ok_or(failed)?;
    if crate::picsize::jpeg_xl(&bytes) {
        return Err(t("JPEG XL pictures can't be shown"));
    }
    if !crate::picsize::opens(&bytes, crate::picsize::OWN) {
        return Err(failed);
    }
    let _turn = ONE.acquire().await.map_err(|_| failed)?;
    if !wanted() {
        return Err(failed);
    }
    rt::run(async move { tokio::task::spawn_blocking(move || gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()).await.ok().flatten() }).await.ok_or(failed)
}

/// A few pictures at a time (a page of 400 posters doesn't open 400 connections at once).
static SMALL: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(6);
/// The photo you look at doesn't wait for the posters behind it.
static WHOLE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);

/// The bytes of the picture at `url`, from the disk cache or the server, with a place in `slots`.
async fn fetch(url: &str, slots: &'static tokio::sync::Semaphore) -> Option<Vec<u8>> {
    let client = crate::data::accounts::client();
    let file = cache_file(url);
    let u2 = url.to_string();
    rt::run(async move {
        // Image addresses carry the image's tag, so a cached copy stays right; a month at most.
        if let Ok(meta) = std::fs::metadata(&file) {
            if meta.modified().ok().and_then(|m| m.elapsed().ok()).is_some_and(|age| age.as_secs() < 30 * 86_400) {
                if let Ok(b) = std::fs::read(&file) {
                    return Some(b);
                }
            }
        }
        let _slot = slots.acquire().await.ok()?;
        let b = match client {
            Some(c) => c.get_bytes(&u2).await.ok()?,
            None => {
                let r = crate::api::http().get(&u2).send().await.ok()?;
                if !r.status().is_success() {
                    return None;
                }
                r.bytes().await.ok()?.to_vec()
            }
        };
        let _ = std::fs::create_dir_all(cache_dir());
        let _ = std::fs::write(&file, &b);
        Some(b)
    })
    .await
}

thread_local! {
    static DEFER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Builds with `f`, pictures not loaded yet (not in memory) waiting for [load_pending]: for long
/// rows that scroll sideways, whose cards off screen shouldn't all download and decode at once.
pub fn deferring<T>(f: impl FnOnce() -> T) -> T {
    DEFER.with(|d| d.set(true));
    let r = f();
    DEFER.with(|d| d.set(false));
    r
}

/// Loads the pictures in `w` that [deferring] left waiting.
pub fn load_pending(w: &gtk::Widget) {
    if let Some(pic) = w.downcast_ref::<gtk::Picture>() {
        if let Some(url) = unsafe { pic.steal_data::<String>("jellyctrl-pending") } {
            load(pic, &url);
        }
    }
    let mut c = w.first_child();
    while let Some(ch) = c {
        load_pending(&ch);
        c = ch.next_sibling();
    }
}

/// Loads the pictures that [deferring] left waiting in the children of `list` (inside a page that scrolls up
/// and down) once they are within a screen of what shows.
pub fn load_near(list: &impl IsA<gtk::Widget>) {
    let (list, waiting) = (list.upcast_ref::<gtk::Widget>(), std::rc::Rc::new(std::cell::Cell::new(false)));
    let weak = list.downgrade();
    let scroller = |w: &gtk::Widget| w.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>();
    let near = std::rc::Rc::new(move || {
        if waiting.replace(true) {
            return;
        }
        let (weak, waiting, mut rounds) = (weak.clone(), waiting.clone(), 0);
        glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
            waiting.set(false);
            let Some((list, sc)) = weak.upgrade().and_then(|l| scroller(&l).map(|sc| (l, sc))) else { return glib::ControlFlow::Break };
            let h = sc.height() as f32;
            // (A row that shows but has no place yet, as this came before the list was laid out: once more, for a second at most.)
            let (mut c, mut early) = (list.first_child(), false);
            while let Some(row) = c {
                c = row.next_sibling();
                if row.compute_bounds(&sc).is_some_and(|b| b.height() > 0.0 && b.y() + b.height() > -h && b.y() < 2.0 * h) {
                    load_pending(&row);
                } else {
                    early |= row.is_mapped() && row.height() == 0;
                }
            }
            rounds += 1;
            let again = early && rounds < 25;
            waiting.set(again);
            if again { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    });
    let followed: std::rc::Rc<RefCell<Option<(gtk::Adjustment, [glib::SignalHandlerId; 2])>>> = Default::default();
    let f2 = followed.clone();
    list.connect_map(move |list| {
        near();
        let Some(adj) = scroller(list).map(|sc| sc.vadjustment()) else { return };
        let (n, n2) = (near.clone(), near.clone());
        let ids = [adj.connect_value_changed(move |_| n()), adj.connect_changed(move |_| n2())];
        followed.replace(Some((adj, ids)));
    });
    list.connect_unmap(move |_| {
        if let Some((adj, ids)) = f2.take() {
            ids.into_iter().for_each(|i| adj.disconnect(i));
        }
    });
}

/// Loads `url` into `pic` (keeps whatever is there when it can't be loaded). A picture reused for
/// another item before this one arrives isn't overwritten.
pub fn load(pic: &gtk::Picture, url: &str) {
    unsafe { pic.set_data("jellyctrl-url", url.to_string()) };
    if let Some(t) = MEMORY.with(|m| m.borrow().get(url).cloned()) {
        pic.set_paintable(Some(&t));
        return;
    }
    if DEFER.with(|d| d.get()) {
        unsafe { pic.set_data("jellyctrl-pending", url.to_string()) };
        return;
    }
    let weak = pic.downgrade();
    let url = url.to_string();
    rt::spawn_local(async move {
        let Some(tex) = texture(url.clone()).await else {
            if let Some(p) = weak.upgrade() {
                p.add_css_class("art-failed");
            }
            return;
        };
        if let Some(p) = weak.upgrade() {
            let current = unsafe { p.data::<String>("jellyctrl-url").map(|u| u.as_ref().clone()) };
            if current.as_deref() == Some(url.as_str()) {
                p.set_paintable(Some(&tex));
            }
        }
    });
}

/// A film's or show's logo, or its name in words when the logo can't be loaded.
pub fn logo(url: &str, name: &str, width: i32, height: i32, lines: i32) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).halign(gtk::Align::Start).alternative_text(name).build();
    pic.set_size_request(width, height);
    let title = gtk::Label::builder().label(name).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(lines).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["title-1"]).visible(false).build();
    let weak = title.downgrade();
    pic.connect_css_classes_notify(move |p| {
        if p.has_css_class("art-failed") {
            p.set_visible(false);
            if let Some(l) = weak.upgrade() {
                l.set_visible(true);
            }
        }
    });
    load(&pic, url);
    b.append(&pic);
    b.append(&title);
    b
}

/// Artwork of a fixed size: the picture over a plain placeholder with the item's name (ArtImage).
pub fn art(url: Option<&str>, width: i32, height: i32, placeholder: Option<&str>, css: &str) -> gtk::Overlay {
    let o = gtk::Overlay::builder().css_classes(["art", css]).overflow(gtk::Overflow::Hidden).build();
    if width > 0 || height > 0 {
        o.set_size_request(width, height);
    }
    if height > 0 {
        // (Its own size, also where there is room left: on a page with little on it a picture filled the rest of the page.)
        o.set_vexpand(false);
    }
    if width > 0 {
        o.set_hexpand(false);
    }
    let ph = gtk::Box::builder().css_classes(["art-placeholder"]).hexpand(true).vexpand(true).build();
    match placeholder {
        Some(text) if !text.is_empty() => {
            let l = gtk::Label::builder().label(text).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).justify(gtk::Justification::Center).css_classes(["art-placeholder-text"]).hexpand(true).valign(gtk::Align::Center).build();
            // (A card keeps its own width, however large the text.)
            l.set_max_width_chars(if width > 0 { 1 } else { 12 });
            ph.append(&l);
        }
        _ => {
            let i = gtk::Image::builder().icon_name("video-x-generic-symbolic").pixel_size(24).css_classes(["dim-label"]).hexpand(true).valign(gtk::Align::Center).build();
            ph.append(&i);
        }
    }
    o.set_child(Some(&ph));
    if let Some(u) = url {
        let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).hexpand(true).vexpand(true).build();
        load(&pic, u);
        o.add_overlay(&pic);
    }
    o
}

/// A round profile picture with initials while it loads (or when there is none).
pub fn avatar(url: Option<&str>, name: &str, size: i32) -> adw::Avatar {
    let a = adw::Avatar::new(size, Some(name), true);
    if let Some(u) = url {
        let a2 = a.downgrade();
        let u = u.to_string();
        rt::spawn_local(async move {
            if let (Some(t), Some(a)) = (texture(u).await, a2.upgrade()) {
                a.set_custom_image(Some(&t));
            }
        });
    }
    a
}

/// Clears the disk and memory cache (signing out, Forgot PIN).
pub fn clear_cache() {
    let _ = std::fs::remove_dir_all(cache_dir());
    let _ = MEMORY.try_with(|m| m.borrow_mut().clear());
    let _ = ORDER.try_with(|o| o.borrow_mut().clear());
    let _ = MEMORY_USED.try_with(|u| u.set(0));
}
