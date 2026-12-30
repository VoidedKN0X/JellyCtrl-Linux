// SPDX-License-Identifier: GPL-3.0-only
//! The Library tab and library screens (LibrariesScreen.kt, LibraryScreen.kt, ListScreen.kt):
//! every library as a tile with Favourites and Downloads above them; a library's tabs (Movies and
//! Genres, Shows / Episodes / Genres, Albums / Album artists / Songs / Playlists / Genres, …) with
//! sort and filters; and the generic lists (genre, studio, person, year, continue watching, next up).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use crate::api::library::{ItemQuery, strings};
use crate::api::models::Item;
use crate::data::accounts;
use crate::i18n::{f, p, t};
use crate::ui::cards::{GUTTER, PageFetch, PagedGrid};
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

/// A generic list of items: kind = genre | studio | resume | nextup | latest | person | tag | year | artist (ListRoute).
#[derive(Clone, Debug, Default)]
pub struct ListSpec {
    pub title: String,
    pub kind: String,
    pub param: Option<String>,
    pub parent_id: Option<String>,
    pub item_types: Option<String>,
}

impl ListSpec {
    pub fn new(title: &str, kind: &str, param: Option<&str>) -> Self {
        Self { title: title.into(), kind: kind.into(), param: param.map(str::to_string), ..Default::default() }
    }
}

// ---------------------------------------------------------------- the Library tab

pub fn libraries_tab(win: &Window) -> gtk::Widget {
    let w = win.clone();
    let loader = widgets::Loader::new(
        || async {
            let c = accounts::require()?;
            c.user_views().await
        },
        move |views: Vec<Item>| content(&w, views),
    );
    loader.in_tab.set(true);
    // Refresh when the account changes or the tab is pulled down.
    let l2 = loader.clone();
    accounts::watch(&loader.stack, move || l2.reload());
    loader.stack.clone().upcast()
}

fn content(win: &Window, views: Vec<Item>) -> gtk::Widget {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    widgets::clear_of_bars(&body, 32);
    let head = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let l = widgets::label(&p("{n} library", "{n} libraries", views.len() as i64, &[]));
    l.set_margin_start(GUTTER);
    l.set_margin_top(6);
    head.append(&l);
    head.append(&widgets::tab_title(win, t("Library")));
    body.append(&head);
    let group = Group::new(None);
    group.root.set_margin_top(0);
    let w = win.clone();
    group.add(&widgets::nav_row(t("Favourites"), None, Some("heart-outline-symbolic"), move || crate::ui::favorites::open(&w)));
    let w = win.clone();
    group.add(&widgets::nav_row(t("Downloads"), crate::ui::downloads::summary().as_deref(), Some("folder-download-symbolic"), move || crate::ui::downloads::open(&w)));
    body.append(&group.root);
    if views.is_empty() {
        body.append(&widgets::as_tall_as_text(widgets::empty("folder-videos-symbolic", t("No libraries yet"), Some(t("Libraries you have access to will show up here.")))));
    }
    let tiles = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).min_children_per_line(1).max_children_per_line(3).column_spacing(14).row_spacing(14).homogeneous(true).build();
    tiles.set_margin_start(GUTTER);
    tiles.set_margin_end(GUTTER);
    tiles.set_margin_top(14);
    if let Some(client) = accounts::client() {
        for v in &views {
            let url = v.image_tags.get("Primary").map(|tag| client.image_url(&v.id, "Primary", Some(tag), Some(800), None));
            let art = crate::ui::images::art(url.as_deref(), -1, -1, None, "library-tile");
            art.set_hexpand(true);
            let shade = gtk::Box::builder().css_classes(["library-shade"]).can_target(false).build();
            art.add_overlay(&shade);
            let info = gtk::Box::new(gtk::Orientation::Vertical, 4);
            info.set_valign(gtk::Align::End);
            info.set_margin_start(20);
            info.set_margin_bottom(16);
            info.set_margin_end(20);
            if let Some(ct) = &v.collection_type {
                info.append(&widgets::label(collection_name(ct)));
            }
            info.append(&gtk::Label::builder().label(v.name()).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["title-2"]).build());
            info.set_can_target(false);
            art.add_overlay(&info);
            // At least 280 wide (16:9), so phones get one tile a row and tablets several.
            art.set_size_request(280, 180);
            let b = gtk::Button::builder().child(&art).css_classes(["card-button", "flat"]).build();
            let (w, it) = (win.clone(), v.clone());
            b.connect_clicked(move |_| crate::ui::nav::open_item(&w, &it));
            tiles.append(&b);
        }
    }
    body.append(&tiles);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build();
    sc.upcast()
}

// ---------------------------------------------------------------- a library

#[derive(Clone, Copy, PartialEq, Debug)]
enum Sort {
    Name,
    Added,
    Released,
    Rating,
    Critic,
    Played,
    Runtime,
    PlayCount,
    Random,
}

impl Sort {
    const ALL: [Sort; 9] = [Sort::Name, Sort::Added, Sort::Released, Sort::Rating, Sort::Critic, Sort::Played, Sort::Runtime, Sort::PlayCount, Sort::Random];
    fn label(self) -> &'static str {
        match self {
            Sort::Name => t("Name"),
            Sort::Added => t("Date added"),
            Sort::Released => t("Release date"),
            Sort::Rating => t("Rating"),
            Sort::Critic => t("Critic rating"),
            Sort::Played => t("Last watched"),
            Sort::Runtime => t("Length"),
            Sort::PlayCount => t("Times played"),
            Sort::Random => t("Random"),
        }
    }
    fn fields(self) -> Vec<String> {
        strings(match self {
            Sort::Name => &["SortName"],
            Sort::Added => &["DateCreated", "SortName"],
            Sort::Released => &["PremiereDate", "ProductionYear", "SortName"],
            Sort::Rating => &["CommunityRating", "SortName"],
            Sort::Critic => &["CriticRating", "SortName"],
            Sort::Played => &["DatePlayed", "SortName"],
            Sort::Runtime => &["Runtime", "SortName"],
            Sort::PlayCount => &["PlayCount", "SortName"],
            Sort::Random => &["Random"],
        })
    }
    fn orders(self) -> (&'static str, &'static str) {
        match self {
            Sort::Name => (t("A to Z"), t("Z to A")),
            Sort::Added | Sort::Released => (t("oldest first"), t("newest first")),
            Sort::Rating | Sort::Critic => (t("lowest first"), t("highest first")),
            Sort::Played => (t("longest ago"), t("most recent")),
            Sort::Runtime => (t("shortest first"), t("longest first")),
            Sort::PlayCount => (t("fewest first"), t("most first")),
            Sort::Random => ("", ""),
        }
    }
}

fn filters() -> [(&'static str, &'static str); 4] {
    [(t("Unwatched"), "IsUnplayed"), (t("Watched"), "IsPlayed"), (t("Favourites"), "IsFavorite"), (t("In progress"), "IsResumable")]
}

#[derive(Clone)]
struct LibTab {
    label: &'static str,
    types: Vec<String>,
    /// "items", "genres", "artists" or "playlists".
    kind: &'static str,
    recursive: bool,
}

fn tab(label: &'static str, types: &[&str], kind: &'static str) -> LibTab {
    LibTab { label, types: strings(types), kind, recursive: true }
}

fn tabs_for(ct: Option<&str>) -> Vec<LibTab> {
    match ct {
        Some("movies") => vec![tab(t("Movies"), &["Movie"], "items"), tab(t("Genres"), &["Movie"], "genres")],
        Some("tvshows") => vec![tab(t("Shows"), &["Series"], "items"), tab(t("Episodes"), &["Episode"], "items"), tab(t("Genres"), &["Series"], "genres")],
        Some("music") => vec![
            tab(t("Albums"), &["MusicAlbum"], "items"),
            tab(t("Album artists"), &[], "artists"),
            tab(t("Songs"), &["Audio"], "items"),
            tab(t("Playlists"), &["Playlist"], "playlists"),
            tab(t("Genres"), &["MusicAlbum"], "genres"),
        ],
        Some("musicvideos") => vec![tab(t("Videos"), &["MusicVideo"], "items")],
        Some("boxsets") => vec![tab(t("Collections"), &["BoxSet"], "items")],
        Some("playlists") => vec![tab(t("Playlists"), &["Playlist"], "playlists")],
        Some("books") => vec![tab(t("Books"), &["Book", "AudioBook"], "items")],
        Some("photos") | Some("homevideos") | Some("folders") => vec![LibTab { label: t("Folders"), types: vec![], kind: "items", recursive: false }],
        _ => vec![LibTab { label: t("All"), types: vec![], kind: "items", recursive: false }],
    }
}

/// What a library holds, in the phone's language ("tvshows" on the server).
fn collection_name(kind: &str) -> &str {
    match kind {
        "movies" => t("Movies"),
        "tvshows" => t("Shows"),
        "music" => t("Music"),
        "musicvideos" => t("Music videos"),
        "homevideos" => t("Home videos & photos"),
        "boxsets" => t("Collections"),
        "books" => t("Books"),
        "playlists" => t("Playlists"),
        "livetv" => t("Live TV"),
        k => k,
    }
}

pub fn open_library(win: &Window, id: &str, name: &str, collection_type: Option<&str>) {
    if collection_type == Some("livetv") {
        crate::ui::livetv::open(win);
        return;
    }
    let tabs = tabs_for(collection_type);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let tab_index = Rc::new(Cell::new(0usize));
    let sort = Rc::new(Cell::new(Sort::Name));
    let desc = Rc::new(Cell::new(false));
    let chosen: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(vec![]));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.set_vexpand(true);
    let filter_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    filter_bar.add_css_class("filter-chips");
    filter_bar.set_margin_start(GUTTER);
    filter_bar.set_margin_end(GUTTER);
    filter_bar.set_margin_top(6);
    filter_bar.set_margin_bottom(6);
    let filter_scroll = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&filter_bar).build();

    let parent = id.to_string();
    let show: Rc<dyn Fn()> = {
        let (win, tabs, tab_index, sort, desc, chosen, content, filter_scroll, parent) = (win.clone(), tabs.clone(), tab_index.clone(), sort.clone(), desc.clone(), chosen.clone(), content.clone(), filter_scroll.clone(), parent.clone());
        Rc::new(move || {
            while let Some(c) = content.first_child() {
                content.remove(&c);
            }
            let tb = tabs[tab_index.get().min(tabs.len() - 1)].clone();
            filter_scroll.set_visible(tb.kind == "items" || tb.kind == "playlists");
            let w: gtk::Widget = match tb.kind {
                "genres" => genre_list(&win, &parent, &tb.types),
                "artists" => {
                    let parent = parent.clone();
                    let fetch: PageFetch = Rc::new(move |start, limit| {
                        let parent = parent.clone();
                        Box::pin(async move {
                            let c = accounts::require()?;
                            let r = c.album_artists(Some(&parent), start, limit).await?;
                            Ok((r.items, r.total_record_count))
                        })
                    });
                    PagedGrid::new(&win, fetch, t("Nothing here"), false).root.clone().upcast()
                }
                _ => {
                    let (parent, s, d, fl) = (parent.clone(), sort.get(), desc.get(), chosen.borrow().clone());
                    let empty = if fl.is_empty() { t("This library is empty") } else { t("Nothing matches these filters") };
                    let fetch: PageFetch = Rc::new(move |start, limit| {
                        let q = ItemQuery {
                            parent_id: Some(parent.clone()),
                            include_item_types: tb.types.clone(),
                            recursive: tb.recursive,
                            sort_by: if !tb.recursive && s == Sort::Name { strings(&["IsFolder", "SortName"]) } else { s.fields() },
                            sort_order: if d { "Descending".into() } else { "Ascending".into() },
                            filters: fl.iter().map(|x| x.to_string()).collect(),
                            ..Default::default()
                        };
                        Box::pin(async move {
                            let c = accounts::require()?;
                            let r = c.items(&q, start, limit).await?;
                            Ok((r.items, r.total_record_count))
                        })
                    });
                    PagedGrid::new(&win, fetch, empty, true).root.clone().upcast()
                }
            };
            content.append(&w);
        })
    };

    // The sort chip and the filter chips.
    let refill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let fill: Rc<dyn Fn()> = {
        let (win, filter_bar, sort, desc, chosen, show, refill) = (win.clone(), filter_bar.clone(), sort.clone(), desc.clone(), chosen.clone(), show.clone(), refill.clone());
        Rc::new(move || {
            while let Some(c) = filter_bar.first_child() {
                filter_bar.remove(&c);
            }
            let s = sort.get();
            let sb = gtk::Button::builder().css_classes(["lib-chip"]).build();
            if s != Sort::Name || desc.get() {
                sb.add_css_class("checked");
            }
            sb.set_child(Some(&adw::ButtonContent::builder().icon_name(if desc.get() { "go-down-symbolic" } else { "go-up-symbolic" }).label(s.label()).build()));
            {
                let (win, sort, desc, show, refill) = (win.clone(), sort.clone(), desc.clone(), show.clone(), refill.clone());
                sb.connect_clicked(move |_| {
                    let mut opts: Vec<((u8, bool), String)> = vec![];
                    for (i, o) in Sort::ALL.iter().enumerate() {
                        if *o == Sort::Random {
                            opts.push(((i as u8, false), o.label().to_string()));
                        } else {
                            let (a, d) = o.orders();
                            opts.push(((i as u8, false), f("{a0}, {a1}", &[("a0", &o.label()), ("a1", &a)])));
                            opts.push(((i as u8, true), f("{a0}, {a1}", &[("a0", &o.label()), ("a1", &d)])));
                        }
                    }
                    let cur = (Sort::ALL.iter().position(|x| *x == sort.get()).unwrap_or(0) as u8, desc.get());
                    let (sort, desc, show, refill) = (sort.clone(), desc.clone(), show.clone(), refill.clone());
                    widgets::choose(&win, t("Sort by"), None, opts, Some(cur), move |(i, d)| {
                        sort.set(Sort::ALL[i as usize]);
                        desc.set(d);
                        show();
                        if let Some(f) = refill.borrow().clone() {
                            gtk::glib::idle_add_local_once(move || f());
                        }
                    });
                });
            }
            filter_bar.append(&sb);
            for (label, value) in filters() {
                let on = chosen.borrow().contains(&value);
                let fb = gtk::ToggleButton::builder().label(label).active(on).css_classes(["lib-chip"]).build();
                let (chosen, show) = (chosen.clone(), show.clone());
                fb.connect_toggled(move |b| {
                    {
                        let mut fl = chosen.borrow_mut();
                        fl.retain(|x| *x != value);
                        if b.is_active() {
                            fl.push(value);
                        }
                    }
                    show();
                });
                filter_bar.append(&fb);
            }
        })
    };
    refill.replace(Some(fill.clone()));
    // The fill closure holds itself (through `refill`): let go when the screen closes.
    {
        let refill = refill.clone();
        crate::ui::release::on_close(&filter_bar, move || drop(refill.take()));
    }
    fill();

    if tabs.len() > 1 {
        let items: Vec<(usize, String)> = tabs.iter().enumerate().map(|(i, tb)| (i, tb.label.to_string())).collect();
        let (ti, show) = (tab_index.clone(), show.clone());
        let chips = widgets::chips(items, Some(0), move |i| {
            ti.set(i);
            show();
        });
        body.append(&chips);
    }
    body.append(&filter_scroll);
    body.append(&content);
    show();
    let (page, header) = widgets::page(name, &body);
    if tabs.first().is_some_and(|tb| tb.kind == "items" || tb.kind == "playlists") {
        let shuffle_item = Item { id: id.to_string(), kind: Some("CollectionFolder".into()), collection_type: collection_type.map(str::to_string), is_folder: true, ..Default::default() };
        let w = win.clone();
        header.pack_end(&widgets::icon_button("media-playlist-shuffle-symbolic", t("Shuffle"), move |_| crate::ui::nav::shuffle(&w, &shuffle_item)));
    }
    win.push(&page);
}

fn genre_list(win: &Window, parent: &str, types: &[String]) -> gtk::Widget {
    let (parent, types) = (parent.to_string(), types.to_vec());
    let (p2, t2) = (parent.clone(), types.clone());
    let w = win.clone();
    let loader = widgets::Loader::new(
        move || {
            let (parent, types) = (parent.clone(), types.clone());
            async move { accounts::require()?.genres(Some(&parent), &types).await }
        },
        move |genres: Vec<Item>| {
            if genres.is_empty() {
                return widgets::empty("folder-symbolic", t("Nothing here"), None).upcast();
            }
            let g = Group::new(None);
            for genre in &genres {
                let name = genre.name().to_string();
                let (w, p, ty) = (w.clone(), p2.clone(), t2.clone());
                g.add(&widgets::nav_row(&name.clone(), None, None, move || {
                    open_list(&w, ListSpec { title: name.clone(), kind: "genre".into(), param: Some(name.clone()), parent_id: Some(p.clone()), item_types: Some(ty.join(",")) })
                }));
            }
            widgets::scroll(&g.root).upcast()
        },
    );
    loader.stack.clone().upcast()
}

// ---------------------------------------------------------------- generic lists

pub fn open_list(win: &Window, spec: ListSpec) {
    let types: Vec<String> = spec.item_types.as_deref().unwrap_or("").split(',').filter(|s| !s.is_empty()).map(str::to_string).collect();
    let s = spec.clone();
    let fetch: PageFetch = Rc::new(move |start, limit| {
        let (s, types) = (s.clone(), types.clone());
        Box::pin(async move {
            let c = accounts::require()?;
            match s.kind.as_str() {
                "resume" | "nextup" => {
                    if start > 0 {
                        return Ok((vec![], start));
                    }
                    let v = if s.kind == "resume" { c.resume_items("Video", 200).await? } else { c.next_up(200, None).await? };
                    let n = v.len() as i32;
                    Ok((v, n))
                }
                _ => {
                    let mut q = ItemQuery {
                        parent_id: s.parent_id.clone(),
                        include_item_types: if types.is_empty() { strings(&["Movie", "Series", "MusicAlbum", "MusicVideo", "Video", "BoxSet"]) } else { types.clone() },
                        recursive: true,
                        ..Default::default()
                    };
                    let param = s.param.clone();
                    match s.kind.as_str() {
                        "genre" => q.genres = param.into_iter().collect(),
                        "studio" => q.studio_ids = param.into_iter().collect(),
                        "person" => {
                            q.person_ids = param.into_iter().collect();
                            q.include_item_types = strings(&["Movie", "Series", "Episode", "MusicVideo"]);
                        }
                        "year" => q.years = param.and_then(|y| y.parse().ok()).into_iter().collect(),
                        "artist" => {
                            q.artist_ids = param.into_iter().collect();
                            q.include_item_types = strings(&["MusicAlbum"]);
                        }
                        "tag" => q.tags = param.into_iter().collect(),
                        _ => {}
                    }
                    let r = c.items(&q, start, limit).await?;
                    Ok((r.items, r.total_record_count))
                }
            }
        })
    });
    let grid = PagedGrid::new(win, fetch, t("Nothing here"), true);
    let (page, _) = widgets::page(&spec.title, &grid.root);
    win.push(&page);
}
