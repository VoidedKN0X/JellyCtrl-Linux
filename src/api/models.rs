// SPDX-License-Identifier: GPL-3.0-only
//! Jellyfin's JSON (Models.kt). PascalCase on the wire; every field optional with a default, so a
//! server that leaves something out never breaks a screen.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub const TICKS_PER_MS: i64 = 10_000;

pub fn ticks_to_ms(t: i64) -> i64 {
    t / TICKS_PER_MS
}
pub fn ms_to_ticks(ms: i64) -> i64 {
    ms * TICKS_PER_MS
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PublicSystemInfo {
    pub local_address: Option<String>,
    pub server_name: Option<String>,
    pub version: Option<String>,
    pub product_name: Option<String>,
    pub id: Option<String>,
    pub startup_wizard_completed: Option<bool>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SystemInfo {
    pub server_name: Option<String>,
    pub version: Option<String>,
    pub id: Option<String>,
    pub operating_system: Option<String>,
    pub operating_system_display_name: Option<String>,
    pub has_pending_restart: bool,
    pub has_update_available: bool,
    pub can_self_restart: bool,
    pub local_address: Option<String>,
    pub program_data_path: Option<String>,
    pub cache_path: Option<String>,
    pub log_path: Option<String>,
    pub transcoding_temp_path: Option<String>,
    pub web_path: Option<String>,
    pub encoder_location: Option<String>,
    pub system_architecture: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserPolicy {
    pub is_administrator: bool,
    pub is_disabled: bool,
    pub is_hidden: bool,
    pub enable_remote_control_of_other_users: bool,
    pub enable_content_deletion: bool,
    pub enable_content_downloading: bool,
    pub enable_live_tv_management: bool,
    pub enable_live_tv_access: bool,
}

impl Default for UserPolicy {
    fn default() -> Self {
        Self {
            is_administrator: false,
            is_disabled: false,
            is_hidden: false,
            enable_remote_control_of_other_users: false,
            enable_content_deletion: false,
            enable_content_downloading: true,
            enable_live_tv_management: false,
            enable_live_tv_access: true,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserDto {
    pub name: Option<String>,
    pub server_id: Option<String>,
    pub id: String,
    pub primary_image_tag: Option<String>,
    pub has_password: Option<bool>,
    pub has_configured_password: Option<bool>,
    pub last_login_date: Option<String>,
    pub last_activity_date: Option<String>,
    pub policy: Option<UserPolicy>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AuthenticationResult {
    pub user: Option<UserDto>,
    pub access_token: Option<String>,
    pub server_id: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct QuickConnectResult {
    pub authenticated: bool,
    pub secret: String,
    pub code: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserItemData {
    pub playback_position_ticks: i64,
    pub play_count: i32,
    pub is_favorite: bool,
    pub played: bool,
    pub unplayed_item_count: Option<i32>,
    pub played_percentage: Option<f64>,
    pub likes: Option<bool>,
    pub last_played_date: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct NameIdPair {
    pub name: Option<String>,
    pub id: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct BaseItemPerson {
    pub name: Option<String>,
    pub id: String,
    pub role: Option<String>,
    #[serde(rename = "Type")]
    pub kind: Option<String>,
    pub primary_image_tag: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaUrl {
    pub url: Option<String>,
    pub name: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct ExternalUrl {
    pub name: Option<String>,
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct ChapterInfo {
    pub start_position_ticks: i64,
    pub name: Option<String>,
    pub image_tag: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct TrickplayInfo {
    pub width: i32,
    pub height: i32,
    pub tile_width: i32,
    pub tile_height: i32,
    pub thumbnail_count: i32,
    pub interval: i32,
    pub bandwidth: i64,
}

impl Default for TrickplayInfo {
    fn default() -> Self {
        Self { width: 0, height: 0, tile_width: 10, tile_height: 10, thumbnail_count: 0, interval: 10_000, bandwidth: 0 }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaStream {
    pub codec: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub display_title: Option<String>,
    /// Video, Audio, Subtitle, EmbeddedImage, Data, Lyric
    #[serde(rename = "Type")]
    pub kind: Option<String>,
    pub index: i32,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_external: bool,
    pub is_text_subtitle_stream: bool,
    /// Encode, Embed, External, Hls, Drop
    pub delivery_method: Option<String>,
    pub delivery_url: Option<String>,
    pub channels: Option<i32>,
    pub channel_layout: Option<String>,
    pub bit_rate: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub average_frame_rate: Option<f32>,
    pub real_frame_rate: Option<f32>,
    pub profile: Option<String>,
    pub video_range: Option<String>,
    pub video_range_type: Option<String>,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<i32>,
    pub path: Option<String>,
}

impl MediaStream {
    pub fn is(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSourceInfo {
    pub id: Option<String>,
    pub name: Option<String>,
    pub path: Option<String>,
    /// File, Http, Rtmp, Rtsp, Udp, Rtp, Ftp
    pub protocol: Option<String>,
    pub container: Option<String>,
    pub size: Option<i64>,
    pub bitrate: Option<i64>,
    pub run_time_ticks: Option<i64>,
    pub e_tag: Option<String>,
    pub is_remote: bool,
    pub supports_direct_play: bool,
    pub supports_direct_stream: bool,
    pub supports_transcoding: bool,
    pub transcoding_url: Option<String>,
    pub transcoding_sub_protocol: Option<String>,
    pub transcoding_container: Option<String>,
    pub live_stream_id: Option<String>,
    pub is_infinite_stream: bool,
    pub requires_opening: bool,
    pub media_streams: Vec<MediaStream>,
    pub default_audio_stream_index: Option<i32>,
    pub default_subtitle_stream_index: Option<i32>,
    pub video_type: Option<String>,
}

/// One item: a movie, episode, series, album, song, channel, folder, person… (BaseItemDto).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct Item {
    pub id: String,
    pub name: Option<String>,
    pub original_title: Option<String>,
    pub server_id: Option<String>,
    #[serde(rename = "Type")]
    pub kind: Option<String>,
    pub collection_type: Option<String>,
    pub media_type: Option<String>,
    pub is_folder: bool,
    pub overview: Option<String>,
    pub taglines: Vec<String>,
    pub production_year: Option<i32>,
    pub premiere_date: Option<String>,
    pub end_date: Option<String>,
    pub start_date: Option<String>,
    pub date_created: Option<String>,
    pub official_rating: Option<String>,
    pub community_rating: Option<f32>,
    pub critic_rating: Option<f32>,
    pub run_time_ticks: Option<i64>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub studios: Vec<NameIdPair>,
    pub genre_items: Vec<NameIdPair>,
    pub people: Vec<BaseItemPerson>,
    pub image_tags: HashMap<String, String>,
    pub backdrop_image_tags: Vec<String>,
    pub parent_backdrop_item_id: Option<String>,
    pub parent_backdrop_image_tags: Vec<String>,
    pub parent_thumb_item_id: Option<String>,
    pub parent_thumb_image_tag: Option<String>,
    pub parent_logo_item_id: Option<String>,
    pub parent_logo_image_tag: Option<String>,
    pub parent_id: Option<String>,
    pub series_id: Option<String>,
    pub series_name: Option<String>,
    pub series_primary_image_tag: Option<String>,
    pub season_id: Option<String>,
    pub season_name: Option<String>,
    pub index_number: Option<i32>,
    pub index_number_end: Option<i32>,
    pub parent_index_number: Option<i32>,
    pub user_data: Option<UserItemData>,
    pub child_count: Option<i32>,
    pub recursive_item_count: Option<i32>,
    pub primary_image_aspect_ratio: Option<f64>,
    pub media_sources: Vec<MediaSourceInfo>,
    pub media_streams: Vec<MediaStream>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub album_artist: Option<String>,
    pub album_primary_image_tag: Option<String>,
    pub artists: Vec<String>,
    pub artist_items: Vec<NameIdPair>,
    pub album_artists: Vec<NameIdPair>,
    pub chapters: Vec<ChapterInfo>,
    pub remote_trailers: Vec<MediaUrl>,
    pub local_trailer_count: Option<i32>,
    pub external_urls: Vec<ExternalUrl>,
    pub provider_ids: HashMap<String, Option<String>>,
    pub trickplay: HashMap<String, HashMap<String, TrickplayInfo>>,
    pub status: Option<String>,
    pub air_time: Option<String>,
    pub air_days: Vec<String>,
    pub can_delete: bool,
    pub can_download: bool,
    pub channel_id: Option<String>,
    pub channel_name: Option<String>,
    pub channel_number: Option<String>,
    pub channel_primary_image_tag: Option<String>,
    pub current_program: Option<Box<Item>>,
    pub program_id: Option<String>,
    pub timer_id: Option<String>,
    pub series_timer_id: Option<String>,
    pub is_series: Option<bool>,
    pub is_live: Option<bool>,
    pub is_movie: Option<bool>,
    pub is_news: Option<bool>,
    pub is_kids: Option<bool>,
    pub is_sports: Option<bool>,
    pub episode_title: Option<String>,
    pub container: Option<String>,
    pub path: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub location_type: Option<String>,
    pub playlist_item_id: Option<String>,
    pub normalization_gain: Option<f32>,
}

pub const PLAYABLE_TYPES: [&str; 8] = ["Movie", "Episode", "Video", "MusicVideo", "Audio", "TvChannel", "Recording", "Trailer"];
pub const AUDIO_CONTAINERS: [&str; 4] = ["MusicAlbum", "MusicArtist", "Audio", "AudioBook"];

impl Item {
    pub fn kind(&self) -> &str {
        self.kind.as_deref().unwrap_or("")
    }
    pub fn name(&self) -> &str {
        self.name.as_deref().unwrap_or("")
    }
    pub fn is_playable(&self) -> bool {
        matches!(self.media_type.as_deref(), Some("Video") | Some("Audio")) || PLAYABLE_TYPES.contains(&self.kind())
    }
    pub fn played(&self) -> bool {
        self.user_data.as_ref().is_some_and(|u| u.played)
    }
    pub fn favorite(&self) -> bool {
        self.user_data.as_ref().is_some_and(|u| u.is_favorite)
    }
    pub fn position_ticks(&self) -> i64 {
        self.user_data.as_ref().map(|u| u.playback_position_ticks).unwrap_or(0)
    }
    pub fn provider(&self, key: &str) -> Option<&str> {
        self.provider_ids.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).and_then(|(_, v)| v.as_deref()).filter(|v| !v.is_empty())
    }
    /// The same item, compared without dashes or case (ids come in both forms).
    pub fn same_id(a: &str, b: &str) -> bool {
        a.replace('-', "").eq_ignore_ascii_case(&b.replace('-', ""))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ItemsResult {
    pub items: Vec<Item>,
    pub total_record_count: i32,
    pub start_index: i32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PlaybackInfoResponse {
    pub media_sources: Vec<MediaSourceInfo>,
    pub play_session_id: Option<String>,
    pub error_code: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSegment {
    pub id: Option<String>,
    pub item_id: Option<String>,
    /// Unknown, Commercial, Preview, Recap, Outro, Intro
    #[serde(rename = "Type")]
    pub kind: String,
    pub start_ticks: i64,
    pub end_ticks: i64,
}

impl Default for MediaSegment {
    fn default() -> Self {
        Self { id: None, item_id: None, kind: "Unknown".into(), start_ticks: 0, end_ticks: 0 }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSegmentsResult {
    pub items: Vec<MediaSegment>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct LyricLine {
    pub text: String,
    pub start: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct LyricDto {
    pub lyrics: Vec<LyricLine>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PlayerStateInfo {
    pub position_ticks: Option<i64>,
    pub can_seek: bool,
    pub is_paused: bool,
    pub is_muted: bool,
    pub volume_level: Option<i32>,
    pub play_method: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TranscodingInfo {
    pub audio_codec: Option<String>,
    pub video_codec: Option<String>,
    pub container: Option<String>,
    pub is_video_direct: bool,
    pub is_audio_direct: bool,
    pub bitrate: Option<i64>,
    pub framerate: Option<f32>,
    pub completion_percentage: Option<f64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub transcode_reasons: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SessionInfo {
    pub id: String,
    pub user_id: Option<String>,
    pub user_name: Option<String>,
    pub client: Option<String>,
    pub device_name: Option<String>,
    pub device_id: Option<String>,
    pub application_version: Option<String>,
    pub remote_end_point: Option<String>,
    pub last_activity_date: Option<String>,
    pub is_active: bool,
    pub supports_remote_control: bool,
    pub supports_media_control: bool,
    pub now_playing_item: Option<Item>,
    pub play_state: Option<PlayerStateInfo>,
    pub transcoding_info: Option<TranscodingInfo>,
}
