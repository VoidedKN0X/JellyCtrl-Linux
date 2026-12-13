// SPDX-License-Identifier: GPL-3.0-only
//! Sign-in, browsing, user data, playlists, collections and item management (LibraryApi.kt).
//! Endpoints target Jellyfin 10.9+ (userId as a query parameter).

use anyhow::Result;
use serde_json::{Value, json};

use super::models::*;
use super::{Client, Q};

pub const LIST_FIELDS: [&str; 8] = ["PrimaryImageAspectRatio", "Overview", "ChildCount", "RecursiveItemCount", "ParentId", "DateCreated", "Genres", "MediaSourceCount"];
pub const DETAIL_FIELDS: [&str; 23] = [
    "Overview", "Genres", "Studios", "People", "Taglines", "ExternalUrls", "ProviderIds", "MediaSources", "MediaStreams", "Chapters", "Trickplay", "RemoteTrailers", "Tags", "ParentId", "DateCreated",
    "PrimaryImageAspectRatio", "ChildCount", "RecursiveItemCount", "CanDelete", "CanDownload", "Path", "OriginalTitle", "AirTime",
];

/// A list of items to ask for (ItemQuery).
#[derive(Clone, Debug)]
pub struct ItemQuery {
    pub parent_id: Option<String>,
    pub include_item_types: Vec<String>,
    pub exclude_item_types: Vec<String>,
    pub recursive: bool,
    pub sort_by: Vec<String>,
    /// "Ascending" or "Descending".
    pub sort_order: String,
    /// IsPlayed, IsUnplayed, IsFavorite, IsResumable
    pub filters: Vec<String>,
    pub genres: Vec<String>,
    pub years: Vec<i32>,
    pub search_term: Option<String>,
    pub person_ids: Vec<String>,
    pub artist_ids: Vec<String>,
    pub album_artist_ids: Vec<String>,
    pub studio_ids: Vec<String>,
    pub media_types: Vec<String>,
    pub name_starts_with: Option<String>,
    pub is_favorite: Option<bool>,
    pub tags: Vec<String>,
    pub fields: Vec<String>,
}

impl Default for ItemQuery {
    fn default() -> Self {
        Self {
            parent_id: None,
            include_item_types: vec![],
            exclude_item_types: vec![],
            recursive: true,
            sort_by: vec!["SortName".into()],
            sort_order: "Ascending".into(),
            filters: vec![],
            genres: vec![],
            years: vec![],
            search_term: None,
            person_ids: vec![],
            artist_ids: vec![],
            album_artist_ids: vec![],
            studio_ids: vec![],
            media_types: vec![],
            name_starts_with: None,
            is_favorite: None,
            tags: vec![],
            fields: LIST_FIELDS.iter().map(|s| s.to_string()).collect(),
        }
    }
}

pub fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

impl Client {
    // ---------- server & auth ----------

    pub async fn public_system_info(&self) -> Result<PublicSystemInfo> {
        self.get("System/Info/Public", &Q::new()).await
    }

    pub async fn public_users(&self) -> Vec<UserDto> {
        self.get("Users/Public", &Q::new()).await.unwrap_or_default()
    }

    pub async fn authenticate_by_name(&self, username: &str, password: &str) -> Result<AuthenticationResult> {
        self.post("Users/AuthenticateByName", &Q::new(), Some(&json!({"Username": username, "Pw": password}))).await
    }

    pub async fn quick_connect_enabled(&self) -> bool {
        self.get::<bool>("QuickConnect/Enabled", &Q::new()).await.unwrap_or(false)
    }

    pub async fn quick_connect_initiate(&self) -> Result<QuickConnectResult> {
        self.post("QuickConnect/Initiate", &Q::new(), None).await
    }

    pub async fn quick_connect_state(&self, secret: &str) -> Result<QuickConnectResult> {
        self.get("QuickConnect/Connect", &Q::new().s("secret", secret)).await
    }

    pub async fn authenticate_with_quick_connect(&self, secret: &str) -> Result<AuthenticationResult> {
        self.post("Users/AuthenticateWithQuickConnect", &Q::new(), Some(&json!({"Secret": secret}))).await
    }

    /// Approves a Quick Connect code shown on another device.
    pub async fn quick_connect_authorize(&self, code: &str) -> Result<bool> {
        self.post("QuickConnect/Authorize", &Q::new().s("code", code).opt("userId", self.user_id.as_deref()), None).await
    }

    pub async fn logout(&self) -> Result<()> {
        self.post_unit("Sessions/Logout", &Q::new(), None).await
    }

    pub async fn current_user(&self) -> Result<UserDto> {
        self.get("Users/Me", &Q::new()).await
    }

    pub async fn current_user_raw(&self) -> Result<Value> {
        self.get("Users/Me", &Q::new()).await
    }

    pub async fn update_user_configuration(&self, config: &Value) -> Result<()> {
        self.post_unit("Users/Configuration", &Q::new().s("userId", self.user()?), Some(config)).await
    }

    pub async fn change_own_password(&self, current: &str, new: &str) -> Result<()> {
        self.post_unit("Users/Password", &Q::new().s("userId", self.user()?), Some(&json!({"CurrentPw": current, "NewPw": new}))).await
    }

    // ---------- browsing ----------

    pub async fn user_views(&self) -> Result<Vec<Item>> {
        Ok(self.get::<ItemsResult>("UserViews", &Q::new().s("userId", self.user()?)).await?.items)
    }

    pub async fn resume_items(&self, media_type: &str, limit: i32) -> Result<Vec<Item>> {
        let q = Q::new()
            .s("userId", self.user()?)
            .s("mediaTypes", media_type)
            .s("limit", limit)
            .list("fields", &LIST_FIELDS)
            .s("enableImageTypes", "Primary,Backdrop,Thumb")
            .s("imageTypeLimit", 1);
        Ok(self.get::<ItemsResult>("UserItems/Resume", &q).await?.items)
    }

    pub async fn next_up(&self, limit: i32, series_id: Option<&str>) -> Result<Vec<Item>> {
        let q = Q::new()
            .s("userId", self.user()?)
            .s("limit", limit)
            .opt("seriesId", series_id)
            .list("fields", &LIST_FIELDS)
            .s("enableResumable", false)
            .s("enableRewatching", false);
        Ok(self.get::<ItemsResult>("Shows/NextUp", &q).await?.items)
    }

    /// Episodes that air from yesterday on, soonest first.
    pub async fn upcoming_episodes(&self, limit: i32) -> Result<Vec<Item>> {
        let q = Q::new().s("userId", self.user()?).s("limit", limit).list("fields", &LIST_FIELDS).s("enableImageTypes", "Primary,Backdrop,Thumb").s("imageTypeLimit", 1);
        Ok(self.get::<ItemsResult>("Shows/Upcoming", &q).await?.items)
    }

    pub async fn latest(&self, parent_id: &str, limit: i32) -> Result<Vec<Item>> {
        let q = Q::new().s("userId", self.user()?).s("parentId", parent_id).s("limit", limit).list("fields", &LIST_FIELDS).s("groupItems", true);
        self.get("Items/Latest", &q).await
    }

    pub async fn items(&self, iq: &ItemQuery, start_index: i32, limit: i32) -> Result<ItemsResult> {
        let q = Q::new()
            .s("userId", self.user()?)
            .opt("parentId", iq.parent_id.as_deref())
            .list("includeItemTypes", &iq.include_item_types)
            .list("excludeItemTypes", &iq.exclude_item_types)
            .s("recursive", iq.recursive)
            .list("sortBy", &iq.sort_by)
            .s("sortOrder", &iq.sort_order)
            .list("filters", &iq.filters)
            .opt("genres", if iq.genres.is_empty() { None } else { Some(iq.genres.join("|")) })
            .list("years", &iq.years.iter().map(|y| y.to_string()).collect::<Vec<_>>())
            .opt("searchTerm", iq.search_term.as_deref())
            .list("personIds", &iq.person_ids)
            .list("artistIds", &iq.artist_ids)
            .list("albumArtistIds", &iq.album_artist_ids)
            .list("studioIds", &iq.studio_ids)
            .list("mediaTypes", &iq.media_types)
            .opt("nameStartsWith", iq.name_starts_with.as_deref())
            .opt("isFavorite", iq.is_favorite)
            .opt("tags", if iq.tags.is_empty() { None } else { Some(iq.tags.join("|")) })
            .list("fields", &iq.fields)
            .s("startIndex", start_index)
            .s("limit", limit)
            .s("enableTotalRecordCount", true)
            .s("imageTypeLimit", 1);
        self.get("Items", &q).await
    }

    /// The items with these ids, in the order asked for; ids the user can't see are left out.
    pub async fn items_by_ids(&self, ids: &[String]) -> Result<Vec<Item>> {
        let mut found = std::collections::HashMap::new();
        for chunk in ids.chunks(100) {
            let r: ItemsResult = self.get("Items", &Q::new().s("userId", self.user()?).list("ids", chunk).list("fields", &LIST_FIELDS)).await?;
            for it in r.items {
                found.insert(it.id.replace('-', "").to_lowercase(), it);
            }
        }
        Ok(ids.iter().filter_map(|i| found.get(&i.replace('-', "").to_lowercase()).cloned()).collect())
    }

    pub async fn item(&self, id: &str) -> Result<Item> {
        self.get(&format!("Items/{id}"), &Q::new().s("userId", self.user()?).list("fields", &DETAIL_FIELDS)).await
    }

    pub async fn item_raw(&self, id: &str) -> Result<Value> {
        self.get(&format!("Items/{id}"), &Q::new().s("userId", self.user()?).list("fields", &DETAIL_FIELDS)).await
    }

    pub async fn seasons(&self, series_id: &str) -> Result<Vec<Item>> {
        Ok(self.get::<ItemsResult>(&format!("Shows/{series_id}/Seasons"), &Q::new().s("userId", self.user()?).list("fields", &LIST_FIELDS)).await?.items)
    }

    pub async fn episodes(&self, series_id: &str, season_id: Option<&str>) -> Result<Vec<Item>> {
        let mut fields: Vec<&str> = LIST_FIELDS.to_vec();
        fields.extend(["MediaSources", "Path"]);
        let q = Q::new().s("userId", self.user()?).opt("seasonId", season_id).list("fields", &fields);
        Ok(self.get::<ItemsResult>(&format!("Shows/{series_id}/Episodes"), &q).await?.items)
    }

    pub async fn similar(&self, id: &str, limit: i32) -> Result<Vec<Item>> {
        Ok(self.get::<ItemsResult>(&format!("Items/{id}/Similar"), &Q::new().s("userId", self.user()?).s("limit", limit).list("fields", &LIST_FIELDS)).await?.items)
    }

    pub async fn special_features(&self, id: &str) -> Vec<Item> {
        let Ok(u) = self.user() else { return vec![] };
        self.get(&format!("Items/{id}/SpecialFeatures"), &Q::new().s("userId", u)).await.unwrap_or_default()
    }

    pub async fn local_trailers(&self, id: &str) -> Vec<Item> {
        let Ok(u) = self.user() else { return vec![] };
        self.get(&format!("Items/{id}/LocalTrailers"), &Q::new().s("userId", u)).await.unwrap_or_default()
    }

    pub async fn genres(&self, parent_id: Option<&str>, include_item_types: &[String]) -> Result<Vec<Item>> {
        let q = Q::new().s("userId", self.user()?).opt("parentId", parent_id).list("includeItemTypes", include_item_types).s("sortBy", "SortName");
        Ok(self.get::<ItemsResult>("Genres", &q).await?.items)
    }

    pub async fn album_artists(&self, parent_id: Option<&str>, start_index: i32, limit: i32) -> Result<ItemsResult> {
        let q = Q::new()
            .s("userId", self.user()?)
            .opt("parentId", parent_id)
            .s("startIndex", start_index)
            .s("limit", limit)
            .s("sortBy", "SortName")
            .list("fields", &LIST_FIELDS)
            .s("enableTotalRecordCount", true);
        self.get("Artists/AlbumArtists", &q).await
    }

    pub async fn instant_mix(&self, id: &str, limit: i32) -> Result<Vec<Item>> {
        Ok(self.get::<ItemsResult>(&format!("Items/{id}/InstantMix"), &Q::new().s("userId", self.user()?).s("limit", limit).list("fields", &LIST_FIELDS)).await?.items)
    }

    pub async fn lyrics(&self, id: &str) -> Option<LyricDto> {
        self.get(&format!("Audio/{id}/Lyrics"), &Q::new()).await.ok()
    }

    // ---------- user data ----------

    pub async fn set_played(&self, id: &str, played: bool) -> Result<()> {
        let q = Q::new().s("userId", self.user()?);
        if played { self.post_unit(&format!("UserPlayedItems/{id}"), &q, None).await } else { self.delete_unit(&format!("UserPlayedItems/{id}"), &q).await }
    }

    pub async fn set_favorite(&self, id: &str, favorite: bool) -> Result<()> {
        let q = Q::new().s("userId", self.user()?);
        if favorite { self.post_unit(&format!("UserFavoriteItems/{id}"), &q, None).await } else { self.delete_unit(&format!("UserFavoriteItems/{id}"), &q).await }
    }

    // ---------- playlists & collections ----------

    pub async fn playlist_items(&self, playlist_id: &str) -> Result<Vec<Item>> {
        Ok(self.get::<ItemsResult>(&format!("Playlists/{playlist_id}/Items"), &Q::new().s("userId", self.user()?).list("fields", &LIST_FIELDS)).await?.items)
    }

    pub async fn create_playlist(&self, name: &str, ids: &[String], media_type: Option<&str>) -> Result<String> {
        let mut body = json!({"Name": name, "UserId": self.user()?, "Ids": ids});
        if let Some(m) = media_type {
            body["MediaType"] = json!(m);
        }
        let r: Value = self.post("Playlists", &Q::new(), Some(&body)).await?;
        Ok(r.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string())
    }

    pub async fn add_to_playlist(&self, playlist_id: &str, ids: &[String]) -> Result<()> {
        self.post_unit(&format!("Playlists/{playlist_id}/Items"), &Q::new().list("ids", ids).s("userId", self.user()?), None).await
    }

    pub async fn remove_from_playlist(&self, playlist_id: &str, entry_ids: &[String]) -> Result<()> {
        self.delete_unit(&format!("Playlists/{playlist_id}/Items"), &Q::new().list("entryIds", entry_ids)).await
    }

    pub async fn create_collection(&self, name: &str, ids: &[String]) -> Result<String> {
        let r: Value = self.post("Collections", &Q::new().s("name", name).list("ids", ids), None).await?;
        Ok(r.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string())
    }

    pub async fn add_to_collection(&self, collection_id: &str, ids: &[String]) -> Result<()> {
        self.post_unit(&format!("Collections/{collection_id}/Items"), &Q::new().list("ids", ids), None).await
    }

    // ---------- item management ----------

    pub async fn delete_item(&self, id: &str) -> Result<()> {
        self.delete_unit(&format!("Items/{id}"), &Q::new()).await
    }

    pub async fn refresh_item(&self, id: &str, replace_all: bool) -> Result<()> {
        let q = Q::new()
            .s("metadataRefreshMode", "FullRefresh")
            .s("imageRefreshMode", "FullRefresh")
            .s("replaceAllMetadata", replace_all)
            .s("replaceAllImages", replace_all);
        self.post_unit(&format!("Items/{id}/Refresh"), &q, None).await
    }

    pub async fn update_item(&self, id: &str, raw: &Value) -> Result<()> {
        self.post_unit(&format!("Items/{id}"), &Q::new(), Some(raw)).await
    }

    /// The original file (downloads authenticate it with the header).
    pub fn download_url(&self, id: &str) -> String {
        self.url(&format!("Items/{id}/Download"), &Q::new())
    }

    /// Movies or series with their provider ids and year (to find what ArrCtrl points at).
    pub async fn items_with_provider_ids(&self, kind: &str, search_term: Option<&str>, start_index: i32, limit: i32) -> Result<ItemsResult> {
        let q = Q::new()
            .s("userId", self.user()?)
            .s("includeItemTypes", kind)
            .s("recursive", true)
            .opt("searchTerm", search_term)
            .s("fields", "ProviderIds")
            .s("enableImages", false)
            .s("enableUserData", false)
            .s("enableTotalRecordCount", true)
            .s("startIndex", start_index)
            .s("limit", limit);
        self.get("Items", &q).await
    }

    // ---------- images ----------

    /// Primary artwork, falling back to the series', album's or channel's (as Jellyfin's web client).
    pub fn primary_image(&self, item: &Item, width: i32) -> Option<String> {
        if let Some(t) = item.image_tags.get("Primary") {
            return Some(self.image_url(&item.id, "Primary", Some(t), Some(width), None));
        }
        if matches!(item.kind(), "Episode" | "Season") {
            if let (Some(t), Some(s)) = (&item.series_primary_image_tag, &item.series_id) {
                return Some(self.image_url(s, "Primary", Some(t), Some(width), None));
            }
        }
        if let (Some(t), Some(a)) = (&item.album_primary_image_tag, &item.album_id) {
            return Some(self.image_url(a, "Primary", Some(t), Some(width), None));
        }
        if let (Some(t), Some(c)) = (&item.channel_primary_image_tag, &item.channel_id) {
            return Some(self.image_url(c, "Primary", Some(t), Some(width), None));
        }
        None
    }

    pub fn backdrop_image(&self, item: &Item, width: i32) -> Option<String> {
        if let Some(t) = item.backdrop_image_tags.first() {
            return Some(self.image_url(&item.id, "Backdrop", Some(t), Some(width), Some(0)));
        }
        if let (Some(t), Some(p)) = (item.parent_backdrop_image_tags.first(), &item.parent_backdrop_item_id) {
            return Some(self.image_url(p, "Backdrop", Some(t), Some(width), Some(0)));
        }
        None
    }

    /// Landscape artwork for "continue watching" style cards.
    pub fn landscape_image(&self, item: &Item, width: i32) -> Option<String> {
        if item.kind() == "Episode" {
            if let Some(t) = item.image_tags.get("Primary") {
                return Some(self.image_url(&item.id, "Primary", Some(t), Some(width), None));
            }
        }
        if let Some(t) = item.image_tags.get("Thumb") {
            return Some(self.image_url(&item.id, "Thumb", Some(t), Some(width), None));
        }
        if let (Some(t), Some(p)) = (&item.parent_thumb_image_tag, &item.parent_thumb_item_id) {
            return Some(self.image_url(p, "Thumb", Some(t), Some(width), None));
        }
        self.backdrop_image(item, width).or_else(|| self.primary_image(item, width))
    }

    pub fn logo_image(&self, item: &Item, width: i32) -> Option<String> {
        if let Some(t) = item.image_tags.get("Logo") {
            return Some(self.image_url(&item.id, "Logo", Some(t), Some(width), None));
        }
        if let (Some(t), Some(p)) = (&item.parent_logo_image_tag, &item.parent_logo_item_id) {
            return Some(self.image_url(p, "Logo", Some(t), Some(width), None));
        }
        None
    }
}
