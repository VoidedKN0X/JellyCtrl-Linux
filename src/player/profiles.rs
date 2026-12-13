// SPDX-License-Identifier: GPL-3.0-only
//! The device profile sent with every playback request (DeviceProfiles.kt). GStreamer with
//! gst-libav plays nearly everything, like mpv on Android, so every format is offered for direct
//! play and the server only converts when the quality limit asks for it.

use serde_json::{Value, json};

const TEXT_SUBS: [&str; 10] = ["srt", "subrip", "vtt", "webvtt", "ass", "ssa", "ttml", "sub", "smi", "mov_text"];
const IMAGE_SUBS: [&str; 6] = ["pgssub", "pgs", "dvdsub", "dvbsub", "vobsub", "sup"];

fn sub(format: &str, method: &str) -> Value {
    json!({"Format": format, "Method": method})
}

/// The profile: everything direct-playable, HLS (H.264/HEVC + AAC/MP3/AC3/E-AC3/Opus/FLAC) when the
/// server has to convert. `passthrough`: Dolby/DTS kept as they are (see `passthrough_codecs`).
pub fn universal(max_bitrate: i64) -> Value {
    let mut subs: Vec<Value> = TEXT_SUBS.iter().chain(IMAGE_SUBS.iter()).map(|f| sub(f, "Embed")).collect();
    subs.extend(TEXT_SUBS.iter().map(|f| sub(f, "External")));
    subs.extend(IMAGE_SUBS.iter().map(|f| sub(f, "Encode")));
    json!({
        "Name": "JellyCtrl (GStreamer)",
        "MaxStreamingBitrate": max_bitrate,
        "MaxStaticBitrate": max_bitrate,
        "MusicStreamingTranscodingBitrate": 384_000,
        "DirectPlayProfiles": [{"Type": "Video"}, {"Type": "Audio"}],
        "TranscodingProfiles": [
            {
                "Container": "ts", "Type": "Video", "VideoCodec": "h264,hevc",
                "AudioCodec": "aac,mp3,ac3,eac3,opus,flac", "Protocol": "hls", "Context": "Streaming",
                "MaxAudioChannels": "6", "MinSegments": 1, "BreakOnNonKeyFrames": true, "CopyTimestamps": false
            },
            {"Container": "mp3", "Type": "Audio", "AudioCodec": "mp3", "Protocol": "http", "Context": "Streaming", "MaxAudioChannels": "2"}
        ],
        "SubtitleProfiles": subs,
        "CodecProfiles": [],
        "ContainerProfiles": []
    })
}
