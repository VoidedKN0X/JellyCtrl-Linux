// SPDX-License-Identifier: GPL-3.0-only
//! Debug builds only: the dashboard screens filled with fixed sample data (no network), to check
//! their layout on a device without an administrator account. JELLYCTRL_PAGE=admin/sample-…

use std::collections::HashSet;
use std::rc::Rc;

use serde_json::{Value, json};

use super::{Dash, Reload, page};
use crate::api::admin::*;

use crate::ui::window::Window;

fn de<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).expect("sample")
}

pub fn open(win: &Window, which: &str) {
    let r: Reload = Rc::new(|| {});
    let (title, w): (&str, gtk::Widget) = match which {
        "sample-dash" => (
            "Server",
            super::dashboard(
                win,
                Dash {
                    info: de(json!({"ServerName": "Home server", "Version": "10.10.7", "OperatingSystemDisplayName": "Linux", "SystemArchitecture": "X64", "HasPendingRestart": true, "HasUpdateAvailable": true, "CanSelfRestart": true})),
                    sessions: de(json!([{"Id": "s1", "DeviceName": "Living room TV", "Client": "Jellyfin Android TV", "ApplicationVersion": "0.18", "UserName": "anna", "SupportsRemoteControl": true, "SupportsMediaControl": true,
                        "NowPlayingItem": {"Id": "x", "Name": "Pilot", "Type": "Episode", "SeriesName": "Example Show", "RunTimeTicks": 26_000_000_000i64},
                        "PlayState": {"PositionTicks": 9_000_000_000i64, "IsPaused": false, "PlayMethod": "Transcode"}, "TranscodingInfo": {"VideoCodec": "h264", "AudioCodec": "aac"}}])),
                    activity: de(json!([{"Name": "anna is playing Pilot", "Date": "2026-12-13T18:00:00Z"}, {"Name": "Scan media library completed", "Date": "2026-12-13T17:00:00Z"}])),
                    tasks: de(json!([{"Id": "t", "Name": "Scan media library", "State": "Running", "CurrentProgressPercentage": 42.0}])),
                },
                r,
            ),
        ),
        "sample-users" => (
            "Users",
            super::users::list(
                win,
                de(json!([{"Id": "1", "Name": "anna", "Policy": {"IsAdministrator": true}, "LastActivityDate": "2026-12-13T18:00:00Z"}, {"Id": "2", "Name": "kids", "Policy": {"IsDisabled": true, "IsHidden": true}}])),
                r,
            ),
        ),
        "sample-user" => (
            "anna",
            super::users::user_page(
                win,
                "1",
                json!({"Name": "anna", "Policy": {"IsAdministrator": false, "IsDisabled": false, "IsHidden": true, "EnableAllFolders": false, "EnabledFolders": ["l1"], "EnableContentDeletion": false,
                    "EnableRemoteControlOfOtherUsers": true, "EnableContentDownloading": true, "MaxActiveSessions": 0, "RemoteClientBitrateLimit": 0, "BlockedTags": [], "AccessSchedules": [], "AuthenticationProviderId": "x",
                    "EnableCollectionManagement": false, "EnableSubtitleManagement": false, "EnableLyricManagement": false, "EnableUserPreferenceAccess": true, "EnableSharedDeviceControl": true, "EnableRemoteAccess": true,
                    "EnableLiveTvManagement": false, "EnableLiveTvAccess": true, "EnableMediaPlayback": true, "EnableAudioPlaybackTranscoding": true, "EnableVideoPlaybackTranscoding": true, "EnablePlaybackRemuxing": true,
                    "ForceRemoteSourceTranscoding": false, "EnableSyncTranscoding": true, "EnableMediaConversion": true, "EnableAllDevices": true, "EnableAllChannels": true, "EnablePublicSharing": false,
                    "MaxParentalRating": null, "MaxParentalSubRating": null, "InvalidLoginAttemptCount": 0, "LoginAttemptsBeforeLockout": -1, "EnableSomethingNew": false}}),
                de(json!([{"Name": "Films", "ItemId": "l1"}, {"Name": "Shows", "ItemId": "l2"}])),
                r,
            ),
        ),
        "sample-libraries" => (
            "Libraries",
            super::libraries::list(
                win,
                de(json!([{"Name": "Films", "CollectionType": "movies", "ItemId": "l1", "Locations": ["/srv/media/films", "/mnt/usb/films"], "RefreshStatus": "Active", "RefreshProgress": 30.0},
                    {"Name": "Music", "CollectionType": "music", "ItemId": "l2", "Locations": ["/srv/media/music"]}])),
                r,
            ),
        ),
        "sample-tasks" => (
            "Scheduled tasks",
            super::misc::tasks_list(
                win,
                de(json!([{"Id": "a", "Name": "Scan media library", "Category": "Library", "State": "Running", "CurrentProgressPercentage": 42.0},
                    {"Id": "b", "Name": "Clean up logs", "Category": "Maintenance", "State": "Idle", "LastExecutionResult": {"EndTimeUtc": "2026-12-13T03:00:00Z", "Status": "Completed"}},
                    {"Id": "c", "Name": "Extract chapter images", "Category": "Library", "State": "Idle"}])),
                r,
            ),
        ),
        "sample-plugins" => (
            "Plugins",
            super::misc::plugins_list(
                win,
                de(json!([{"Id": "p1", "Name": "OpenSubtitles", "Version": "20.0.0.0", "Description": "Download subtitles from opensubtitles.com", "Status": "Active", "CanUninstall": true},
                    {"Id": "p2", "Name": "TMDb", "Version": "10.10.7.0", "Status": "Malfunctioned", "CanUninstall": false}])),
                r,
            ),
        ),
        "sample-catalog" => (
            "Plugin catalog",
            super::misc::catalog(win, de(json!([{"name": "Open Subtitles", "guid": "g1", "category": "Subtitles", "overview": "Download subtitles", "versions": [{"version": "20.0.0.0", "targetAbi": "10.9.0.0"}]}, {"name": "Trakt", "guid": "g2", "category": "General"}])), HashSet::from(["g1".to_string()])),
        ),
        "sample-log" => {
            let lines = Rc::new(std::cell::RefCell::new(vec![
                "[2026-12-13 18:00:01.000 +00:00] [INF] Startup complete".to_string(),
                "[2026-12-13 18:00:02.000 +00:00] [WRN] Slow HTTP response".to_string(),
                crate::api::redact("[2026-12-13 18:00:03.000 +00:00] [ERR] Request /Videos/1/stream?api_key=abc123 failed"),
            ]));
            ("log_20261213.log", super::misc::log_view(&lines))
        }
        "sample-devices" => (
            "Devices",
            super::misc::devices_list(win, de(json!([{"Id": "me", "Name": "Fairphone 6", "AppName": "JellyCtrl", "AppVersion": "1.0.0", "LastUserName": "demo"}, {"Id": "tv", "Name": "TV", "AppName": "Jellyfin Web", "AppVersion": "10.10", "LastUserName": "anna", "DateLastActivity": "2026-12-13T18:00:00Z"}])), "me".into(), r),
        ),
        "sample-keys" => ("API keys", super::misc::keys_list(win, de(json!([{"AccessToken": "0123456789abcdef", "AppName": "Home Assistant", "DateCreated": "2026-01-01T10:00:00Z"}])), r)),
        "sample-activity" => {
            let b = gtk::ListBox::builder().css_classes(["boxed-list", "group-body"]).build();
            for a in de::<Vec<ActivityLogEntry>>(json!([{"Name": "Failed login", "Severity": "Error", "ShortOverview": "From 192.0.2.1", "Date": "2026-12-13T18:00:00Z"}, {"Name": "anna signed in", "Severity": "Information"}])) {
                b.append(&super::misc::activity_row(&a));
            }
            use gtk::prelude::*;
            ("Activity", b.upcast())
        }
        _ => ("Edit metadata", super::metadata::form(win, "x", json!({"Name": "Example", "Overview": "A film about examples.", "ProductionYear": 2001, "Genres": ["Drama"], "Studios": [{"Name": "A"}], "CommunityRating": 7.5}))),
    };
    let raw = which == "sample-log";
    let (pg, _) = page(title, &w, raw);
    win.push(&pg);
}
