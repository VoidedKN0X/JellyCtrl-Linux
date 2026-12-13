// SPDX-License-Identifier: GPL-3.0-only
//! The Downloads page (DownloadsScreen.kt).
//!
//! STUB: filled in by the settings work.

#[allow(unused_imports)]
use adw::prelude::*;

use crate::ui::window::Window;

pub fn open(_win: &Window) {}

/// The Download button for an item's page: shows the item's download state (queued, progress,
/// downloaded, failed) and updates itself. Tapping it downloads (asking how much for a series or
/// season), or offers to delete a finished download.
pub fn download_button(_win: &Window, _item: &crate::api::models::Item) -> gtk::Widget {
    gtk::Box::new(gtk::Orientation::Horizontal, 0).upcast()
}

/// "Download" from the item menu: the same as tapping the button.
pub fn download_action(_win: &Window, _item: &crate::api::models::Item) {}
