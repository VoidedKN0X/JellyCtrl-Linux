// SPDX-License-Identifier: GPL-3.0-only
//! This phone as a remote-control target (RemoteControl.kt): carries out what another Jellyfin
//! device asks through the server ("Play", "Playstate" and "GeneralCommand" messages).
//!
//! Nothing new starts while the app is locked, and no message is shown then: only what already
//! plays can be paused, moved or stopped. Of the general commands only muting and turning the
//! volume down work while locked. The volume is JellyCtrl's own (the video or music player's).

use serde_json::Value;

use crate::api::models::{AUDIO_CONTAINERS, PLAYABLE_TYPES, ticks_to_ms};
use crate::data::{accounts, lock, prefs};
use crate::rt;
use crate::ui::window::Window;

const MAX_ITEMS: usize = 300;
const SKIP_MS: i64 = 10_000;

fn locked() -> bool {
    lock::enabled() && !lock::is_open()
}

fn is_id(s: &str) -> bool {
    (32..=36).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Only commands that make the phone quieter while locked.
pub fn general_allowed_while_locked(name: &str) -> bool {
    matches!(name, "Mute" | "Unmute" | "ToggleMute" | "VolumeDown")
}

/// A message from the live connection (main thread).
pub fn handle(kind: &str, data: &Value) {
    if !prefs::load().remote_control {
        return;
    }
    match kind {
        "Play" if !locked() => play(data),
        "Playstate" => {
            if let Some(cmd) = data.get("Command").and_then(|v| v.as_str()) {
                playstate(cmd, data.get("SeekPositionTicks").and_then(|v| v.as_i64()));
            }
        }
        "GeneralCommand" => {
            if let Some(name) = data.get("Name").and_then(|v| v.as_str()) {
                general(name, data.get("Arguments"));
            }
        }
        _ => {}
    }
}

fn play(data: &Value) {
    let ids: Vec<String> = data.get("ItemIds").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).filter(|s| is_id(s)).take(MAX_ITEMS).map(str::to_string).collect()).unwrap_or_default();
    if ids.is_empty() {
        return;
    }
    let command = data.get("PlayCommand").and_then(|v| v.as_str()).unwrap_or("PlayNow").to_string();
    let start_index = (data.get("StartIndex").and_then(|v| v.as_i64()).unwrap_or(0).max(0) as usize).min(ids.len() - 1);
    let start_ms = data.get("StartPositionTicks").and_then(|v| v.as_i64()).filter(|t| *t > 0).map(ticks_to_ms);
    let source = data.get("MediaSourceId").and_then(|v| v.as_str()).filter(|s| is_id(s)).map(str::to_string);
    let audio = data.get("AudioStreamIndex").and_then(|v| v.as_i64()).map(|v| v as i32);
    let subtitle = data.get("SubtitleStreamIndex").and_then(|v| v.as_i64()).map(|v| v as i32);
    let Some(win) = Window::current() else { return };
    let Some(c) = accounts::client() else { return };
    rt::spawn_local(async move {
        let first_id = ids[start_index].clone();
        let c2 = c.clone();
        let Ok(first) = rt::run(async move { c2.item(&first_id).await }).await else { return };
        if first.media_type.as_deref() == Some("Audio") {
            let tracks = if ids.len() == 1 {
                vec![first.clone()]
            } else {
                let ids2 = ids.clone();
                rt::run(async move { c.items_by_ids(&ids2).await }).await.unwrap_or_default()
            };
            match command.as_str() {
                "PlayNext" => crate::music::add_to_queue(tracks, true),
                "PlayLast" => crate::music::add_to_queue(tracks, false),
                "PlayShuffle" => crate::music::play_items(&win, tracks, 0, true),
                "PlayInstantMix" => crate::music::instant_mix(&win, &first),
                _ => {
                    let i = tracks.iter().position(|t| t.id == first.id).unwrap_or(0);
                    crate::music::play_items(&win, tracks, i, false)
                }
            }
        } else if AUDIO_CONTAINERS.contains(&first.kind()) || first.collection_type.as_deref() == Some("music") {
            match command.as_str() {
                "PlayNext" => crate::music::enqueue_container(&win, &first, true),
                "PlayLast" => crate::music::enqueue_container(&win, &first, false),
                "PlayInstantMix" => crate::music::instant_mix(&win, &first),
                _ => crate::music::play_container(&win, &first, command == "PlayShuffle"),
            }
        } else if first.media_type.as_deref() == Some("Video") || PLAYABLE_TYPES.contains(&first.kind()) {
            match crate::player::active() {
                Some(p) if command == "PlayNext" || command == "PlayLast" => p.add_to_queue(ids, command == "PlayNext"),
                _ => crate::player::play_queue(&win, ids, start_index, start_ms, source, audio, subtitle),
            }
        } else if first.is_folder {
            crate::player::play_container(&win, &first.id, command == "PlayShuffle");
        }
    });
}

fn playstate(command: &str, seek_ticks: Option<i64>) {
    if let Some(v) = crate::player::active() {
        match command {
            "Stop" => v.close(),
            "Pause" => v.set_playing(false),
            "Unpause" => v.set_playing(true),
            "PlayPause" => v.toggle_play(),
            "Seek" => {
                if let Some(t) = seek_ticks {
                    v.seek_to(ticks_to_ms(t));
                }
            }
            "NextTrack" => v.play_next(),
            "PreviousTrack" => v.play_previous(),
            "Rewind" => v.seek_by(-SKIP_MS),
            "FastForward" => v.seek_by(SKIP_MS),
            _ => {}
        }
        return;
    }
    // Music only when it's loaded, so a command never starts it by itself.
    if !crate::music::is_running() {
        return;
    }
    match command {
        "Stop" => crate::music::stop(),
        "Pause" => crate::music::set_playing(false),
        "Unpause" => crate::music::set_playing(true),
        "PlayPause" => crate::music::toggle(),
        "Seek" => {
            if let Some(t) = seek_ticks {
                crate::music::seek_to(ticks_to_ms(t));
            }
        }
        "NextTrack" => crate::music::next(),
        "PreviousTrack" => crate::music::previous(),
        "Rewind" => crate::music::seek_to((crate::music::position_ms() - SKIP_MS).max(0)),
        "FastForward" => crate::music::seek_to(crate::music::position_ms() + SKIP_MS),
        _ => {}
    }
}

fn general(name: &str, args: Option<&Value>) {
    if locked() && !general_allowed_while_locked(name) {
        return;
    }
    let arg = |k: &str| args.and_then(|a| a.get(k)).and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())));
    let video = crate::player::active();
    let (vol, set_vol, muted, set_muted): (i32, Box<dyn Fn(i32)>, bool, Box<dyn Fn(bool)>) = match &video {
        Some(v) => {
            let (a, b) = (v.clone(), v.clone());
            (v.engine().volume(), Box::new(move |x| a.engine().set_volume(x)), v.engine().muted(), Box::new(move |m| b.engine().set_muted(m)))
        }
        None => (crate::music::volume(), Box::new(crate::music::set_volume), crate::music::muted(), Box::new(crate::music::set_muted)),
    };
    match name {
        "VolumeUp" => set_vol((vol + 10).min(100)),
        "VolumeDown" => set_vol((vol - 10).max(0)),
        "Mute" => set_muted(true),
        "Unmute" => set_muted(false),
        "ToggleMute" => set_muted(!muted),
        "SetVolume" => {
            if let Some(p) = arg("Volume").and_then(|v| v.parse::<i32>().ok()) {
                set_vol(p.clamp(0, 100));
            }
        }
        "SetAudioStreamIndex" => {
            if let (Some(v), Some(i)) = (&video, arg("Index").and_then(|v| v.parse::<i32>().ok())) {
                v.select_audio(i);
            }
        }
        "SetSubtitleStreamIndex" => {
            if let (Some(v), Some(i)) = (&video, arg("Index").and_then(|v| v.parse::<i32>().ok())) {
                v.select_subtitle(i);
            }
        }
        "DisplayMessage" => {
            if locked() || !crate::is_foreground() {
                return;
            }
            let text = [arg("Header"), arg("Text")].into_iter().flatten().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(": ");
            if !text.is_empty() {
                if let Some(w) = Window::current() {
                    w.toast(&text.chars().take(300).collect::<String>());
                }
            }
        }
        _ => {}
    }
}
