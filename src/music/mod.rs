// SPDX-License-Identifier: GPL-3.0-only
//! Music (MusicController.kt, MusicService.kt, NowPlaying.kt): background playback with a queue,
//! shuffle and repeat, synced lyrics, the mini player and the Now playing screen, and media
//! controls for Phosh's lock screen and Bluetooth through MPRIS.
//!
//! STUB: the music work fills this in. The functions below are the interface the rest of the app uses.

use crate::api::models::Item;
use crate::ui::window::Window;

/// Music is loaded (playing, or paused with a queue).
pub fn is_running() -> bool {
    false
}
pub fn stop() {}
/// Plays one song, an album, an artist, a playlist… (Navigator.play for audio).
pub fn play_item(_win: &Window, _item: &Item) {}
/// Plays `items` from `index`.
pub fn play_items(_win: &Window, _items: Vec<Item>, _index: usize, _shuffle: bool) {}
/// Plays an album, artist, playlist or music library (optionally shuffled).
pub fn play_container(_win: &Window, _item: &Item, _shuffle: bool) {}
/// Adds songs to the queue: right after the current one (`next`) or at the end.
pub fn add_to_queue(_items: Vec<Item>, _next: bool) {}
/// Adds a container's songs (album, artist, playlist) next or at the end.
pub fn enqueue_container(_win: &Window, _item: &Item, _next: bool) {}
/// An instant mix based on `item`.
pub fn instant_mix(_win: &Window, _item: &Item) {}
pub fn set_playing(_playing: bool) {}
pub fn toggle() {}
pub fn seek_to(_ms: i64) {}
pub fn next() {}
pub fn previous() {}
pub fn position_ms() -> i64 {
    0
}
/// 0..=100.
pub fn set_volume(_v: i32) {}
pub fn volume() -> i32 {
    100
}
pub fn set_muted(_m: bool) {}
pub fn muted() -> bool {
    false
}
/// The id of the song playing, if any.
pub fn current_item_id() -> Option<String> {
    None
}

/// The mini player (one widget for the whole app; it hides itself while nothing plays).
pub fn mini_player(_win: &Window) -> gtk::Widget {
    thread_local! {
        static W: gtk::Box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    }
    use gtk::prelude::*;
    W.with(|w| w.clone().upcast())
}

/// The Now playing screen.
pub fn open_now_playing(_win: &Window) {}
