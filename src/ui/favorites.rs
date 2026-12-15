// SPDX-License-Identifier: GPL-3.0-only
//! Favourites (FavoritesScreen.kt): every kind of favourite in its own row.

use adw::prelude::*;

use crate::api::library::{ItemQuery, strings};
use crate::api::models::Item;
use crate::data::accounts;
use crate::i18n::t;
use crate::ui::widgets;
use crate::ui::window::Window;

fn groups() -> Vec<(&'static str, Vec<String>)> {
    vec![
        (t("Movies"), strings(&["Movie"])),
        (t("Shows"), strings(&["Series"])),
        (t("Episodes"), strings(&["Episode"])),
        (t("Collections"), strings(&["BoxSet"])),
        (t("Albums"), strings(&["MusicAlbum"])),
        (t("Artists"), strings(&["MusicArtist"])),
        (t("Songs"), strings(&["Audio"])),
        (t("Videos"), strings(&["Video", "MusicVideo"])),
        (t("Playlists"), strings(&["Playlist"])),
        (t("Channels"), strings(&["TvChannel"])),
        (t("People"), strings(&["Person"])),
        (t("Books"), strings(&["Book", "AudioBook"])),
        (t("Photos"), strings(&["Photo", "PhotoAlbum"])),
    ]
}

pub fn open(win: &Window) {
    let w = win.clone();
    let loader = widgets::Loader::new(
        || async move {
            let c = accounts::require()?;
            let futs = groups().into_iter().map(|(label, types)| {
                let c = c.clone();
                async move {
                    let q = ItemQuery { is_favorite: Some(true), include_item_types: types, recursive: true, ..Default::default() };
                    (label, c.items(&q, 0, 60).await.map(|r| r.items).unwrap_or_default())
                }
            });
            let all: Vec<(&'static str, Vec<Item>)> = futures_util::future::join_all(futs).await;
            anyhow::Ok(all.into_iter().filter(|(_, v)| !v.is_empty()).collect::<Vec<_>>())
        },
        move |groups: Vec<(&'static str, Vec<Item>)>| {
            if groups.is_empty() {
                return widgets::empty("heart-outline-symbolic", t("No favourites yet"), Some(t("Tap the heart on any film, show or song to find it here."))).upcast();
            }
            let Some(client) = accounts::client() else { return gtk::Box::new(gtk::Orientation::Vertical, 0).upcast() };
            let body = widgets::column();
            for (label, items) in &groups {
                let landscape = items.first().is_some_and(|i| i.kind() == "Episode");
                if let Some(r) = crate::ui::cards::item_row(&w, &client, label, items, landscape, None, None, true) {
                    body.append(&r);
                }
            }
            gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build().upcast()
        },
    );
    let l2 = loader.clone();
    crate::ui::events::watch(&loader.stack, move |_| l2.reload());
    let (page, _) = widgets::page(t("Favourites"), &loader.stack);
    win.push(&page);
}
