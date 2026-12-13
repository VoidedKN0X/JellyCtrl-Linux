// SPDX-License-Identifier: GPL-3.0-only
//! Posters, backdrops, logos and profile pictures, always from your own server (never straight
//! from TMDB and the like), with the sign-in in a header. Kept in memory and in
//! ~/.cache/jellyctrl/images (named by a hash, not by title).

use std::cell::RefCell;
use std::collections::HashMap;

use adw::prelude::*;
use gtk::{gdk, glib};
use sha2::Digest;

use crate::rt;

thread_local! {
    static MEMORY: RefCell<HashMap<String, gdk::Texture>> = RefCell::new(HashMap::new());
    static ORDER: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

const MEMORY_MAX: usize = 400;

fn cache_dir() -> std::path::PathBuf {
    glib::user_cache_dir().join("jellyctrl").join("images")
}

fn cache_file(url: &str) -> std::path::PathBuf {
    // The address without the server part's secrets (there are none: the token is a header).
    cache_dir().join(hex::encode(sha2::Sha256::digest(url.as_bytes())))
}

fn remember(url: &str, tex: &gdk::Texture) {
    MEMORY.with(|m| m.borrow_mut().insert(url.to_string(), tex.clone()));
    ORDER.with(|o| {
        let mut o = o.borrow_mut();
        o.push(url.to_string());
        if o.len() > MEMORY_MAX {
            let old = o.remove(0);
            MEMORY.with(|m| m.borrow_mut().remove(&old));
        }
    });
}

/// The picture at `url` (on the signed-in server), from memory, the disk cache or the server.
pub async fn texture(url: String) -> Option<gdk::Texture> {
    if let Some(t) = MEMORY.with(|m| m.borrow().get(&url).cloned()) {
        return Some(t);
    }
    let client = crate::data::accounts::client();
    let file = cache_file(&url);
    let u2 = url.clone();
    let bytes = rt::run(async move {
        // Image addresses carry the image's tag, so a cached copy stays right; a month at most.
        if let Ok(meta) = std::fs::metadata(&file) {
            if meta.modified().ok().and_then(|m| m.elapsed().ok()).is_some_and(|age| age.as_secs() < 30 * 86_400) {
                if let Ok(b) = std::fs::read(&file) {
                    return Some(b);
                }
            }
        }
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
    .await?;
    let tex = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()?;
    remember(&url, &tex);
    Some(tex)
}

/// Loads `url` into `pic` (keeps whatever is there when it can't be loaded). A picture reused for
/// another item before this one arrives isn't overwritten.
pub fn load(pic: &gtk::Picture, url: &str) {
    unsafe { pic.set_data("jellyctrl-url", url.to_string()) };
    if let Some(t) = MEMORY.with(|m| m.borrow().get(url).cloned()) {
        pic.set_paintable(Some(&t));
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

/// Artwork of a fixed size: the picture over a plain placeholder with the item's name (ArtImage).
pub fn art(url: Option<&str>, width: i32, height: i32, placeholder: Option<&str>, css: &str) -> gtk::Overlay {
    let o = gtk::Overlay::builder().css_classes(["art", css]).overflow(gtk::Overflow::Hidden).build();
    if width > 0 || height > 0 {
        o.set_size_request(width, height);
    }
    let ph = gtk::Box::builder().css_classes(["art-placeholder"]).hexpand(true).vexpand(true).build();
    match placeholder {
        Some(text) if !text.is_empty() => {
            let l = gtk::Label::builder().label(text).wrap(true).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).justify(gtk::Justification::Center).css_classes(["art-placeholder-text"]).hexpand(true).valign(gtk::Align::Center).build();
            l.set_max_width_chars(12);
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
}
