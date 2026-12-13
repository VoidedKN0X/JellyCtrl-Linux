// SPDX-License-Identifier: GPL-3.0-only
//! The video player (PlayerActivity.kt, PlayerViewModel.kt, PlayerScreen.kt, PlaybackResolver.kt):
//! GStreamer playbin into a gtk4paintablesink, with skip intro/credits, next episode, trickplay
//! previews, chapters, a sleep timer, audio and subtitle tracks, subtitle size, colour and timing,
//! and progress reports to the server.
//!
//! STUB: the player work fills this in. The functions below are the interface the rest of the app uses.

use crate::ui::window::Window;

/// Plays a video item (movie, episode, recording, channel…). `start_ms`: None = resume where you
/// left off, Some(0) = from the start.
pub fn play(_win: &Window, _item_id: &str, _start_ms: Option<i64>) {}

/// Plays a series, season, collection or video playlist from its first unwatched item (or shuffled).
pub fn play_container(_win: &Window, _id: &str, _shuffle: bool) {}

/// Plays a list of items from `start_index` (another device's "play these here").
pub fn play_queue(_win: &Window, _ids: Vec<String>, _start_index: usize, _start_ms: Option<i64>, _source_id: Option<String>, _audio: Option<i32>, _subtitle: Option<i32>) {}

/// A video player is open.
pub fn is_open() -> bool {
    false
}

/// Search and download subtitles for `item_id` with the server's subtitle plugins
/// (SubtitleSearch.kt); `on_done` runs after one was downloaded (the page reloads).
pub fn search_subtitles(_win: &Window, _item_id: &str, _on_done: Box<dyn Fn()>) {}
