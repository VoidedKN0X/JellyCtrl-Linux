// SPDX-License-Identifier: GPL-3.0-only
//! Works out how to play an item (PlaybackResolver.kt): asks the server for playback info with the
//! device profile and picks the stream address, the tracks and the subtitles to side-load. Downloads
//! play from their file.

use anyhow::Result;

use crate::api::Client;
use crate::api::models::{Item, MediaSourceInfo, MediaStream, ms_to_ticks};
use crate::api::playback::PlaybackRequest;
use crate::i18n::{f, t};
use crate::ui::util::Message;

/// An external subtitle file. `jellyfin_index` is its MediaStream index.
#[derive(Clone, Debug, PartialEq)]
pub struct ExternalSub {
    pub jellyfin_index: i32,
    pub url: String,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
}

/// Which subtitle shows, in engine terms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SubSelection {
    Off,
    /// nth embedded subtitle track in file order (0-based).
    Embedded(i32),
    External(i32),
}

#[derive(Clone, Debug)]
pub struct Resolved {
    pub url: String,
    /// A server-converted HLS stream (GStreamer finds that out itself; kept as Android has it).
    #[allow(dead_code)]
    pub is_hls: bool,
    /// DirectPlay, DirectStream or Transcode.
    pub play_method: String,
    pub source: MediaSourceInfo,
    pub play_session_id: Option<String>,
    pub audio_index: Option<i32>,
    pub subtitle_index: Option<i32>,
    pub external_subs: Vec<ExternalSub>,
    pub audio_ordinal: Option<i32>,
    pub subtitle: SubSelection,
    pub offline: bool,
}

impl Resolved {
    pub fn audio_streams(&self) -> Vec<MediaStream> {
        self.source.media_streams.iter().filter(|s| s.is("Audio")).cloned().collect()
    }
    pub fn subtitle_streams(&self) -> Vec<MediaStream> {
        self.source.media_streams.iter().filter(|s| s.is("Subtitle")).cloned().collect()
    }
    pub fn is_transcoding(&self) -> bool {
        self.play_method == "Transcode"
    }
}

fn playback_error(code: &str) -> String {
    match code {
        "NotAllowed" => t("This account isn't allowed to play this").into(),
        "NoCompatibleStream" => t("No compatible stream - try another player engine in settings").into(),
        "RateLimitExceeded" => t("Too many streams on this server right now").into(),
        _ => f("Playback error: {a0}", &[("a0", &code)]),
    }
}

/// Asks the server how to play `item_id`. `subtitle_index`: None = the server's default, -1 = off.
#[allow(clippy::too_many_arguments)]
pub async fn resolve(client: &Client, item_id: &str, max_bitrate: i64, start_ms: i64, media_source_id: Option<String>, audio_index: Option<i32>, subtitle_index: Option<i32>, force_transcode: bool) -> Result<Resolved> {
    let info = client
        .playback_info(&PlaybackRequest {
            item_id: item_id.to_string(),
            device_profile: super::profiles::universal(max_bitrate),
            max_bitrate,
            start_ticks: ms_to_ticks(start_ms),
            media_source_id: media_source_id.clone(),
            audio_stream_index: audio_index,
            subtitle_stream_index: subtitle_index,
            enable_direct_play: !force_transcode,
            enable_direct_stream: !force_transcode,
            enable_transcoding: true,
            live_stream_id: None,
        })
        .await?;
    if let Some(code) = &info.error_code {
        return Err(Message(playback_error(code)).into());
    }
    let source = info
        .media_sources
        .iter()
        .find(|s| media_source_id.is_none() || s.id == media_source_id)
        .or(info.media_sources.first())
        .cloned()
        .ok_or_else(|| Message(t("The server returned no playable media").into()))?;
    let audio = audio_index.or(source.default_audio_stream_index);
    let sub = match subtitle_index {
        None => source.default_subtitle_stream_index.filter(|i| *i >= 0),
        Some(-1) => None,
        Some(i) => Some(i),
    };
    let direct = (source.supports_direct_play || source.supports_direct_stream) && !force_transcode;
    let (url, hls, method) = if direct {
        let remote = source.is_remote && source.protocol.as_deref() == Some("Http") && source.path.as_deref().is_some_and(|p| p.to_lowercase().starts_with("http"));
        let u = if remote { source.path.clone().unwrap_or_default() } else { client.direct_stream_url(item_id, &source, info.play_session_id.as_deref(), false) };
        (u, false, if source.supports_direct_play { "DirectPlay" } else { "DirectStream" })
    } else if let Some(tu) = &source.transcoding_url {
        let hls = source.transcoding_sub_protocol.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("hls")) || tu.contains(".m3u8");
        (client.absolute(tu), hls, "Transcode")
    } else {
        return Err(Message(t("This file can't be played or transcoded for this device").into()).into());
    };
    let embedded_audio: Vec<&MediaStream> = source.media_streams.iter().filter(|s| s.is("Audio") && !s.is_external).collect();
    let embedded_subs: Vec<&MediaStream> = source.media_streams.iter().filter(|s| s.is("Subtitle") && !s.is_external).collect();
    let externals: Vec<ExternalSub> = source
        .media_streams
        .iter()
        .filter(|s| s.is("Subtitle") && s.delivery_method.as_deref() == Some("External") && s.delivery_url.is_some())
        .map(|s| ExternalSub {
            jellyfin_index: s.index,
            url: client.absolute(s.delivery_url.as_deref().unwrap_or("")),
            codec: s.codec.clone(),
            language: s.language.clone(),
            title: s.display_title.clone().or(s.title.clone()),
        })
        .collect();
    let audio_ordinal = if method == "Transcode" { None } else { embedded_audio.iter().position(|s| Some(s.index) == audio).map(|p| p as i32) };
    let sub_sel = match sub {
        None => SubSelection::Off,
        Some(i) if externals.iter().any(|e| e.jellyfin_index == i) => SubSelection::External(i),
        Some(_) if method == "Transcode" => SubSelection::Off,
        Some(i) => embedded_subs.iter().position(|s| s.index == i).map(|p| SubSelection::Embedded(p as i32)).unwrap_or(SubSelection::Off),
    };
    let side_load = if method == "Transcode" { externals.into_iter().filter(|e| Some(e.jellyfin_index) == sub).collect() } else { externals };
    Ok(Resolved {
        url,
        is_hls: hls,
        play_method: method.into(),
        source,
        play_session_id: info.play_session_id,
        audio_index: audio,
        subtitle_index: sub,
        external_subs: side_load,
        audio_ordinal,
        subtitle: sub_sel,
        offline: false,
    })
}

/// A downloaded file, with the subtitles saved next to it.
pub fn offline(item: &Item, path: &std::path::Path, subtitles: Vec<(std::path::PathBuf, Option<String>, Option<String>)>) -> Resolved {
    let original = item.media_sources.first().cloned().unwrap_or_else(|| MediaSourceInfo { id: Some(item.id.clone()), media_streams: item.media_streams.clone(), ..Default::default() });
    // Saved subtitles are numbered after the file's own streams.
    let base = original.media_streams.iter().map(|s| s.index).max().unwrap_or(0) + 1;
    let mut source = original.clone();
    source.media_streams.retain(|s| !s.is_external);
    let mut externals = vec![];
    for (i, (p, lang, title)) in subtitles.into_iter().enumerate() {
        let idx = base + i as i32;
        let codec = p.extension().map(|e| e.to_string_lossy().to_lowercase());
        source.media_streams.push(MediaStream {
            codec: codec.clone(),
            language: lang.clone(),
            title: title.clone(),
            display_title: title.clone().or(lang.clone()),
            kind: Some("Subtitle".into()),
            index: idx,
            is_external: true,
            is_text_subtitle_stream: true,
            delivery_method: Some("External".into()),
            ..Default::default()
        });
        externals.push(ExternalSub { jellyfin_index: idx, url: gtk::glib::filename_to_uri(&p, None).map(|u| u.to_string()).unwrap_or_default(), codec, language: lang, title: title.or_else(|| None) });
    }
    let audio = source.default_audio_stream_index;
    let embedded_audio: Vec<&MediaStream> = source.media_streams.iter().filter(|s| s.is("Audio") && !s.is_external).collect();
    let embedded_subs: Vec<&MediaStream> = source.media_streams.iter().filter(|s| s.is("Subtitle") && !s.is_external).collect();
    let sub = source.default_subtitle_stream_index.filter(|i| *i >= 0);
    let sub_sel = match sub {
        None => SubSelection::Off,
        Some(i) => embedded_subs.iter().position(|s| s.index == i).map(|p| SubSelection::Embedded(p as i32)).unwrap_or(SubSelection::Off),
    };
    Resolved {
        url: gtk::glib::filename_to_uri(path, None).map(|u| u.to_string()).unwrap_or_default(),
        is_hls: false,
        play_method: "DirectPlay".into(),
        audio_ordinal: embedded_audio.iter().position(|s| Some(s.index) == audio).map(|p| p as i32),
        subtitle_index: if sub_sel == SubSelection::Off { None } else { sub },
        source,
        play_session_id: None,
        audio_index: audio,
        external_subs: externals,
        subtitle: sub_sel,
        offline: true,
    }
}
