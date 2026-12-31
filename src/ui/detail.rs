// SPDX-License-Identifier: GPL-3.0-only
//! An item's page (ItemDetailScreen.kt, DetailParts.kt, WatchEgg.kt): the artwork header, Play or
//! Resume, watched, favourite, download, trailer and More, the audio/subtitle/version choice, the
//! overview, genres and credits, then what the item holds: a series' seasons and episodes, an
//! album's or playlist's tracks, an artist's albums, a collection's titles or a person's films,
//! with chapters, cast and crew, extras, similar titles, file details and links.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use crate::api::Client;
use crate::api::library::{ItemQuery, strings};
use crate::api::models::{BaseItemPerson, ChapterInfo, Item, MediaSourceInfo, MediaStream, ticks_to_ms};
use crate::data::accounts;
use crate::i18n::{f, p, t};
use crate::rt;
use crate::ui::actions::{self, Action};
use crate::ui::cards::{self, GUTTER};
use crate::ui::fmt;
use crate::ui::images;
use crate::ui::util::humanize;
use crate::ui::widgets;
use crate::ui::window::Window;

/// Everything a detail page shows, loaded together.
#[derive(Clone, Default)]
struct Detail {
    item: Item,
    seasons: Vec<Item>,
    episodes: Vec<Item>,
    next_up: Option<Item>,
    similar: Vec<Item>,
    extras: Vec<Item>,
    children: Vec<Item>,
    filmography: Vec<Item>,
}

async fn load(c: Client, id: String) -> anyhow::Result<Detail> {
    let item = c.item(&id).await?;
    let mut d = Detail { item: item.clone(), ..Default::default() };
    match item.kind() {
        "Series" => {
            let (seasons, next, similar, extras) = futures_util::join!(c.seasons(&id), c.next_up(1, Some(&id)), c.similar(&id, 16), c.special_features(&id));
            d.seasons = seasons?;
            d.next_up = next.ok().and_then(|v| v.into_iter().next());
            d.similar = similar.unwrap_or_default();
            d.extras = extras;
        }
        "Season" => {
            let sid = item.series_id.clone().or(item.parent_id.clone()).unwrap_or(id.clone());
            d.episodes = c.episodes(&sid, Some(&id)).await?;
        }
        "Episode" => {
            if let Some(sid) = &item.series_id {
                d.episodes = c.episodes(sid, item.season_id.as_deref()).await.unwrap_or_default();
            }
        }
        "MusicAlbum" => {
            let q = ItemQuery { parent_id: Some(id.clone()), include_item_types: strings(&["Audio"]), sort_by: strings(&["ParentIndexNumber", "IndexNumber", "SortName"]), ..Default::default() };
            let (tracks, similar) = futures_util::join!(c.items(&q, 0, 500), c.similar(&id, 16));
            d.children = tracks?.items;
            d.similar = similar.unwrap_or_default();
        }
        "MusicArtist" => {
            let own = ItemQuery { album_artist_ids: vec![id.clone()], include_item_types: strings(&["MusicAlbum"]), sort_by: strings(&["ProductionYear", "SortName"]), sort_order: "Descending".into(), ..Default::default() };
            let appears = ItemQuery { artist_ids: vec![id.clone()], include_item_types: strings(&["MusicAlbum"]), sort_by: strings(&["ProductionYear", "SortName"]), sort_order: "Descending".into(), ..Default::default() };
            let (a, b, s) = futures_util::join!(c.items(&own, 0, 200), c.items(&appears, 0, 200), c.similar(&id, 16));
            d.children = a?.items;
            d.filmography = b.map(|r| r.items).unwrap_or_default().into_iter().filter(|x| !d.children.iter().any(|o| o.id == x.id)).collect();
            d.similar = s.unwrap_or_default();
        }
        "Playlist" => d.children = c.playlist_items(&id).await?,
        "BoxSet" => {
            let q = ItemQuery { parent_id: Some(id.clone()), recursive: false, sort_by: strings(&["ProductionYear", "SortName"]), ..Default::default() };
            d.children = c.items(&q, 0, 500).await?.items;
        }
        "Person" => {
            let q = ItemQuery { person_ids: vec![id.clone()], include_item_types: strings(&["Movie", "Series", "MusicVideo"]), sort_by: strings(&["ProductionYear", "SortName"]), sort_order: "Descending".into(), ..Default::default() };
            d.filmography = c.items(&q, 0, 300).await?.items;
        }
        _ => {
            let (similar, extras, trailers) = futures_util::join!(c.similar(&id, 16), c.special_features(&id), c.local_trailers(&id));
            d.similar = similar.unwrap_or_default();
            d.extras = extras.into_iter().chain(trailers).collect();
        }
    }
    Ok(d)
}

const SQUARE_TYPES: [&str; 4] = ["MusicAlbum", "MusicArtist", "Playlist", "Audio"];
const VIDEO_TYPES: [&str; 6] = ["Movie", "Episode", "Video", "MusicVideo", "Recording", "Trailer"];

/// Mono label above a title, e.g. "MOVIE".
fn type_label(kind: &str) -> String {
    match kind {
        "Movie" => t("Movie").into(),
        "Series" => t("Series").into(),
        "BoxSet" => t("Collection").into(),
        "MusicVideo" => t("Music video").into(),
        "Video" => t("Video").into(),
        "TvChannel" => t("Channel").into(),
        "Program" => t("Programme").into(),
        "Recording" => t("Recording").into(),
        _ => kind.to_string(),
    }
}

/// Year, rating, length and score as plain facts.
fn meta_parts(item: &Item, with_end: bool) -> Vec<String> {
    let mut v = vec![];
    if let Some(y) = item.production_year {
        v.push(y.to_string());
    }
    if let Some(r) = &item.official_rating {
        v.push(r.clone());
    }
    match item.kind() {
        "Series" => {
            if let Some(n) = item.child_count {
                v.push(p("{n} season", "{n} seasons", n as i64, &[]));
            }
        }
        "MusicAlbum" | "Playlist" => {
            if let Some(n) = item.child_count {
                v.push(p("{n} track", "{n} tracks", n as i64, &[]));
            }
        }
        _ => {
            if let Some(r) = fmt::runtime(item.run_time_ticks) {
                v.push(r);
            }
        }
    }
    if let Some(r) = item.community_rating {
        v.push(crate::ui::fmt::decimal(&format!("★ {r:.1}")));
    }
    if let Some(rt) = item.run_time_ticks {
        if with_end && item.media_type.as_deref() == Some("Video") && item.kind() != "TvChannel" {
            let remaining = ticks_to_ms(rt - item.position_ticks());
            if let Ok(end) = gtk::glib::DateTime::now_local().and_then(|n| n.add_seconds(remaining as f64 / 1000.0)) {
                if let Ok(s) = end.format("%H:%M") {
                    v.push(f("Ends {a0}", &[("a0", &s)]));
                }
            }
        }
    }
    v
}

fn meta_row(parts: &[String]) -> gtk::Label {
    gtk::Label::builder().label(parts.join("  ·  ")).xalign(0.0).wrap(true).css_classes(["mono", "dim-label", "detail-meta"]).build()
}

/// A stream's name: its display title, or language, codec and flags.
pub fn stream_label(s: &MediaStream) -> String {
    if let Some(d) = &s.display_title {
        return d.clone();
    }
    let mut out = s.language.clone().unwrap_or_else(|| t("Unknown").into());
    if let Some(c) = &s.codec {
        out.push(' ');
        out.push_str(&c.to_uppercase());
    }
    if s.is_forced {
        out.push_str(t(", forced"));
    }
    if s.is_external {
        out.push_str(t(", external file"));
    }
    out
}

fn air_date(item: &Item) -> Option<String> {
    fmt::date(item.premiere_date.as_deref())
}

/// Only http and https links from the server's metadata open (no other apps' links or files).
fn open_web(win: &Window, url: &str) {
    let ok = url::Url::parse(url.trim()).ok().is_some_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()));
    if ok {
        widgets::open_url(win, url.trim());
    }
}

/// Opens the page of item `id`.
pub fn open(win: &Window, id: &str) {
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).transition_type(gtk::StackTransitionType::Crossfade).build();
    stack.add_named(&widgets::loading(), Some("loading"));
    stack.add_named(&sc, Some("content"));
    let tv = adw::ToolbarView::new();
    let header = adw::HeaderBar::builder().show_title(false).css_classes(["detail-header"]).build();
    tv.add_top_bar(&header);
    tv.set_extend_content_to_top_edge(true);
    tv.set_content(Some(&stack));
    let page = adw::NavigationPage::builder().title("JellyCtrl").tag(format!("item-{id}")).child(&tv).build();
    let reload: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let busy = Rc::new(Cell::new(false));
    // Asked for while it was loading: what is on its way may be from before the change, so once more after it.
    let again_after = Rc::new(Cell::new(false));
    let f: Rc<dyn Fn()> = {
        let (win, id, sc, stack, reload, busy, page) = (win.clone(), id.to_string(), sc.clone(), stack.clone(), reload.clone(), busy.clone(), page.downgrade());
        let late = again_after;
        Rc::new(move || {
            if busy.replace(true) {
                late.set(true);
                return;
            }
            let late = late.clone();
            let (win, id, sc, stack, reload, busy, page) = (win.clone(), id.clone(), sc.clone(), stack.clone(), reload.clone(), busy.clone(), page.clone());
            rt::spawn_local(async move {
                let Ok(c) = accounts::require() else {
                    busy.set(false);
                    return;
                };
                let r = rt::run(load(c.clone(), id.clone())).await;
                busy.set(false);
                match r {
                    Ok(d) => {
                        if let Some(p) = page.upgrade() {
                            p.set_title(d.item.name());
                        }
                        // Keep the place on the page when it refreshes after a change.
                        let pos = sc.vadjustment().value();
                        let again = reload.borrow().clone().unwrap_or_else(|| Rc::new(|| {}));
                        let body = build(&win, &c, d, again);
                        sc.set_child(Some(&body));
                        stack.set_visible_child_name("content");
                        if pos > 0.0 {
                            let sc2 = sc.clone();
                            gtk::glib::idle_add_local_once(move || sc2.vadjustment().set_value(pos));
                        }
                    }
                    Err(e) => {
                        if stack.visible_child_name().as_deref() == Some("content") && sc.child().is_some() {
                            win.toast(&humanize(&e));
                            return;
                        }
                        let again = reload.borrow().clone();
                        let v = widgets::error_view(&e, move || {
                            if let Some(a) = &again {
                                a()
                            }
                        });
                        if let Some(old) = stack.child_by_name("error") {
                            stack.remove(&old);
                        }
                        stack.add_named(&v, Some("error"));
                        stack.set_visible_child_name("error");
                    }
                }
                if late.take() {
                    let f = reload.borrow().clone();
                    if let Some(f) = f {
                        f();
                    }
                }
            });
        })
    };
    reload.replace(Some(f.clone()));
    // The reload closure holds itself (through `reload`): let go when the page closes.
    {
        let reload = reload.clone();
        crate::ui::release::on_close(&stack, move || drop(reload.take()));
    }
    f();
    // Watched and favourite changes made here or anywhere else refresh the page.
    {
        let f = f.clone();
        let id = id.to_string();
        crate::ui::events::watch(&stack, move |ch| {
            // (The page of what was deleted closes.)
            if !(ch.gone && Item::same_id(&id, &ch.item_id)) {
                f();
            }
        });
    }
    win.push(&page);
}

fn build(win: &Window, c: &Client, d: Detail, reload: Rc<dyn Fn()>) -> gtk::Widget {
    let cur = d.item.clone();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(40);
    let hero: gtk::Widget = match cur.kind() {
        "Person" => person_header(c, &cur),
        k if SQUARE_TYPES.contains(&k) => square_header(win, c, &cur),
        _ => hero(win, c, &cur),
    };
    body.append(&hero);
    let actions_box = actions_block(win, c, &d, reload.clone());
    actions_box.set_margin_start(GUTTER);
    actions_box.set_margin_end(GUTTER);
    let clamp = adw::Clamp::builder().maximum_size(760).child(&actions_box).build();
    clamp.set_halign(gtk::Align::Fill);
    body.append(&clamp);

    match cur.kind() {
        "Series" => {
            if !d.seasons.is_empty() {
                let start = d.next_up.as_ref().and_then(|n| n.season_id.clone()).filter(|s| d.seasons.iter().any(|x| &x.id == s)).unwrap_or_else(|| d.seasons[0].id.clone());
                let eps = gtk::Box::new(gtk::Orientation::Vertical, 0);
                let show: Rc<dyn Fn(String)> = {
                    let (win, c, eps, series) = (win.clone(), c.clone(), eps.clone(), cur.id.clone());
                    Rc::new(move |season: String| {
                        while let Some(ch) = eps.first_child() {
                            eps.remove(&ch);
                        }
                        let sp = widgets::loading();
                        sp.set_size_request(-1, 160);
                        eps.append(&sp);
                        let (win, c, eps, series) = (win.clone(), c.clone(), eps.clone(), series.clone());
                        rt::spawn_local(async move {
                            let c2 = c.clone();
                            let r = rt::run(async move { c2.episodes(&series, Some(&season)).await }).await;
                            while let Some(ch) = eps.first_child() {
                                eps.remove(&ch);
                            }
                            match r {
                                Ok(list) => {
                                    for ep in &list {
                                        eps.append(&episode_row(&win, &c, ep));
                                    }
                                }
                                Err(e) => eps.append(&widgets::text(&humanize(&e), &["error-text"])),
                            }
                        });
                    })
                };
                let items: Vec<(String, String)> = d.seasons.iter().map(|s| (s.id.clone(), s.name.clone().unwrap_or_else(|| f("Season {a0}", &[("a0", &s.index_number.map(|i| i.to_string()).unwrap_or_default())])))).collect();
                let s2 = show.clone();
                let chips = widgets::chips(items, Some(start.clone()), move |id| s2(id));
                chips.set_margin_top(24);
                body.append(&chips);
                body.append(&eps);
                show(start);
            }
        }
        "Season" => {
            body.append(&cards::section_header(&p("{n} episode", "{n} episodes", d.episodes.len() as i64, &[]), None));
            for ep in &d.episodes {
                body.append(&episode_row(win, c, ep));
            }
        }
        "MusicAlbum" | "Playlist" => {
            let gap = gtk::Box::new(gtk::Orientation::Vertical, 0);
            gap.set_size_request(-1, 16);
            body.append(&gap);
            track_list(win, c, &d, &body, reload.clone());
        }
        "MusicArtist" => {
            if let Some(r) = cards::item_row(win, c, t("Albums"), &d.children, false, None, None, true) {
                body.append(&r);
            }
            if let Some(r) = cards::item_row(win, c, t("Appears on"), &d.filmography, false, None, None, false) {
                body.append(&r);
            }
        }
        "BoxSet" => {
            if let Some(r) = cards::item_row(win, c, t("In this collection"), &d.children, false, None, None, true) {
                body.append(&r);
            }
        }
        "Person" => {
            if let Some(r) = cards::item_row(win, c, t("Known for"), &d.filmography, false, None, None, true) {
                body.append(&r);
            }
        }
        _ => {
            if cur.kind() == "Episode" && d.episodes.len() > 1 {
                let others: Vec<Item> = d.episodes.iter().filter(|e| e.id != cur.id).cloned().collect();
                let title = cur.season_name.clone().unwrap_or_else(|| t("More from this season").into());
                let more: Option<Rc<dyn Fn()>> = cur.season_id.clone().map(|sid| {
                    let w = win.clone();
                    Rc::new(move || open(&w, &sid)) as Rc<dyn Fn()>
                });
                if let Some(r) = cards::item_row(win, c, &title, &others, true, more, None, true) {
                    body.append(&r);
                }
            }
            if let Some(r) = chapters_row(win, c, &cur.id, &cur.chapters) {
                body.append(&r);
            }
        }
    }
    if cur.kind() != "Person" {
        if let Some(r) = people_row(win, c, t("Cast and crew"), &cur.people) {
            body.append(&r);
        }
    }
    if let Some(r) = cards::item_row(win, c, t("Extras"), &d.extras, true, None, None, false) {
        body.append(&r);
    }
    if let Some(r) = cards::item_row(win, c, t("More like this"), &d.similar, false, None, None, true) {
        body.append(&r);
    }
    if let Some(src) = cur.media_sources.first() {
        if cur.media_type.as_deref() == Some("Video") {
            body.append(&media_info(src));
        }
    }
    let links: Vec<(String, String)> = {
        let mut seen = std::collections::HashSet::new();
        cur.external_urls.iter().filter_map(|l| l.url.clone().map(|u| (l.name.clone().unwrap_or_else(|| t("Link").into()), u))).filter(|(_, u)| seen.insert(u.clone())).collect()
    };
    if !links.is_empty() {
        body.append(&cards::section_header(t("Links"), None));
        let strip = gtk::Box::builder().spacing(8).margin_start(GUTTER).margin_end(GUTTER).build();
        for (name, url) in links {
            let b = gtk::Button::builder().label(&name).css_classes(["lib-chip"]).build();
            let w = win.clone();
            b.connect_clicked(move |_| open_web(&w, &url));
            strip.append(&b);
        }
        body.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&strip).build());
    }
    body.upcast()
}

// ---------------------------------------------------------------- headers

fn hero(win: &Window, c: &Client, item: &Item) -> gtk::Widget {
    let image = if item.kind() == "Episode" { c.landscape_image(item, 1280) } else { c.backdrop_image(item, 1280) }.or_else(|| c.primary_image(item, 900));
    let o = images::art(image.as_deref(), -1, 460, None, "detail-hero");
    o.set_hexpand(true);
    let shade = gtk::Box::builder().css_classes(["detail-shade"]).can_target(false).build();
    o.add_overlay(&shade);
    let info = gtk::Box::new(gtk::Orientation::Vertical, 8);
    info.set_valign(gtk::Align::End);
    info.set_margin_start(GUTTER);
    info.set_margin_end(GUTTER);
    info.set_margin_bottom(12);
    if matches!(item.kind(), "Episode" | "Season") {
        let l = widgets::label(item.series_name.as_deref().unwrap_or(""));
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.set_lines(3);
        l.add_css_class("accent-text");
        let b = gtk::Button::builder().child(&l).css_classes(["flat", "section-button"]).halign(gtk::Align::Start).build();
        if let Some(sid) = item.series_id.clone() {
            let w = win.clone();
            b.connect_clicked(move |_| open(&w, &sid));
        }
        info.append(&b);
    } else if let Some(k) = &item.kind {
        let l = widgets::label(&type_label(k));
        l.add_css_class("accent-text");
        info.append(&l);
    }
    let logo = if item.kind() == "Episode" { None } else { c.logo_image(item, 800) };
    match logo {
        Some(u) => info.append(&images::logo(&u, item.name(), 250, 88, 3)),
        None => info.append(&gtk::Label::builder().label(item.name()).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["title-1"]).build()),
    }
    let mut parts = vec![];
    if item.kind() == "Episode" {
        let e: Vec<String> = [item.parent_index_number.map(|n| f("Season {a0}", &[("a0", &n)])), item.index_number.map(|n| f("Episode {a0}", &[("a0", &n)]))].into_iter().flatten().collect();
        if !e.is_empty() {
            parts.push(e.join(", "));
        }
    }
    parts.extend(meta_parts(item, true));
    info.append(&meta_row(&parts));
    o.add_overlay(&info);
    o.upcast()
}

fn square_header(win: &Window, c: &Client, item: &Item) -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
    col.set_margin_top(56);
    col.set_margin_start(GUTTER);
    col.set_margin_end(GUTTER);
    col.set_margin_bottom(8);
    let art = images::art(c.primary_image(item, 700).as_deref(), 240, 240, Some(item.name()), "detail-square");
    art.set_halign(gtk::Align::Center);
    col.append(&art);
    col.append(&gtk::Label::builder().label(item.name()).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).justify(gtk::Justification::Center).css_classes(["title-2"]).margin_top(8).build());
    if item.kind() == "MusicAlbum" {
        let artist = item.album_artists.first().cloned();
        let name = artist.as_ref().and_then(|a| a.name.clone()).or(item.album_artist.clone()).unwrap_or_default();
        let l = widgets::label(&name);
        l.set_justify(gtk::Justification::Center);
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.set_lines(3);
        l.add_css_class("accent-text");
        let b = gtk::Button::builder().child(&l).css_classes(["flat", "section-button"]).halign(gtk::Align::Center).build();
        if let Some(id) = artist.and_then(|a| a.id) {
            let w = win.clone();
            b.connect_clicked(move |_| open(&w, &id));
        }
        col.append(&b);
    }
    let m = meta_row(&meta_parts(item, false));
    m.set_justify(gtk::Justification::Center);
    m.set_xalign(0.5);
    col.append(&m);
    col.upcast()
}

fn person_header(c: &Client, item: &Item) -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_margin_top(56);
    col.set_margin_start(GUTTER);
    col.set_margin_end(GUTTER);
    let art = images::art(c.primary_image(item, 400).as_deref(), 168, 168, Some(item.name()), "detail-square");
    art.set_halign(gtk::Align::Center);
    col.append(&art);
    col.append(&gtk::Label::builder().label(item.name()).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).justify(gtk::Justification::Center).css_classes(["title-2"]).margin_top(16).build());
    if let Some(d) = air_date(item) {
        col.append(&gtk::Label::builder().label(f("Born {a0}", &[("a0", &d)])).css_classes(["dim-label"]).build());
    }
    col.upcast()
}

// ---------------------------------------------------------------- actions

/// A round button with a label under it (RoundAction).
fn round_action(icon: &str, label: &str, active: bool, on: impl Fn(&gtk::Button) + 'static) -> (gtk::Box, gtk::Button, gtk::Label) {
    // (The label beside the button when the text is so large that the names don't fit beside each other.)
    let large = widgets::large_text();
    let col = if large { gtk::Box::new(gtk::Orientation::Horizontal, 12) } else { gtk::Box::new(gtk::Orientation::Vertical, 6) };
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(label).css_classes(["round-action"]).halign(gtk::Align::Center).build();
    if active {
        b.add_css_class("active");
    }
    b.connect_clicked(on);
    let l = gtk::Label::builder().label(label).css_classes(["caption", "dim-label"]).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).justify(if large { gtk::Justification::Left } else { gtk::Justification::Center }).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(if large { 22 } else { 10 }).build();
    col.append(&b);
    col.append(&l);
    col.set_hexpand(true);
    (col, b, l)
}

#[derive(Clone, Default)]
struct Picks {
    source: Option<MediaSourceInfo>,
    audio: Option<MediaStream>,
    sub: Option<MediaStream>,
}

fn streams_of(item: &Item, src: Option<&MediaSourceInfo>) -> (Vec<MediaStream>, Vec<MediaStream>) {
    let streams = item.media_sources.iter().find(|s| src.is_some_and(|x| x.id == s.id)).or(src).map(|s| s.media_streams.clone()).unwrap_or_else(|| item.media_streams.clone());
    (streams.iter().filter(|s| s.is("Audio")).cloned().collect(), streams.iter().filter(|s| s.is("Subtitle")).cloned().collect())
}

fn picks_for(item: &Item, src: Option<MediaSourceInfo>) -> Picks {
    let (a, s) = streams_of(item, src.as_ref());
    let audio = a.iter().find(|x| Some(x.index) == src.as_ref().and_then(|s| s.default_audio_stream_index)).or(a.first()).cloned();
    let sub = s.iter().find(|x| Some(x.index) == src.as_ref().and_then(|s| s.default_subtitle_stream_index)).cloned();
    Picks { source: src, audio, sub }
}

fn actions_block(win: &Window, c: &Client, d: &Detail, reload: Rc<dyn Fn()>) -> gtk::Box {
    let item = d.item.clone();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 18);
    col.set_margin_top(4);
    let picks = Rc::new(RefCell::new(picks_for(&item, item.media_sources.first().cloned())));
    let resume_ms = ticks_to_ms(item.position_ticks());
    let is_video = item.media_type.as_deref() == Some("Video") || VIDEO_TYPES.contains(&item.kind());
    let is_audio_set = matches!(item.kind(), "MusicAlbum" | "Playlist") && d.children.first().is_some_and(|c| c.media_type.as_deref() == Some("Audio"));
    let can_search_subs = is_video && !matches!(item.kind(), "TvChannel" | "Program" | "Recording") && item.location_type.as_deref() != Some("Virtual") && !item.media_sources.is_empty();

    let play_video: Rc<dyn Fn(bool)> = {
        let (win, picks, id) = (win.clone(), picks.clone(), item.id.clone());
        Rc::new(move |from_start: bool| {
            let p = picks.borrow().clone();
            crate::player::play_queue(&win, vec![id.clone()], 0, if from_start { Some(0) } else { None }, p.source.and_then(|s| s.id), p.audio.map(|a| a.index), Some(p.sub.map(|s| s.index).unwrap_or(-1)));
        })
    };

    if item.kind() != "Person" {
        let label = match (&d.next_up, item.kind()) {
            (Some(n), "Series") => match (n.parent_index_number, n.index_number) {
                (Some(s), Some(e)) => f("Play S{a0} E{a1}", &[("a0", &s), ("a1", &e)]),
                _ => t("Play").into(),
            },
            _ if resume_ms > 0 && is_video => f("Resume from {a0}", &[("a0", &fmt::clock(resume_ms))]),
            _ => t("Play").into(),
        };
        let pv = play_video.clone();
        let (w, it, next, children) = (win.clone(), item.clone(), d.next_up.clone(), d.children.clone());
        let play = widgets::cta(&label, Some("media-playback-start-symbolic"), move |_| {
            if is_video {
                pv(false)
            } else if it.kind() == "Series" && next.is_some() {
                crate::ui::nav::play(&w, next.as_ref().unwrap(), false)
            } else if is_audio_set {
                crate::music::play_items(&w, children.clone(), 0, false)
            } else {
                crate::ui::nav::play(&w, &it, false)
            }
        });
        let pc = gtk::Box::new(gtk::Orientation::Vertical, 8);
        pc.append(&play);
        if let Some(pr) = fmt::resume_progress(&item) {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let bar = widgets::progress(pr, "accent");
            bar.set_hexpand(true);
            row.append(&bar);
            row.append(&gtk::Label::builder().label(fmt::time_left(&item).unwrap_or_default()).css_classes(["mono", "dim-label"]).build());
            pc.append(&row);
        }
        col.append(&pc);
    }

    // Watched, favourite, download, trailer, more. (Not all as wide as the longest name: at large text
    // "Herunterladen" made the page wider than the screen.)
    let row = gtk::Box::builder().orientation(if widgets::large_text() { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }).spacing(4).build();
    if item.kind() != "Person" {
        let played = Rc::new(Cell::new(item.played()));
        let (w, it, pl) = (win.clone(), item.clone(), played.clone());
        let (b, btn, lab) = round_action("object-select-symbolic", if item.played() { t("Watched") } else { t("Mark watched") }, item.played(), |_| {});
        btn.connect_clicked(move |btn| {
            let target = !pl.get();
            pl.set(target);
            set_round(btn, &lab, target, if target { t("Watched") } else { t("Mark watched") });
            // Easter egg: a film marked watched for the 10th time (from the play count already here).
            if target && it.kind() == "Movie" && it.user_data.as_ref().map(|u| u.play_count).unwrap_or(0) + 1 == 10 {
                crate::ui::egg::fire(t("Watched for the 10th time! 🍿"));
            }
            let (btn, lab, pl) = (btn.clone(), lab.clone(), pl.clone());
            actions::set_played(&w, &it.id, target, move || {
                pl.set(!target);
                set_round(&btn, &lab, !target, if !target { t("Watched") } else { t("Mark watched") });
            });
        });
        row.append(&b);
    }
    {
        let fav = Rc::new(Cell::new(item.favorite()));
        let (w, id, fv) = (win.clone(), item.id.clone(), fav.clone());
        let (b, btn, lab) = round_action(if item.favorite() { "emblem-favorite-symbolic" } else { "heart-outline-symbolic" }, t("Favourite"), item.favorite(), |_| {});
        btn.connect_clicked(move |btn| {
            let target = !fv.get();
            fv.set(target);
            btn.set_icon_name(if target { "emblem-favorite-symbolic" } else { "heart-outline-symbolic" });
            set_round(btn, &lab, target, t("Favourite"));
            let (btn2, lab2, fv2) = (btn.clone(), lab.clone(), fv.clone());
            actions::set_favorite(&w, &id, target, move || {
                fv2.set(!target);
                btn2.set_icon_name(if !target { "emblem-favorite-symbolic" } else { "heart-outline-symbolic" });
                set_round(&btn2, &lab2, !target, t("Favourite"));
            });
        });
        row.append(&b);
    }
    if (is_video && item.can_download) || matches!(item.kind(), "Season" | "Series" | "MusicAlbum") {
        let dl = crate::ui::downloads::download_button(win, &item);
        dl.set_hexpand(true);
        dl.set_halign(if widgets::large_text() { gtk::Align::Start } else { gtk::Align::Center });
        row.append(&dl);
    }
    if let Some(url) = item.remote_trailers.first().and_then(|t| t.url.clone()) {
        let w = win.clone();
        let (b, _, _) = round_action("video-x-generic-symbolic", t("Trailer"), false, move |_| open_web(&w, &url));
        row.append(&b);
    }
    {
        let (w, d2, pv, rl) = (win.clone(), d.clone(), play_video.clone(), reload.clone());
        let picks2 = picks.clone();
        let (b, _, _) = round_action("view-more-horizontal-symbolic", t("More"), false, move |_| {
            more_sheet(&w, &d2, resume_ms, is_video, pv.clone(), if can_search_subs { Some(search_subs_fn(&w, &d2.item, picks2.clone(), rl.clone())) } else { None }, rl.clone())
        });
        row.append(&b);
    }
    col.append(&row);

    // Audio, subtitles and version.
    let (audio_streams, sub_streams) = streams_of(&item, picks.borrow().source.as_ref());
    if is_video && picks.borrow().source.is_some() && (audio_streams.len() > 1 || !sub_streams.is_empty() || item.media_sources.len() > 1 || can_search_subs) {
        let b = gtk::Button::builder().css_classes(["tracks-row"]).build();
        let r = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        r.append(&gtk::Image::builder().icon_name("media-view-subtitles-symbolic").css_classes(["dim-label"]).build());
        let texts = gtk::Box::new(gtk::Orientation::Vertical, 2);
        texts.set_hexpand(true);
        let a_l = gtk::Label::builder().xalign(0.0).wrap(widgets::large_text()).wrap_mode(gtk::pango::WrapMode::WordChar).lines(if widgets::large_text() { 3 } else { 1 }).ellipsize(gtk::pango::EllipsizeMode::End).build();
        let s_l = gtk::Label::builder().xalign(0.0).wrap(widgets::large_text()).wrap_mode(gtk::pango::WrapMode::WordChar).lines(if widgets::large_text() { 3 } else { 1 }).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["caption", "dim-label"]).build();
        texts.append(&a_l);
        texts.append(&s_l);
        r.append(&texts);
        r.append(&gtk::Image::from_icon_name("go-next-symbolic"));
        b.set_child(Some(&r));
        let refresh: Rc<dyn Fn()> = {
            let (picks, a_l, s_l) = (picks.clone(), a_l.clone(), s_l.clone());
            Rc::new(move || {
                let p = picks.borrow();
                a_l.set_label(&p.audio.as_ref().map(stream_label).unwrap_or_else(|| t("Default audio").into()));
                s_l.set_label(&p.sub.as_ref().map(|s| f("Subtitles: {a0}", &[("a0", &stream_label(s))])).unwrap_or_else(|| t("Subtitles off").into()));
            })
        };
        refresh();
        let (w, it, picks2, rl) = (win.clone(), item.clone(), picks.clone(), reload.clone());
        b.connect_clicked(move |_| {
            let search = if can_search_subs { Some(search_subs_fn(&w, &it, picks2.clone(), rl.clone())) } else { None };
            tracks_sheet(&w, &it, picks2.clone(), refresh.clone(), search);
        });
        col.append(&b);
    }

    if let Some(tl) = item.taglines.first() {
        col.append(&gtk::Label::builder().label(tl).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["heading"]).build());
    }
    if let Some(o) = item.overview.as_deref().filter(|o| !o.trim().is_empty()) {
        col.append(&expandable(&strip_html(o)));
    }
    if !item.genres.is_empty() {
        let fb = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).column_spacing(8).row_spacing(8).max_children_per_line(20).build();
        for g in &item.genres {
            let b = gtk::Button::builder().label(g).css_classes(["lib-chip"]).build();
            let (w, g) = (win.clone(), g.clone());
            b.connect_clicked(move |_| crate::ui::library::open_list(&w, crate::ui::library::ListSpec::new(&g, "genre", Some(&g))));
            fb.append(&b);
        }
        col.append(&fb);
    }
    let names = |kind: &str| item.people.iter().filter(|p| p.kind.as_deref() == Some(kind)).filter_map(|p| p.name.clone()).collect::<Vec<_>>();
    let mut credits = vec![];
    let directors = names("Director");
    if !directors.is_empty() {
        credits.push(f("Directed by {a0}", &[("a0", &directors.join(", "))]));
    }
    let writers = names("Writer");
    if !writers.is_empty() {
        credits.push(f("Written by {a0}", &[("a0", &writers.join(", "))]));
    }
    let studios: Vec<String> = item.studios.iter().filter_map(|s| s.name.clone()).collect();
    if !studios.is_empty() {
        credits.push(f("From {a0}", &[("a0", &studios.join(", "))]));
    }
    if item.kind() == "Episode" {
        if let Some(a) = air_date(&item) {
            credits.push(f("Aired {a0}", &[("a0", &a)]));
        }
    }
    if !credits.is_empty() {
        let cc = gtk::Box::new(gtk::Orientation::Vertical, 4);
        for c in credits {
            cc.append(&widgets::text(&c, &["caption", "dim-label"]));
        }
        col.append(&cc);
    }
    let _ = c;
    col
}

fn set_round(b: &gtk::Button, l: &gtk::Label, active: bool, label: &str) {
    if active {
        b.add_css_class("active")
    } else {
        b.remove_css_class("active")
    }
    l.set_label(label);
    b.set_tooltip_text(Some(label));
}

fn strip_html(s: &str) -> String {
    let s = s.replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n");
    let mut out = String::new();
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Text cut at four lines; tap to read all of it.
fn expandable(text: &str) -> gtk::Widget {
    let l = gtk::Label::builder().label(text).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["overview"]).build();
    let click = gtk::GestureClick::new();
    let l2 = l.clone();
    click.connect_released(move |_, _, _, _| {
        if l2.ellipsize() == gtk::pango::EllipsizeMode::None {
            l2.set_ellipsize(gtk::pango::EllipsizeMode::End);
            l2.set_lines(4);
        } else {
            l2.set_ellipsize(gtk::pango::EllipsizeMode::None);
            l2.set_lines(-1);
        }
    });
    l.add_controller(click);
    l.upcast()
}

fn search_subs_fn(win: &Window, item: &Item, picks: Rc<RefCell<Picks>>, reload: Rc<dyn Fn()>) -> Rc<dyn Fn()> {
    let (w, id) = (win.clone(), item.id.clone());
    let _ = picks;
    Rc::new(move || {
        let r = reload.clone();
        crate::player::search_subtitles(&w, &id, Box::new(move || r()));
    })
}

/// Version, audio and subtitles for the next play (TracksSheet).
fn tracks_sheet(win: &Window, item: &Item, picks: Rc<RefCell<Picks>>, refresh: Rc<dyn Fn()>, search: Option<Rc<dyn Fn()>>) {
    let d = adw::Dialog::builder().content_width(420).build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_bottom(18);
    let section = |title: &str| gtk::Label::builder().label(title).xalign(0.0).css_classes(["heading"]).margin_top(12).margin_start(12).build();
    let line = |title: &str, sub: Option<&str>, selected: bool, on: Rc<dyn Fn()>, d: &adw::Dialog| {
        let r = adw::ActionRow::builder().title(gtk::glib::markup_escape_text(title)).activatable(true).build();
        if let Some(s) = sub {
            r.set_subtitle(&gtk::glib::markup_escape_text(s));
        }
        if selected {
            let i = gtk::Image::from_icon_name("object-select-symbolic");
            i.add_css_class("accent-text");
            i.set_tooltip_text(Some(t("Selected")));
            r.add_suffix(&i);
            r.add_css_class("accent-text");
        }
        let d = d.clone();
        r.connect_activated(move |_| {
            d.close();
            on();
        });
        r
    };
    let list = |rows: Vec<adw::ActionRow>| {
        let l = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        for r in rows {
            l.append(&r);
        }
        l
    };
    let p = picks.borrow().clone();
    if item.media_sources.len() > 1 {
        body.append(&section(t("Version")));
        let rows = item
            .media_sources
            .iter()
            .map(|s| {
                let (picks, refresh, it, s2) = (picks.clone(), refresh.clone(), item.clone(), s.clone());
                line(s.name.as_deref().unwrap_or(t("Default")), None, s.id == p.source.as_ref().and_then(|x| x.id.clone()), Rc::new(move || {
                    picks.replace(picks_for(&it, Some(s2.clone())));
                    refresh();
                }), &d)
            })
            .collect();
        body.append(&list(rows));
    }
    let (audio, subs) = streams_of(item, p.source.as_ref());
    if !audio.is_empty() {
        body.append(&section(t("Audio")));
        let rows = audio
            .iter()
            .map(|a| {
                let (picks, refresh, a2) = (picks.clone(), refresh.clone(), a.clone());
                line(&stream_label(a), a.channel_layout.as_deref(), Some(a.index) == p.audio.as_ref().map(|x| x.index), Rc::new(move || {
                    picks.borrow_mut().audio = Some(a2.clone());
                    refresh();
                }), &d)
            })
            .collect();
        body.append(&list(rows));
    }
    if !subs.is_empty() || search.is_some() {
        body.append(&section(t("Subtitles")));
        let mut rows = vec![];
        if !subs.is_empty() {
            let (picks2, refresh2) = (picks.clone(), refresh.clone());
            rows.push(line(t("Off"), None, p.sub.is_none(), Rc::new(move || {
                picks2.borrow_mut().sub = None;
                refresh2();
            }), &d));
            for s in &subs {
                let (picks, refresh, s2) = (picks.clone(), refresh.clone(), s.clone());
                rows.push(line(&stream_label(s), None, Some(s.index) == p.sub.as_ref().map(|x| x.index), Rc::new(move || {
                    picks.borrow_mut().sub = Some(s2.clone());
                    refresh();
                }), &d));
            }
        }
        if let Some(sr) = search {
            let r = line(t("Search for subtitles"), None, false, sr, &d);
            r.add_prefix(&gtk::Image::from_icon_name("system-search-symbolic"));
            rows.push(r);
        }
        body.append(&list(rows));
    }
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(620).child(&body).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::builder().show_title(false).build());
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

/// Everything that isn't the main action: play from the start, shuffle, playlists, admin tools.
fn more_sheet(win: &Window, d: &Detail, resume_ms: i64, is_video: bool, play_video: Rc<dyn Fn(bool)>, search_subs: Option<Rc<dyn Fn()>>, reload: Rc<dyn Fn()>) {
    let item = d.item.clone();
    let is_admin = accounts::active().is_some_and(|s| s.account.is_admin);
    let mut a: Vec<Action> = vec![];
    if resume_ms > 0 && is_video {
        a.push(Action::new("view-refresh-symbolic", t("Play from the beginning"), move || play_video(true)));
    }
    if item.is_folder && item.kind() != "Person" {
        let (w, i) = (win.clone(), item.clone());
        a.push(Action::new("media-playlist-shuffle-symbolic", t("Shuffle"), move || crate::ui::nav::shuffle(&w, &i)));
    }
    if matches!(item.kind(), "MusicArtist" | "MusicAlbum" | "Audio") {
        let (w, i) = (win.clone(), item.clone());
        a.push(Action::new("starred-symbolic", t("Instant mix"), move || crate::music::instant_mix(&w, &i)));
    }
    if !matches!(item.kind(), "Playlist" | "Person") {
        let (w, i) = (win.clone(), item.clone());
        a.push(Action::new("list-add-symbolic", t("Add to playlist"), move || actions::add_to_playlist(&w, &i)));
    }
    if item.kind() == "Episode" {
        if let Some(sid) = item.series_id.clone() {
            let w = win.clone();
            a.push(Action::new("video-display-symbolic", t("Go to show"), move || open(&w, &sid)));
        }
    }
    if let Some(s) = search_subs {
        a.push(Action::new("system-search-symbolic", t("Search for subtitles"), move || s()));
    }
    if let Some(link) = crate::ui::links::arr_link(&item).filter(|_| crate::ui::links::app_installed(crate::ui::links::ARRCTRL_DESKTOP)) {
        let w = win.clone();
        a.push(Action::new("send-to-symbolic", t("Open in ArrCtrl"), move || crate::ui::links::open_in_app(&w, crate::ui::links::ARRCTRL_DESKTOP, &link, t("Couldn't open ArrCtrl"))));
    }
    if let Some(link) = crate::ui::links::seerr_link(&item).filter(|_| crate::ui::links::app_installed(crate::ui::links::SEERRCTRL_DESKTOP)) {
        let w = win.clone();
        a.push(Action::new("send-to-symbolic", t("Request in SeerrCtrl"), move || crate::ui::links::open_in_app(&w, crate::ui::links::SEERRCTRL_DESKTOP, &link, t("Couldn't open SeerrCtrl"))));
    }
    if is_admin {
        let (w, id) = (win.clone(), item.id.clone());
        a.push(Action::new("document-edit-symbolic", t("Edit details"), move || crate::ui::admin::edit_metadata(&w, &id)));
        let (w, id, rl) = (win.clone(), item.id.clone(), reload.clone());
        a.push(Action::new("view-refresh-symbolic", t("Refresh metadata"), move || {
            let (id, rl) = (id.clone(), rl.clone());
            widgets::act(&w, async move { accounts::require()?.refresh_item(&id, false).await }, t("Refreshing metadata"), move || rl());
        }));
    }
    if item.can_delete {
        let (w, i) = (win.clone(), item.clone());
        a.push(
            Action::new("user-trash-symbolic", t("Delete from server"), move || {
                let (w2, id) = (w.clone(), i.id.clone());
                widgets::confirm(&w, &f("Delete {a0}?", &[("a0", &i.name())]), Some(t("This removes the files from the server's disk for everyone. It can't be undone.")), t("Delete"), true, move || {
                    let (w3, id, id2) = (w2.clone(), id.clone(), id.clone());
                    widgets::act(&w2, async move { accounts::require()?.delete_item(&id).await }, t("Deleted"), move || {
                        // Leave the page of what was deleted (if it's still the one on top).
                        if w3.nav().visible_page().and_then(|p| p.tag()).is_some_and(|t| t == format!("item-{id2}")) {
                            w3.pop();
                        }
                        crate::ui::events::deleted(&id2);
                    });
                });
            })
            .destructive(),
        );
    }
    actions::action_sheet(win, item.name(), a);
}

// ---------------------------------------------------------------- rows

/// An episode: thumbnail with a play button and progress, number, title, watched dot, length or
/// time left, air date and the start of its overview (EpisodeRow).
pub fn episode_row(win: &Window, c: &Client, ep: &Item) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    row.add_css_class("episode-row");
    let art = images::art(c.landscape_image(ep, 400).as_deref(), 148, 83, Some(ep.name()), "poster");
    art.set_valign(gtk::Align::Start);
    let play = gtk::Button::builder().icon_name("media-playback-start-symbolic").tooltip_text(t("Play")).css_classes(["episode-play"]).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
    let (w, e) = (win.clone(), ep.clone());
    play.connect_clicked(move |_| crate::ui::nav::play(&w, &e, false));
    art.add_overlay(&play);
    if let Some(p) = fmt::resume_progress(ep) {
        art.add_overlay(&gtk::ProgressBar::builder().fraction(p).css_classes(["art-progress"]).valign(gtk::Align::End).build());
    }
    row.append(&art);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.set_hexpand(true);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    if let Some(n) = ep.index_number {
        top.append(&gtk::Label::builder().label(format!("{n:02}")).css_classes(["mono", "dim-label"]).valign(gtk::Align::Start).build());
    }
    top.append(&gtk::Label::builder().label(ep.name()).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(if widgets::large_text() { 4 } else { 2 }).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["episode-title"]).build());
    if ep.played() {
        let dot = widgets::dot("on");
        dot.set_tooltip_text(Some(t("Watched")));
        top.append(&dot);
    }
    col.append(&top);
    let meta: Vec<String> = [fmt::time_left(ep).or_else(|| fmt::runtime(ep.run_time_ticks)), air_date(ep)].into_iter().flatten().collect();
    if !meta.is_empty() {
        col.append(&gtk::Label::builder().label(meta.join(" · ").to_uppercase()).xalign(0.0).wrap(true).css_classes(["card-subtitle"]).build());
    }
    if let Some(o) = &ep.overview {
        col.append(&gtk::Label::builder().label(strip_html(o)).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(if widgets::large_text() { 4 } else { 2 }).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["caption", "dim-label"]).build());
    }
    row.append(&col);
    let b = gtk::Button::builder().child(&row).css_classes(["flat", "list-button"]).build();
    // A button takes the tap on its way in, so before the button inside it: its turn comes after.
    for c in b.observe_controllers().iter::<gtk::glib::Object>().flatten() {
        if let Ok(g) = c.downcast::<gtk::GestureClick>() {
            g.set_propagation_phase(gtk::PropagationPhase::Bubble);
        }
    }
    let (w, e) = (win.clone(), ep.clone());
    cards::on_tap(&b, move || open(&w, &e.id));
    let (w, e) = (win.clone(), ep.clone());
    cards::on_long_press(&b, Rc::new(move || actions::sheet(&w, &e)));
    b.set_margin_start(GUTTER - 6);
    b.set_margin_end(GUTTER - 6);
    b.upcast()
}

fn track_list(win: &Window, c: &Client, d: &Detail, body: &gtk::Box, reload: Rc<dyn Fn()>) {
    let is_playlist = d.item.kind() == "Playlist";
    // (A playlist's rows have pictures: only those near what shows are loaded.)
    let list = gtk::Box::new(gtk::Orientation::Vertical, body.spacing());
    body.append(&list);
    let body = &list;
    if is_playlist {
        images::load_near(body);
    }
    let audio: Vec<Item> = d.children.iter().filter(|t| t.media_type.as_deref() == Some("Audio")).cloned().collect();
    let discs: std::collections::HashSet<i32> = d.children.iter().filter_map(|t| t.parent_index_number).collect();
    let multi_disc = discs.len() > 1;
    let playing = crate::music::current_item_id();
    for (i, track) in d.children.iter().enumerate() {
        if multi_disc && !is_playlist && (i == 0 || d.children[i - 1].parent_index_number != track.parent_index_number) {
            let l = widgets::label(&f("Disc {a0}", &[("a0", &track.parent_index_number.unwrap_or(1))]));
            l.set_margin_start(GUTTER);
            l.set_margin_top(16);
            l.set_margin_bottom(8);
            body.append(&l);
        }
        let is_playing = playing.as_deref().is_some_and(|p| Item::same_id(p, &track.id));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.add_css_class("track-row");
        if is_playlist {
            let thumb = images::deferring(|| images::art(c.primary_image(track, 120).as_deref(), 44, 44, None, "track-thumb"));
            thumb.set_valign(gtk::Align::Center);
            row.append(&thumb);
        } else {
            let n = gtk::Label::builder().label(format!("{:02}", track.index_number.unwrap_or(i as i32 + 1))).css_classes(["mono", "dim-label"]).width_chars(3).xalign(0.0).build();
            if is_playing {
                n.add_css_class("accent-text");
            }
            row.append(&n);
        }
        let texts = gtk::Box::new(gtk::Orientation::Vertical, 2);
        texts.set_hexpand(true);
        texts.set_valign(gtk::Align::Center);
        let name = gtk::Label::builder().label(track.name()).xalign(0.0).wrap(widgets::large_text()).wrap_mode(gtk::pango::WrapMode::WordChar).lines(if widgets::large_text() { 3 } else { 1 }).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["episode-title"]).build();
        if is_playing {
            name.add_css_class("accent-text");
        }
        texts.append(&name);
        let artists = track.artists.join(", ");
        let sub = if is_playlist {
            if artists.is_empty() { track.series_name.clone().or(track.production_year.map(|y| y.to_string())).unwrap_or_default() } else { artists }
        } else if Some(&artists) != d.item.album_artist.as_ref() {
            artists
        } else {
            String::new()
        };
        if !sub.is_empty() {
            texts.append(&gtk::Label::builder().label(&sub).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["caption", "dim-label"]).build());
        }
        row.append(&texts);
        if is_playing {
            row.append(&widgets::dot("on"));
        }
        let dur = gtk::Label::builder().label(fmt::clock(ticks_to_ms(track.run_time_ticks.unwrap_or(0)))).css_classes(["mono", "dim-label"]).build();
        if is_playing {
            dur.add_css_class("accent-text");
        }
        row.append(&dur);
        let b = gtk::Button::builder().child(&row).css_classes(["flat", "list-button"]).hexpand(true).build();
        let (w, tr, audio2) = (win.clone(), track.clone(), audio.clone());
        cards::on_tap(&b, move || {
            if tr.media_type.as_deref() == Some("Audio") {
                let idx = audio2.iter().position(|a| a.id == tr.id).unwrap_or(0);
                crate::music::play_items(&w, audio2.clone(), idx, false);
            } else {
                crate::ui::nav::play(&w, &tr, false);
            }
        });
        let (w, tr) = (win.clone(), track.clone());
        cards::on_long_press(&b, Rc::new(move || actions::sheet(&w, &tr)));
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        line.set_margin_start(GUTTER - 6);
        line.set_margin_end(GUTTER - 6);
        line.append(&b);
        if is_playlist {
            if let Some(entry) = track.playlist_item_id.clone() {
                let (w, pid, rl) = (win.clone(), d.item.id.clone(), reload.clone());
                let rm = widgets::icon_button("user-trash-symbolic", t("Remove from playlist"), move |_| {
                    let (pid, entry, rl) = (pid.clone(), entry.clone(), rl.clone());
                    widgets::act(&w, async move { accounts::require()?.remove_from_playlist(&pid, &[entry]).await }, "", move || rl());
                });
                rm.set_valign(gtk::Align::Center);
                line.append(&rm);
            }
        }
        body.append(&line);
    }
}

fn chapters_row(win: &Window, c: &Client, item_id: &str, chapters: &[ChapterInfo]) -> Option<gtk::Widget> {
    if chapters.len() < 2 {
        return None;
    }
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&cards::section_header(t("Chapters"), None));
    let strip = gtk::Box::builder().spacing(14).margin_start(GUTTER).margin_end(GUTTER).build();
    for (i, ch) in chapters.iter().enumerate() {
        let b = gtk::Button::builder().css_classes(["card-button", "flat"]).build();
        let v = gtk::Box::new(gtk::Orientation::Vertical, 0);
        v.set_size_request(200, -1);
        let url = ch.image_tag.as_deref().map(|tag| c.image_url(item_id, "Chapter", Some(tag), Some(400), Some(i as i32)));
        v.append(&images::art(url.as_deref(), 200, 112, ch.name.as_deref(), "poster"));
        let name = ch.name.clone().unwrap_or_else(|| f("Chapter {a0}", &[("a0", &(i + 1))]));
        v.append(&gtk::Label::builder().label(&name).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(1).css_classes(["card-title"]).build());
        v.append(&gtk::Label::builder().label(fmt::clock(ticks_to_ms(ch.start_position_ticks))).xalign(0.0).css_classes(["card-subtitle"]).build());
        b.set_child(Some(&v));
        let (w, id, ms) = (win.clone(), item_id.to_string(), ticks_to_ms(ch.start_position_ticks));
        b.connect_clicked(move |_| crate::player::play_queue(&w, vec![id.clone()], 0, Some(ms), None, None, None));
        strip.append(&b);
    }
    col.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&strip).build());
    Some(col.upcast())
}

fn people_row(win: &Window, c: &Client, title: &str, people: &[BaseItemPerson]) -> Option<gtk::Widget> {
    if people.is_empty() {
        return None;
    }
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&cards::section_header(title, None));
    let strip = gtk::Box::builder().spacing(16).margin_start(GUTTER).margin_end(GUTTER).build();
    let mut seen = std::collections::HashSet::new();
    for p in people {
        let key = format!("{}{}{}", p.id, p.role.as_deref().unwrap_or(""), p.kind.as_deref().unwrap_or(""));
        if !seen.insert(key) {
            continue;
        }
        let v = gtk::Box::new(gtk::Orientation::Vertical, 0);
        v.set_size_request(if widgets::large_text() { 140 } else { 88 }, -1); // (A name broke off within a word.)
        let url = p.primary_image_tag.as_deref().map(|tag| c.image_url(&p.id, "Primary", Some(tag), Some(200), None));
        let art = images::art(url.as_deref(), 80, 80, Some(&fmt::initials(p.name.as_deref().unwrap_or(""))), "person-art");
        art.set_halign(gtk::Align::Center);
        v.append(&art);
        v.append(&gtk::Label::builder().label(p.name.as_deref().unwrap_or("")).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(if widgets::large_text() { 4 } else { 2 }).ellipsize(gtk::pango::EllipsizeMode::End).justify(gtk::Justification::Center).max_width_chars(10).css_classes(["caption-heading"]).margin_top(8).build());
        if let Some(role) = p.role.clone().filter(|r| !r.trim().is_empty()).or(p.kind.clone()) {
            v.append(&gtk::Label::builder().label(&role).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(10).css_classes(["caption", "dim-label"]).build());
        }
        // From the top: a name on two lines doesn't push its neighbours' portraits down.
        let b = gtk::Button::builder().child(&v).css_classes(["card-button", "flat"]).valign(gtk::Align::Start).build();
        let (w, id) = (win.clone(), p.id.clone());
        b.connect_clicked(move |_| open(&w, &id));
        strip.append(&b);
    }
    col.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&strip).build());
    Some(col.upcast())
}

/// Codec and file details, folded away until asked for (MediaInfoBlock).
fn media_info(src: &MediaSourceInfo) -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_margin_start(GUTTER);
    col.set_margin_end(GUTTER);
    col.set_margin_top(8);
    let toggle = gtk::Button::builder().css_classes(["flat", "section-button"]).halign(gtk::Align::Start).build();
    let tl = widgets::label(t("Show file details"));
    tl.add_css_class("accent-text");
    if widgets::large_text() {
        tl.set_ellipsize(gtk::pango::EllipsizeMode::None);
        tl.set_wrap(true);
    }
    toggle.set_child(Some(&tl));
    let rev = gtk::Revealer::new();
    let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    card.add_css_class("ctrl-card");
    let line = |label: &str, value: &str| {
        let r = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let l = widgets::label(label);
        l.set_width_chars(10);
        l.set_valign(gtk::Align::Start);
        r.append(&l);
        r.append(&gtk::Label::builder().label(value).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).hexpand(true).css_classes(["mono"]).selectable(true).build());
        r
    };
    if let Some(cn) = &src.container {
        card.append(&line(t("File"), &format!("{}{}", cn.to_uppercase(), src.size.map(|s| format!(", {}", fmt::bytes(s))).unwrap_or_default())));
    }
    if let Some(v) = src.media_streams.iter().find(|s| s.is("Video")) {
        let parts: Vec<String> = [
            v.codec.as_ref().map(|c| c.to_uppercase()),
            v.profile.clone(),
            v.width.map(|w| format!("{w}×{}", v.height.unwrap_or(0))),
            v.video_range_type.clone().or(v.video_range.clone()),
            v.bit_depth.map(|b| format!("{b}-bit")),
            v.real_frame_rate.map(|r| f("{a0} fps", &[("a0", &format!("{r:.3}"))])),
            v.bit_rate.map(|b| f("{a0} kbps", &[("a0", &(b / 1000))])),
        ]
        .into_iter()
        .flatten()
        .collect();
        card.append(&line(t("Video"), &parts.join(", ")));
    }
    for a in src.media_streams.iter().filter(|s| s.is("Audio")) {
        card.append(&line(t("Audio"), &format!("{}{}", stream_label(a), a.channel_layout.as_ref().map(|l| format!(", {l}")).unwrap_or_default())));
    }
    for s in src.media_streams.iter().filter(|s| s.is("Subtitle")).take(10) {
        card.append(&line(t("Subtitles"), &stream_label(s)));
    }
    rev.set_child(Some(&card));
    col.append(&toggle);
    col.append(&rev);
    toggle.connect_clicked(move |_| {
        let open = !rev.reveals_child();
        rev.set_reveal_child(open);
        tl.set_label(&(if open { t("Hide file details") } else { t("Show file details") }).to_uppercase());
    });
    col.upcast()
}
