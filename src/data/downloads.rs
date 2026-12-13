// SPDX-License-Identifier: GPL-3.0-only
//! Downloads for watching offline (DownloadRepository.kt, DownloadWorker.kt, DownloadPlan.kt,
//! OfflineProgress.kt).
//!
//! STUB: the downloads work fills this in. The functions below are the interface the rest of the app uses.

/// Downloads are running or waiting.
pub fn busy() -> bool {
    false
}

/// Deletes every download (Forgot PIN, signing out of the last account).
pub fn delete_all() {}

/// The downloaded file of `item_id`, when it's complete.
pub fn local_file(_item_id: &str) -> Option<std::path::PathBuf> {
    None
}
