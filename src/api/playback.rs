// SPDX-License-Identifier: GPL-3.0-only
//! Playback info, progress reports, stream addresses and remote control of other sessions
//! (PlaybackApi.kt).

use anyhow::Result;
use serde_json::{Value, json};

use super::models::*;
use super::{Client, Q};

#[derive(Clone, Debug)]
pub struct PlaybackRequest {
    pub item_id: String,
    pub device_profile: Value,
    pub max_bitrate: i64,
    pub start_ticks: i64,
    pub media_source_id: Option<String>,
    pub audio_stream_index: Option<i32>,
    pub subtitle_stream_index: Option<i32>,
    pub enable_direct_play: bool,
    pub enable_direct_stream: bool,
    pub enable_transcoding: bool,
    pub live_stream_id: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ProgressReport {
    pub item_id: String,
    pub media_source_id: Option<String>,
    pub play_session_id: Option<String>,
    pub position_ticks: i64,
    pub is_paused: bool,
    /// DirectPlay, DirectStream or Transcode.
    pub play_method: String,
    pub audio_stream_index: Option<i32>,
    pub subtitle_stream_index: Option<i32>,
    pub live_stream_id: Option<String>,
    pub playback_rate: f64,
    pub is_muted: bool,
    pub volume_level: Option<i32>,
}

impl ProgressReport {
    fn to_json(&self) -> Value {
        let mut v = json!({
            "ItemId": self.item_id,
            "PositionTicks": self.position_ticks,
            "IsPaused": self.is_paused,
            "IsMuted": self.is_muted,
            "CanSeek": true,
            "PlayMethod": self.play_method,
            "PlaybackRate": if self.playback_rate > 0.0 { self.playback_rate } else { 1.0 },
        });
        if let Some(x) = &self.media_source_id {
            v["MediaSourceId"] = json!(x);
        }
        if let Some(x) = &self.play_session_id {
            v["PlaySessionId"] = json!(x);
        }
        if let Some(x) = &self.live_stream_id {
            v["LiveStreamId"] = json!(x);
        }
        if let Some(x) = self.audio_stream_index {
            v["AudioStreamIndex"] = json!(x);
        }
        if let Some(x) = self.subtitle_stream_index {
            v["SubtitleStreamIndex"] = json!(x);
        }
        if let Some(x) = self.volume_level {
            v["VolumeLevel"] = json!(x);
        }
        v
    }
}

/// The commands another device may send to this phone (RemoteControlTarget.COMMANDS).
pub const REMOTE_COMMANDS: [&str; 9] = ["VolumeUp", "VolumeDown", "Mute", "Unmute", "ToggleMute", "SetVolume", "SetAudioStreamIndex", "SetSubtitleStreamIndex", "DisplayMessage"];

impl Client {
    pub async fn playback_info(&self, r: &PlaybackRequest) -> Result<PlaybackInfoResponse> {
        let uid = self.user()?.to_string();
        let mut body = json!({
            "UserId": uid,
            "DeviceProfile": r.device_profile,
            "MaxStreamingBitrate": r.max_bitrate,
            "StartTimeTicks": r.start_ticks,
            "EnableDirectPlay": r.enable_direct_play,
            "EnableDirectStream": r.enable_direct_stream,
            "EnableTranscoding": r.enable_transcoding,
            "AllowVideoStreamCopy": true,
            "AllowAudioStreamCopy": true,
            "AutoOpenLiveStream": true,
        });
        if let Some(x) = &r.media_source_id {
            body["MediaSourceId"] = json!(x);
        }
        if let Some(x) = r.audio_stream_index {
            body["AudioStreamIndex"] = json!(x);
        }
        if let Some(x) = r.subtitle_stream_index {
            body["SubtitleStreamIndex"] = json!(x);
        }
        if let Some(x) = &r.live_stream_id {
            body["LiveStreamId"] = json!(x);
        }
        self.post(&format!("Items/{}/PlaybackInfo", r.item_id), &Q::new().s("userId", uid), Some(&body)).await
    }

    pub async fn media_segments(&self, item_id: &str) -> Vec<MediaSegment> {
        self.get::<MediaSegmentsResult>(&format!("MediaSegments/{item_id}"), &Q::new()).await.map(|r| r.items).unwrap_or_default()
    }

    pub async fn report_start(&self, r: &ProgressReport) -> Result<()> {
        self.post_unit("Sessions/Playing", &Q::new(), Some(&r.to_json())).await
    }
    pub async fn report_progress(&self, r: &ProgressReport) -> Result<()> {
        self.post_unit("Sessions/Playing/Progress", &Q::new(), Some(&r.to_json())).await
    }
    pub async fn report_stopped(&self, r: &ProgressReport) -> Result<()> {
        self.post_unit("Sessions/Playing/Stopped", &Q::new(), Some(&r.to_json())).await
    }

    pub async fn stop_encoding(&self, play_session_id: &str) {
        let _ = self.delete_unit("Videos/ActiveEncodings", &Q::new().s("deviceId", &self.device_id).s("playSessionId", play_session_id)).await;
    }

    pub async fn close_live_stream(&self, live_stream_id: &str) {
        let _ = self.post_unit("LiveStreams/Close", &Q::new().s("liveStreamId", live_stream_id), None).await;
    }

    /// Tells the server what another device may ask this one to do. Off: nothing, so the phone
    /// isn't offered as a device to play on.
    pub async fn post_capabilities(&self, remote_control: bool) {
        let mut q = Q::new().s("supportsMediaControl", remote_control);
        if remote_control {
            q = q.s("playableMediaTypes", "Video,Audio").list("supportedCommands", &REMOTE_COMMANDS);
        }
        let _ = self.post_unit("Sessions/Capabilities", &q, None).await;
    }

    pub fn direct_stream_url(&self, item_id: &str, source: &MediaSourceInfo, play_session_id: Option<&str>, audio: bool) -> String {
        let path = if audio { format!("Audio/{item_id}/stream") } else { format!("Videos/{item_id}/stream") };
        let q = Q::new()
            .s("static", true)
            .opt("mediaSourceId", source.id.as_deref())
            .s("deviceId", &self.device_id)
            .opt("playSessionId", play_session_id)
            .opt("tag", source.e_tag.as_deref())
            .opt("liveStreamId", source.live_stream_id.as_deref());
        self.url(&path, &q)
    }

    /// Audio for the music player: the server direct-plays or transcodes to what GStreamer plays.
    pub fn universal_audio_url(&self, item_id: &str, max_bitrate: i64) -> String {
        let q = Q::new()
            .opt("userId", self.user_id.as_deref())
            .s("deviceId", &self.device_id)
            .s("maxStreamingBitrate", max_bitrate)
            .s("container", "opus,webm|opus,mp3,aac,m4a|aac,m4b|aac,flac,webma,webm|webma,wav,ogg")
            .s("transcodingContainer", "mp3")
            .s("transcodingProtocol", "http")
            .s("audioCodec", "mp3")
            .s("enableRedirection", true)
            .s("enableRemoteMedia", false);
        self.url(&format!("Audio/{item_id}/universal"), &q)
    }

    // ---------- remote control of other sessions ----------

    pub async fn sessions(&self, controllable_only: bool, active_within_seconds: Option<i32>) -> Result<Vec<SessionInfo>> {
        let q = Q::new().opt("controllableByUserId", if controllable_only { self.user_id.as_deref() } else { None }).opt("activeWithinSeconds", active_within_seconds);
        self.get("Sessions", &q).await
    }

    pub async fn session_playstate(&self, session_id: &str, command: &str, seek_ticks: Option<i64>) -> Result<()> {
        self.post_unit(&format!("Sessions/{session_id}/Playing/{command}"), &Q::new().opt("seekPositionTicks", seek_ticks), None).await
    }

    pub async fn session_play(&self, session_id: &str, item_ids: &[String], start_ticks: Option<i64>) -> Result<()> {
        self.post_unit(&format!("Sessions/{session_id}/Playing"), &Q::new().s("playCommand", "PlayNow").list("itemIds", item_ids).opt("startPositionTicks", start_ticks), None).await
    }

    pub async fn session_message(&self, session_id: &str, header: &str, text: &str) -> Result<()> {
        self.post_unit(&format!("Sessions/{session_id}/Message"), &Q::new(), Some(&json!({"Header": header, "Text": text, "TimeoutMs": 8000}))).await
    }

    pub async fn session_general_command(&self, session_id: &str, command: &str) -> Result<()> {
        self.post_unit(&format!("Sessions/{session_id}/Command/{command}"), &Q::new(), None).await
    }
}
