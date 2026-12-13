// SPDX-License-Identifier: GPL-3.0-only
//! Links between the Ctrl apps.
//! - In: jellyctrl://item?type=movie&tmdb=603&imdb=tt0133093&title=…&year=1999 and
//!   jellyctrl://item?type=episode&tvdb=…&tmdb=…&title=…&season=1&episode=1 (ids and title of the
//!   series) from ArrCtrl's "Play in JellyCtrl" (ExternalLink.kt). Only opens an item's page:
//!   nothing plays or changes without you.
//! - Out: "Open in ArrCtrl" (arrctrl://movie?tmdb=… / arrctrl://series?tvdb=…&tmdb=…) and "Request
//!   in SeerrCtrl" (seerrctrl://movie/<tmdb> / seerrctrl://tv/<tmdb>), offered only when that app
//!   is installed. Only the ids leave JellyCtrl.

use adw::prelude::*;

use crate::api::Client;
use crate::api::models::Item;
use crate::data::accounts;
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::window::Window;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExternalIds {
    pub tmdb: Option<String>,
    pub tvdb: Option<String>,
    pub imdb: Option<String>,
}

impl ExternalIds {
    fn any(&self) -> bool {
        self.tmdb.is_some() || self.tvdb.is_some() || self.imdb.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExternalLink {
    Movie { ids: ExternalIds, title: Option<String>, year: Option<i32> },
    Episode { ids: ExternalIds, title: Option<String>, year: Option<i32>, season: i32, episode: i32 },
}

fn is_number(s: &str) -> bool {
    (1..=10).contains(&s.len()) && s.chars().all(|c| c.is_ascii_digit())
}

/// Reads a jellyctrl://item?… link; None for anything else.
pub fn parse(uri: &str) -> Option<ExternalLink> {
    let u = url::Url::parse(uri).ok()?;
    if !u.scheme().eq_ignore_ascii_case("jellyctrl") || u.host_str() != Some("item") {
        return None;
    }
    let q = |name: &str| u.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.to_string());
    let num = |name: &str| q(name).filter(|v| is_number(v));
    let ids = ExternalIds {
        tmdb: num("tmdb"),
        tvdb: num("tvdb"),
        imdb: q("imdb").filter(|v| v.len() > 2 && v.len() <= 12 && v.starts_with("tt") && v[2..].chars().all(|c| c.is_ascii_digit())),
    };
    let title = q("title").map(|s| s.trim().chars().take(300).collect::<String>()).filter(|s| !s.is_empty());
    let year = q("year").filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit())).and_then(|y| y.parse().ok());
    if !ids.any() && title.is_none() {
        return None;
    }
    match q("type").as_deref() {
        Some("movie") => Some(ExternalLink::Movie { ids, title, year }),
        Some("episode") => {
            let season = num("season")?.parse().ok()?;
            let episode = num("episode")?.parse().ok()?;
            Some(ExternalLink::Episode { ids, title, year, season, episode })
        }
        _ => None,
    }
}

fn matches(item: &Item, ids: &ExternalIds) -> bool {
    item.provider_ids.iter().any(|(k, v)| {
        let Some(v) = v else { return false };
        match k.to_lowercase().as_str() {
            "tmdb" => Some(v) == ids.tmdb.as_ref(),
            "tvdb" => Some(v) == ids.tvdb.as_ref(),
            "imdb" => ids.imdb.as_ref().is_some_and(|i| i.eq_ignore_ascii_case(v)),
            _ => false,
        }
    })
}

/// Finds a movie or series: a quick title search matched by any shared id, or a single result with
/// the same title and year; then, with ids, every item of that type compared by id.
async fn find(c: &Client, kind: &str, ids: &ExternalIds, title: Option<&str>, year: Option<i32>) -> anyhow::Result<Option<Item>> {
    if let Some(title) = title {
        let hits = c.items_with_provider_ids(kind, Some(title), 0, 50).await?.items;
        if let Some(h) = hits.iter().find(|h| matches(h, ids)) {
            return Ok(Some(h.clone()));
        }
        let same: Vec<&Item> = hits.iter().filter(|h| h.name().eq_ignore_ascii_case(title) && (year.is_none() || h.production_year.is_none() || (h.production_year.unwrap() - year.unwrap()).abs() <= 1)).collect();
        if same.len() == 1 {
            return Ok(Some(same[0].clone()));
        }
    }
    if !ids.any() {
        return Ok(None);
    }
    let mut start = 0;
    loop {
        let page = c.items_with_provider_ids(kind, None, start, 500).await?;
        if let Some(h) = page.items.iter().find(|h| matches(h, ids)) {
            return Ok(Some(h.clone()));
        }
        start += page.items.len() as i32;
        if page.items.is_empty() || (page.total_record_count > 0 && start >= page.total_record_count) {
            return Ok(None);
        }
    }
}

/// The Jellyfin item id the link points at, or None when it isn't in your library.
pub async fn resolve(c: &Client, link: &ExternalLink) -> anyhow::Result<Option<String>> {
    match link {
        ExternalLink::Movie { ids, title, year } => Ok(find(c, "Movie", ids, title.as_deref(), *year).await?.map(|i| i.id)),
        ExternalLink::Episode { ids, title, year, season, episode } => {
            let Some(series) = find(c, "Series", ids, title.as_deref(), *year).await? else { return Ok(None) };
            // The episode if it's there; otherwise the series page, the next best thing.
            let eps = c.episodes(&series.id, None).await.unwrap_or_default();
            Ok(Some(eps.iter().find(|e| e.parent_index_number == Some(*season) && e.index_number == Some(*episode)).map(|e| e.id.clone()).unwrap_or(series.id)))
        }
    }
}

/// Opens a jellyctrl:// link: finds the title in your library and shows its page.
pub fn open_external(win: &Window, uri: &str) {
    let Some(link) = parse(uri) else { return };
    let w = win.clone();
    rt::spawn_local(async move {
        let l2 = link.clone();
        let r = rt::run(async move {
            let c = accounts::require()?;
            resolve(&c, &l2).await
        })
        .await;
        match r {
            Ok(Some(id)) => crate::ui::detail::open(&w, &id),
            Ok(None) => {
                let title = match &link {
                    ExternalLink::Movie { title, .. } | ExternalLink::Episode { title, .. } => title.clone(),
                };
                w.toast(&match (title, &link) {
                    (Some(t), _) => f("Couldn't find {a0} in your Jellyfin library", &[("a0", &t)]),
                    (None, ExternalLink::Movie { .. }) => t("Couldn't find this movie in your Jellyfin library").into(),
                    (None, _) => t("Couldn't find this series in your Jellyfin library").into(),
                });
            }
            Err(e) => w.toast(&f("Couldn't look it up in Jellyfin: {a0}", &[("a0", &crate::ui::util::humanize(&e))])),
        }
    });
}

// ---------------------------------------------------------------- out to ArrCtrl and SeerrCtrl

/// Whether the app with this desktop file is installed (as the user's app or system-wide).
pub fn app_installed(desktop_id: &str) -> bool {
    app_info(desktop_id).is_some()
}

fn app_info(desktop_id: &str) -> Option<gtk::gio::AppInfo> {
    gtk::gio::AppInfo::all().into_iter().find(|a| a.id().as_deref() == Some(desktop_id))
}

fn provider_number(item: &Item, key: &str, no_zero: bool) -> Option<String> {
    item.provider(key).map(|v| v.trim().to_string()).filter(|v| is_number(v) && !(no_zero && v.starts_with('0')))
}

/// arrctrl://movie?tmdb=… or arrctrl://series?tvdb=…&tmdb=…, when Jellyfin has the ids.
pub fn arr_link(item: &Item) -> Option<String> {
    match item.kind() {
        "Movie" => provider_number(item, "Tmdb", true).map(|t| format!("arrctrl://movie?tmdb={t}")),
        "Series" => {
            let tvdb = provider_number(item, "Tvdb", true);
            let tmdb = provider_number(item, "Tmdb", true);
            let mut q = vec![];
            if let Some(v) = tvdb {
                q.push(format!("tvdb={v}"));
            }
            if let Some(v) = tmdb {
                q.push(format!("tmdb={v}"));
            }
            (!q.is_empty()).then(|| format!("arrctrl://series?{}", q.join("&")))
        }
        _ => None,
    }
}

/// seerrctrl://movie/<tmdb> or seerrctrl://tv/<tmdb>.
pub fn seerr_link(item: &Item) -> Option<String> {
    let kind = match item.kind() {
        "Movie" => "movie",
        "Series" => "tv",
        _ => return None,
    };
    provider_number(item, "Tmdb", true).map(|t| format!("seerrctrl://{kind}/{t}"))
}

/// Opens `uri` in the Ctrl app with `desktop_id`; `failed` when it can't.
pub fn open_in_app(win: &Window, desktop_id: &str, uri: &str, failed: &str) {
    crate::ui::lock::expect_return();
    let ok = match app_info(desktop_id) {
        Some(app) => app.launch_uris(&[uri], gtk::gio::AppLaunchContext::NONE).is_ok() || app.launch(&[], gtk::gio::AppLaunchContext::NONE).is_ok(),
        None => false,
    };
    if !ok {
        win.toast(failed);
    }
}

pub const ARRCTRL_DESKTOP: &str = "com.vknxworks.ArrCtrl.desktop";
pub const SEERRCTRL_DESKTOP: &str = "com.vknxworks.SeerrCtrl.desktop";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_links() {
        let l = parse("jellyctrl://item?type=movie&tmdb=603&imdb=tt0133093&title=The%20Matrix&year=1999").unwrap();
        assert_eq!(l, ExternalLink::Movie { ids: ExternalIds { tmdb: Some("603".into()), tvdb: None, imdb: Some("tt0133093".into()) }, title: Some("The Matrix".into()), year: Some(1999) });
        assert!(matches!(parse("jellyctrl://item?type=episode&tvdb=81189&season=1&episode=2"), Some(ExternalLink::Episode { season: 1, episode: 2, .. })));
        assert!(parse("jellyctrl://item?type=episode&tvdb=81189").is_none());
        assert!(parse("jellyctrl://other?type=movie&tmdb=1").is_none());
        assert!(parse("jellyctrl://item?type=movie&tmdb=abc").is_none());
    }
}
