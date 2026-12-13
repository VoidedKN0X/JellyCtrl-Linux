// SPDX-License-Identifier: GPL-3.0-only
//! The one place that knows where each kind of item opens and how it plays (Navigator.kt).

use crate::api::models::{AUDIO_CONTAINERS, Item, PLAYABLE_TYPES};
use crate::i18n::t;
use crate::ui::window::Window;

/// Opens `item`'s page (or its library, list, photo or channel).
pub fn open_item(win: &Window, item: &Item) {
    match item.kind() {
        "CollectionFolder" | "UserView" => crate::ui::library::open_library(win, &item.id, item.name(), item.collection_type.as_deref()),
        "Folder" => crate::ui::library::open_library(win, &item.id, item.name(), Some("folders")),
        "Photo" => crate::ui::photo::open(win, item.parent_id.as_deref().unwrap_or(&item.id), &item.id),
        "TvChannel" | "Program" => play(win, item, false),
        "Genre" | "MusicGenre" => {
            let name = item.name.clone().unwrap_or_else(|| t("Genre").into());
            crate::ui::library::open_list(win, crate::ui::library::ListSpec::new(&name, "genre", Some(item.name())))
        }
        "Studio" => {
            let name = item.name.clone().unwrap_or_else(|| t("Studio").into());
            crate::ui::library::open_list(win, crate::ui::library::ListSpec::new(&name, "studio", Some(&item.id)))
        }
        _ => crate::ui::detail::open(win, &item.id),
    }
}

/// Starts playback: video opens the player, audio goes to the music queue.
pub fn play(win: &Window, item: &Item, from_start: bool) {
    let kind = item.kind();
    if kind == "Program" {
        if let Some(c) = &item.channel_id {
            crate::player::play(win, c, Some(0));
        }
    } else if item.media_type.as_deref() == Some("Audio") || AUDIO_CONTAINERS.contains(&kind) {
        crate::music::play_item(win, item);
    } else if matches!(kind, "Series" | "Season" | "BoxSet") || (kind == "Playlist" && item.media_type.as_deref() != Some("Audio")) {
        crate::player::play_container(win, &item.id, false);
    } else if item.media_type.as_deref() == Some("Video") || PLAYABLE_TYPES.contains(&kind) {
        crate::player::play(win, &item.id, if from_start { Some(0) } else { None });
    } else {
        win.toast(t("This item can't be played"));
    }
}

pub fn shuffle(win: &Window, item: &Item) {
    if item.media_type.as_deref() == Some("Audio") || AUDIO_CONTAINERS.contains(&item.kind()) || item.collection_type.as_deref() == Some("music") {
        crate::music::play_container(win, item, true);
    } else {
        crate::player::play_container(win, &item.id, true);
    }
}
