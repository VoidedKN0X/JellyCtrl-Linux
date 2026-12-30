// SPDX-License-Identifier: GPL-3.0-only
//! What a user's rights are called on the page. The server only sends field names ("EnableContentDeletion").
//! Every field of the user policy of Jellyfin 10.10 and 10.11 that the page shows; the names are shown, never stored or sent.

use crate::i18n::t;

const NAMES: [(&str, &str); 30] = [
    ("IsAdministrator", "Administrator"),
    ("IsDisabled", "Account disabled"),
    ("IsHidden", "Hidden on sign-in screens"),
    ("EnableCollectionManagement", "Can manage collections"),
    ("EnableSubtitleManagement", "Can edit subtitles"),
    ("EnableLyricManagement", "Can edit lyrics"),
    ("EnableUserPreferenceAccess", "Can change own profile and settings"),
    ("EnableRemoteControlOfOtherUsers", "Can control other users' devices"),
    ("EnableSharedDeviceControl", "Can control shared devices"),
    ("EnableRemoteAccess", "Can connect from outside the home network"),
    ("EnableLiveTvAccess", "Can watch Live TV"),
    ("EnableLiveTvManagement", "Can manage Live TV recordings"),
    ("EnableMediaPlayback", "Can play media"),
    ("EnableAudioPlaybackTranscoding", "Can play audio that the server has to convert"),
    ("EnableVideoPlaybackTranscoding", "Can play video that the server has to convert"),
    ("EnablePlaybackRemuxing", "Can play video that is repackaged without re-encoding"),
    ("ForceRemoteSourceTranscoding", "Always convert remote sources such as Live TV"),
    ("EnableContentDeletion", "Can delete media from all libraries"),
    ("EnableContentDownloading", "Can download media"),
    ("EnableSyncTranscoding", "Can download media that the server has to convert"),
    ("EnableMediaConversion", "Can convert media"),
    ("EnableAllDevices", "Can sign in on every device"),
    ("EnableAllChannels", "Access to all channels"),
    ("EnablePublicSharing", "Can share links publicly"),
    ("MaxParentalRating", "Highest age rating"),
    ("MaxParentalSubRating", "Highest age sub-rating"),
    ("InvalidLoginAttemptCount", "Failed sign-ins so far"),
    ("LoginAttemptsBeforeLockout", "Failed sign-ins before lockout"),
    ("MaxActiveSessions", "Sessions allowed at the same time"),
    ("RemoteClientBitrateLimit", "Bitrate limit outside the home network (bit/s)"),
];

/// The field's name for people; a field that a later server adds keeps the name made from its own.
pub fn policy_name(key: &str) -> String {
    match NAMES.iter().find(|(k, _)| *k == key) {
        Some((_, name)) => t(name).to_string(),
        None => super::humanize_key(key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn every_name_is_translated() {
        for src in [include_str!("../../../data/i18n/nl.json"), include_str!("../../../data/i18n/fr.json"), include_str!("../../../data/i18n/de.json")] {
            let table: HashMap<String, String> = serde_json::from_str(src).unwrap();
            for (key, name) in NAMES {
                assert!(table.get(name).is_some_and(|s| !s.trim().is_empty()), "{key}: {name}");
            }
        }
    }

    #[test]
    fn each_field_once_and_none_that_the_page_hides() {
        assert_eq!(NAMES.iter().map(|(k, _)| k).collect::<HashSet<_>>().len(), NAMES.len());
        assert_eq!(NAMES.iter().map(|(_, n)| n).collect::<HashSet<_>>().len(), NAMES.len());
        assert!(NAMES.iter().all(|(k, _)| !super::super::users::HIDDEN_POLICY.contains(k)));
    }

    #[test]
    fn an_unknown_field_keeps_its_own_name() {
        assert_eq!(policy_name("EnableSomethingNew"), "Enable something new");
        assert_ne!(policy_name("EnableContentDeletion"), "Enable content deletion");
    }
}
