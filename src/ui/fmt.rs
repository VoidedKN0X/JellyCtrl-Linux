// SPDX-License-Identifier: GPL-3.0-only
//! Text for items: run times, clocks, sizes, dates, card lines (Images.kt, Cards.kt helpers).

use gtk::glib;

use crate::api::models::{Item, ticks_to_ms};
use crate::i18n::{f, t};

/// "1h 52m" or "48m".
pub fn runtime(ticks: Option<i64>) -> Option<String> {
    let ticks = ticks.filter(|t| *t > 0)?;
    let total = ticks / 600_000_000;
    let (h, m) = (total / 60, total % 60);
    Some(if h > 0 { f("{h}h {m}m", &[("h", &h), ("m", &m)]) } else { f("{m}m", &[("m", &m)]) })
}

/// "1:02:03" or "2:03".
pub fn clock(ms: i64) -> String {
    let total = (ms / 1000).max(0);
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// "1.4 GB".
pub fn bytes(b: i64) -> String {
    if b < 1024 {
        return format!("{b} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut v = b as f64 / 1024.0;
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    decimal(&format!("{v:.1}\u{a0}{}", units[i]))
}

/// Uses the phone's decimal separator (a comma in Dutch, French and German).
pub fn decimal(s: &str) -> String {
    if crate::i18n::language() == "en" { s.to_string() } else { s.replace('.', ",") }
}

/// Jellyfin's dates ("2024-05-01T20:00:00.0000000Z", sometimes without a zone) as a date-time.
pub fn parse_iso(iso: &str) -> Option<glib::DateTime> {
    let mut s = iso.trim().to_string();
    if s.is_empty() {
        return None;
    }
    let has_zone = s.ends_with('Z') || {
        let tail = &s[s.len().saturating_sub(6)..];
        tail.len() == 6 && (tail.starts_with('+') || tail.starts_with('-')) && tail.as_bytes()[3] == b':'
    };
    if !has_zone {
        s.push('Z');
    }
    // GLib takes at most 6 fractional digits.
    if let Some(dot) = s.find('.') {
        let end = s[dot + 1..].find(|c: char| !c.is_ascii_digit()).map(|e| dot + 1 + e).unwrap_or(s.len());
        if end - dot - 1 > 6 {
            s.replace_range(dot + 7..end, "");
        }
    }
    glib::DateTime::from_iso8601(&s, None).ok()
}

pub fn iso_to_epoch_ms(iso: Option<&str>) -> Option<i64> {
    let d = parse_iso(iso?)?;
    Some(d.to_unix() * 1000 + (d.microsecond() / 1000) as i64)
}

fn local(iso: Option<&str>) -> Option<glib::DateTime> {
    parse_iso(iso?)?.to_local().ok()
}

/// "1 May 2024".
pub fn date(iso: Option<&str>) -> Option<String> {
    local(iso).map(|d| crate::i18n::format_date(&d, "%-d %b %Y"))
}

/// "1 May 2024, 20:00".
pub fn date_time(iso: Option<&str>) -> Option<String> {
    local(iso).map(|d| crate::i18n::format_date(&d, "%-d %b %Y, %H:%M"))
}

/// "20:00".
pub fn time(iso: Option<&str>) -> Option<String> {
    local(iso)?.format("%H:%M").ok().map(|s| s.to_string())
}

/// "S2 E4" for episodes.
pub fn episode_code(item: &Item) -> Option<String> {
    if item.kind() != "Episode" {
        return None;
    }
    match (item.parent_index_number, item.index_number) {
        (Some(s), Some(e)) => Some(format!("S{s} E{e}")),
        (None, Some(e)) => Some(format!("E{e}")),
        _ => None,
    }
}

/// The headline on a card: episodes show their series.
pub fn card_title(item: &Item) -> String {
    if item.kind() == "Episode" { item.series_name.clone().or(item.name.clone()).unwrap_or_default() } else { item.name().to_string() }
}

/// The usual second line under a card.
pub fn subtitle_line(item: &Item) -> Option<String> {
    let s = match item.kind() {
        "Episode" => {
            let mut s = String::new();
            if let Some(p) = item.parent_index_number {
                s.push_str(&format!("S{p}"));
            }
            if let Some(i) = item.index_number {
                s.push_str(&if s.is_empty() { format!("E{i}") } else { format!(":E{i}") });
            }
            if !s.is_empty() && item.name.is_some() {
                s.push_str(" - ");
            }
            s.push_str(item.name());
            s
        }
        "MusicAlbum" => item.album_artist.clone().or(item.artists.first().cloned()).unwrap_or_default(),
        "Audio" => {
            let a = item.artists.join(", ");
            if a.is_empty() { item.album_artist.clone().unwrap_or_default() } else { a }
        }
        "Season" => item.series_name.clone().unwrap_or_default(),
        "Series" => match item.production_year {
            Some(y) if item.status.as_deref() == Some("Continuing") => f("{a0} - Present", &[("a0", &y)]),
            Some(y) => match item.end_date.as_deref().map(|d| d.chars().take(4).collect::<String>()) {
                Some(e) if e != y.to_string() && !e.is_empty() => format!("{y} – {e}"),
                _ => y.to_string(),
            },
            None => String::new(),
        },
        "TvChannel" => item.current_program.as_ref().and_then(|p| p.name.clone()).unwrap_or_default(),
        _ => item.production_year.map(|y| y.to_string()).unwrap_or_default(),
    };
    Some(s).filter(|s| !s.trim().is_empty())
}

/// How far into a partly watched item (0..1).
pub fn resume_progress(item: &Item) -> Option<f64> {
    let pos = item.user_data.as_ref()?.playback_position_ticks;
    let total = item.run_time_ticks?;
    if pos <= 0 || total <= 0 {
        return None;
    }
    Some((pos as f64 / total as f64).clamp(0.0, 1.0))
}

/// "23m left" or "1h 5m left".
pub fn time_left(item: &Item) -> Option<String> {
    let pos = item.user_data.as_ref()?.playback_position_ticks;
    let total = item.run_time_ticks?;
    if pos <= 0 || total <= 0 {
        return None;
    }
    let min = (ticks_to_ms(total - pos) / 60_000).max(1);
    Some(if min >= 60 { f("{h}h {m}m left", &[("h", &(min / 60)), ("m", &(min % 60))]) } else { f("{m}m left", &[("m", &min)]) })
}

/// Width / height of an item's artwork.
pub fn poster_aspect(item: &Item) -> f64 {
    match item.kind() {
        "Episode" | "Video" | "TvChannel" | "Program" | "Recording" | "Photo" | "PhotoAlbum" | "CollectionFolder" | "UserView" => 16.0 / 9.0,
        "MusicAlbum" | "Audio" | "MusicArtist" | "Playlist" | "MusicGenre" | "AudioBook" => 1.0,
        _ => item.primary_image_aspect_ratio.filter(|a| (0.5..=2.0).contains(a)).unwrap_or(2.0 / 3.0),
    }
}

/// Initials for a profile picture placeholder ("Jane Doe" → "JD").
pub fn initials(name: &str) -> String {
    let parts: Vec<&str> = name.split_whitespace().collect();
    let s: String = match parts.len() {
        0 => "?".into(),
        1 => parts[0].chars().take(2).collect(),
        _ => parts.iter().take(2).filter_map(|p| p.chars().next()).collect(),
    };
    s.to_uppercase()
}

/// "Yesterday", "Today", "Tomorrow" or "Fri 27 Nov" for a whole-day air date (stored at UTC midnight).
pub fn air_day(iso: Option<&str>) -> Option<String> {
    let d = parse_iso(iso?)?;
    let today = glib::DateTime::now_local().ok()?;
    let a = glib::DateTime::from_utc(d.year(), d.month(), d.day_of_month(), 0, 0, 0.0).ok()?;
    let b = glib::DateTime::from_utc(today.year(), today.month(), today.day_of_month(), 0, 0, 0.0).ok()?;
    let days = (a.to_unix() - b.to_unix()) / 86_400;
    Some(match days {
        -1 => t("yesterday").into(),
        0 => t("today").into(),
        1 => t("tomorrow").into(),
        _ => crate::i18n::format_date(&a, "%a %-d %b"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_jellyfin_dates() {
        let d = parse_iso("2024-05-01T20:00:00.1234567Z").unwrap();
        assert_eq!(d.year(), 2024);
        assert!(parse_iso("2024-05-01T20:00:00").is_some());
        assert_eq!(clock(3_723_000), "1:02:03");
        assert_eq!(bytes(1536), "1.5\u{a0}KB");
    }
}
