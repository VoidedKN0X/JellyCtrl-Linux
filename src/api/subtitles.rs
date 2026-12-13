// SPDX-License-Identifier: GPL-3.0-only
//! Subtitle search through the server's subtitle plugins (SubtitleApi.kt): OpenSubtitles and the
//! like do the searching, never JellyCtrl.

use anyhow::Result;
use serde::Deserialize;
use serde_json::Value;

use super::models::{Item, MediaStream};
use super::{Client, Q};

/// One result from the server's subtitle providers.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RemoteSubtitleInfo {
    pub id: Option<String>,
    #[serde(rename = "ThreeLetterISOLanguageName")]
    pub three_letter_iso_language_name: Option<String>,
    pub provider_name: Option<String>,
    pub name: Option<String>,
    pub format: Option<String>,
    pub author: Option<String>,
    pub comment: Option<String>,
    pub community_rating: Option<f32>,
    pub download_count: Option<i32>,
    pub is_hash_match: Option<bool>,
    pub forced: Option<bool>,
    pub hearing_impaired: Option<bool>,
    pub ai_translated: Option<bool>,
    pub machine_translated: Option<bool>,
}

/// A language the server knows (/Localization/Cultures).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct CultureDto {
    pub name: Option<String>,
    pub display_name: Option<String>,
    #[serde(rename = "TwoLetterISOLanguageName")]
    pub two_letter: Option<String>,
    #[serde(rename = "ThreeLetterISOLanguageName")]
    pub three_letter: Option<String>,
    #[serde(rename = "ThreeLetterISOLanguageNames")]
    pub three_letter_names: Vec<String>,
}

impl CultureDto {
    pub fn codes(&self) -> Vec<String> {
        let mut v: Vec<String> = self.three_letter.iter().chain(self.three_letter_names.iter()).map(|s| s.to_lowercase()).collect();
        v.dedup();
        v
    }
}

/// Files are told apart by their path (or their description): indexes can move when one is added.
fn subtitle_key(s: &MediaStream) -> String {
    s.path.clone().unwrap_or_else(|| format!("{}|{}|{}|{}", s.display_title.as_deref().unwrap_or(""), s.title.as_deref().unwrap_or(""), s.language.as_deref().unwrap_or(""), s.codec.as_deref().unwrap_or("")))
}

fn subtitle_streams(item: &Item, source_id: Option<&str>) -> Vec<MediaStream> {
    let source = item.media_sources.iter().find(|s| source_id.is_none() || s.id.as_deref() == source_id).or(item.media_sources.first());
    source.map(|s| s.media_streams.clone()).unwrap_or_else(|| item.media_streams.clone()).into_iter().filter(|s| s.is("Subtitle")).collect()
}

impl Client {
    pub async fn search_remote_subtitles(&self, item_id: &str, language: &str) -> Result<Vec<RemoteSubtitleInfo>> {
        self.get(&format!("Items/{item_id}/RemoteSearch/Subtitles/{language}"), &Q::new()).await
    }

    pub async fn download_remote_subtitle(&self, item_id: &str, subtitle_id: &str) -> Result<()> {
        self.post_unit(&format!("Items/{item_id}/RemoteSearch/Subtitles/{subtitle_id}"), &Q::new(), None).await
    }

    pub async fn cultures(&self) -> Result<Vec<CultureDto>> {
        self.get("Localization/Cultures", &Q::new()).await
    }

    /// How many subtitle providers the server has, or None when it doesn't say.
    pub async fn subtitle_provider_count(&self) -> Option<usize> {
        let v: Value = self.get("Libraries/AvailableOptions", &Q::new().s("libraryContentType", "movies").s("isNewLibrary", false)).await.ok()?;
        v.get("SubtitleFetchers").and_then(|a| a.as_array()).map(|a| a.len())
    }

    /// Your preferred subtitle language from your Jellyfin settings ("" when not set).
    pub async fn preferred_subtitle_language(&self) -> String {
        self.current_user_raw().await.ok().and_then(|u| u.pointer("/Configuration/SubtitleLanguagePreference").and_then(|v| v.as_str()).map(str::to_string)).unwrap_or_default()
    }

    /// Downloads `subtitle_id` to the server, then waits (about 15 s at most) for the item to list
    /// it. The new subtitle stream of source `source_id`, or None when it hasn't shown up yet.
    pub async fn download_subtitle_and_find(&self, item_id: &str, source_id: Option<&str>, subtitle_id: &str) -> Result<Option<MediaStream>> {
        let before: std::collections::HashSet<String> = match self.item(item_id).await {
            Ok(i) => subtitle_streams(&i, source_id).iter().map(subtitle_key).collect(),
            Err(_) => Default::default(),
        };
        self.download_remote_subtitle(item_id, subtitle_id).await?;
        for attempt in 0..10 {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            }
            let Ok(i) = self.item(item_id).await else { continue };
            if let Some(s) = subtitle_streams(&i, source_id).into_iter().find(|s| s.is_external && !before.contains(&subtitle_key(s))) {
                return Ok(Some(s));
            }
        }
        Ok(None)
    }
}
