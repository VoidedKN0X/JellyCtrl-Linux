// SPDX-License-Identifier: GPL-3.0-only
//! The Home tab (HomeScreen.kt): the accent "Continue" card, the featured carousel, Continue
//! watching, Next up, upcoming episodes, On TV now, Keep listening and "New in …" per library, in
//! the order and with the rows chosen under Settings › Home screen. Pull down to refresh.

use std::rc::Rc;

use adw::prelude::*;

use crate::api::Client;
use crate::api::models::Item;
use crate::data::{accounts, prefs};
use crate::i18n::{f, p, t};
use crate::rt;
use crate::ui::cards::{self, GUTTER};
use crate::ui::fmt;
use crate::ui::widgets;
use crate::ui::window::Window;

#[derive(Default)]
struct HomeData {
    views: Vec<Item>,
    featured: Vec<Item>,
    resume: Vec<Item>,
    resume_audio: Vec<Item>,
    next_up: Vec<Item>,
    latest: Vec<(Item, Vec<Item>)>,
    live_now: Vec<Item>,
    upcoming: Vec<Item>,
}

async fn load(client: Client, shown: Vec<String>) -> anyhow::Result<HomeData> {
    let want_upcoming = shown.iter().any(|s| s == "UPCOMING");
    let c = client.clone();
    let upcoming = async move { if want_upcoming { c.upcoming_episodes(30).await.unwrap_or_default() } else { vec![] } };
    let c = client.clone();
    let resume = async move { c.resume_items("Video", 24).await.unwrap_or_default() };
    let c = client.clone();
    let resume_audio = async move { c.resume_items("Audio", 12).await.unwrap_or_default() };
    let c = client.clone();
    let next = async move { c.next_up(24, None).await.unwrap_or_default() };
    let c = client.clone();
    let views_and_more = async move {
        let views = c.user_views().await?;
        let latest_views: Vec<Item> = views.iter().filter(|v| !matches!(v.collection_type.as_deref(), Some("livetv") | Some("playlists") | Some("boxsets") | Some("folders"))).cloned().collect();
        let latest = futures_util::future::join_all(latest_views.into_iter().map(|v| {
            let c = c.clone();
            async move {
                let items = c.latest(&v.id, 20).await.unwrap_or_default();
                (v, items)
            }
        }))
        .await;
        let live = if views.iter().any(|v| v.collection_type.as_deref() == Some("livetv")) {
            c.live_tv_channels().await.unwrap_or_default().into_iter().filter(|ch| ch.current_program.is_some()).take(20).collect()
        } else {
            vec![]
        };
        anyhow::Ok((views, latest, live))
    };
    let (upcoming, resume, resume_audio, next, vm) = futures_util::join!(upcoming, resume, resume_audio, next, views_and_more);
    let (views, latest, live_now) = vm?;
    // Featured: the newest films and shows with proper artwork, interleaved across libraries.
    let lists: Vec<Vec<&Item>> = latest
        .iter()
        .filter(|(v, _)| matches!(v.collection_type.as_deref(), Some("movies") | Some("tvshows") | None))
        .map(|(_, items)| items.iter().filter(|i| !i.backdrop_image_tags.is_empty() && matches!(i.kind(), "Movie" | "Series")).take(4).collect())
        .collect();
    let mut featured: Vec<Item> = vec![];
    for i in 0..4 {
        for l in &lists {
            if let Some(it) = l.get(i) {
                if !featured.iter().any(|f| f.id == it.id) {
                    featured.push((*it).clone());
                }
            }
        }
    }
    featured.truncate(6);
    Ok(HomeData { views, featured, resume, resume_audio, next_up: next, latest, live_now, upcoming })
}

pub fn tab(win: &Window) -> gtk::Widget {
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).transition_type(gtk::StackTransitionType::Crossfade).build();
    stack.add_named(&widgets::loading(), Some("loading"));
    let reload: Rc<dyn Fn(bool)> = {
        let (win, stack) = (win.clone(), stack.clone());
        let busy = Rc::new(std::cell::Cell::new(false));
        Rc::new(move |quiet: bool| {
            let Some(client) = accounts::client() else { return };
            if busy.replace(true) {
                return;
            }
            if !quiet || stack.child_by_name("content").is_none() {
                stack.set_visible_child_name("loading");
            }
            let shown = prefs::load().home_shown();
            let (win, stack, busy) = (win.clone(), stack.clone(), busy.clone());
            rt::spawn_local(async move {
                let c2 = client.clone();
                let r = rt::run(load(c2, shown)).await;
                busy.set(false);
                let w: gtk::Widget = match r {
                    Ok(d) => content(&win, &client, d),
                    Err(e) => {
                        let s = stack.clone();
                        let w2 = win.clone();
                        widgets::above_bars(widgets::error_view(&e, move || {
                            let _ = &s;
                            if let Some(r) = RELOAD.with(|r| r.borrow().clone()) {
                                r(false);
                            }
                            let _ = &w2;
                        }))
                        .upcast()
                    }
                };
                let name = "content";
                if let Some(old) = stack.child_by_name(name) {
                    stack.remove(&old);
                }
                stack.add_named(&w, Some(name));
                stack.set_visible_child_name(name);
            });
        })
    };
    RELOAD.with(|r| r.replace(Some(reload.clone())));
    reload(false);
    // A row switched on or off, or moved: show it.
    {
        let r = reload.clone();
        let last = Rc::new(std::cell::RefCell::new(prefs::load().home_shown()));
        prefs::watch(&stack, move |p| {
            let now = p.home_shown();
            if *last.borrow() != now {
                last.replace(now);
                r(true);
            }
        });
    }
    // Watched or favourite changes made elsewhere: Continue watching and Next up drop finished items.
    {
        let r = reload.clone();
        crate::ui::events::watch(&stack, move |_| r(true));
    }
    stack.upcast()
}

thread_local! {
    static RELOAD: std::cell::RefCell<Option<Rc<dyn Fn(bool)>>> = const { std::cell::RefCell::new(None) };
}

/// Loads the Home tab again (after playback, a sign-in change…).
pub fn refresh() {
    if let Some(r) = RELOAD.with(|r| r.borrow().clone()) {
        r(true);
    }
}

fn content(win: &Window, client: &Client, d: HomeData) -> gtk::Widget {
    if d.views.is_empty() {
        // It can be pulled too: an admin may have given access meanwhile.
        return pullable(&widgets::above_bars(widgets::empty("folder-videos-symbolic", t("No libraries yet"), Some(t("This account can't see any libraries. An admin can give access in the server dashboard.")))));
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    widgets::clear_of_bars(&body, 32);
    let sections = prefs::load().home_shown();
    for s in &sections {
        let w: Option<gtk::Widget> = match s.as_str() {
            "CONTINUE_CARD" => d.resume.first().map(|i| resume_hero(win, i)),
            "FEATURED" => (!d.featured.is_empty()).then(|| featured(win, client, &d.featured)),
            "CONTINUE_WATCHING" => {
                let more: Option<Rc<dyn Fn()>> = (d.resume.len() > 6).then(|| {
                    let w = win.clone();
                    Rc::new(move || crate::ui::library::open_list(&w, crate::ui::library::ListSpec::new(t("Continue watching"), "resume", None))) as Rc<dyn Fn()>
                });
                cards::item_row(win, client, t("Continue watching"), &d.resume, true, more, None, true)
            }
            "NEXT_UP" => {
                let more: Option<Rc<dyn Fn()>> = (d.next_up.len() > 6).then(|| {
                    let w = win.clone();
                    Rc::new(move || crate::ui::library::open_list(&w, crate::ui::library::ListSpec::new(t("Next up"), "nextup", None))) as Rc<dyn Fn()>
                });
                cards::item_row(win, client, t("Next up"), &d.next_up, true, more, None, true)
            }
            "UPCOMING" => {
                let sub = |i: &Item| {
                    let parts: Vec<String> = [fmt::episode_code(i), fmt::air_day(i.premiere_date.as_deref())].into_iter().flatten().collect();
                    Some(parts.join(" · ")).filter(|s| !s.is_empty())
                };
                cards::item_row(win, client, t("Upcoming episodes"), &d.upcoming, true, None, Some(&sub), false)
            }
            "LIVE_TV" => {
                let w = win.clone();
                cards::item_row(win, client, t("On TV now"), &d.live_now, true, Some(Rc::new(move || crate::ui::livetv::open(&w))), None, false)
            }
            "CONTINUE_LISTENING" => cards::item_row(win, client, t("Keep listening"), &d.resume_audio, false, None, None, true),
            "LATEST" => {
                let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
                for (view, items) in &d.latest {
                    let (w, v) = (win.clone(), view.clone());
                    let more: Rc<dyn Fn()> = Rc::new(move || crate::ui::nav::open_item(&w, &v));
                    if let Some(r) = cards::item_row(win, client, &f("New in {a0}", &[("a0", &view.name())]), items, false, Some(more), None, true) {
                        col.append(&r);
                    }
                }
                Some(col.upcast())
            }
            _ => None,
        };
        if let Some(w) = w {
            body.append(&w);
        }
    }
    if sections.is_empty() {
        body.append(&widgets::as_tall_as_text(widgets::empty("folder-videos-symbolic", t("Every row is switched off"), Some(t("Pick what Home shows under your profile picture › Settings › Home screen.")))));
    }
    pullable(&body)
}

/// Scrolls, and a pull down at the top refreshes.
fn pullable(child: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(child).build();
    crate::ui::pull::on_pull(&sc, || {
        crate::api::ask_again();
        refresh();
    });
    sc.upcast()
}

/// The title you were last watching, on an accent card: percentage, Play, name and time left.
fn resume_hero(win: &Window, item: &Item) -> gtk::Widget {
    let progress = fmt::resume_progress(item).unwrap_or(0.0);
    let card = gtk::Box::new(gtk::Orientation::Vertical, 10);
    card.add_css_class("hero");
    card.set_margin_start(GUTTER);
    card.set_margin_end(GUTTER);
    card.set_margin_top(10);
    card.set_margin_bottom(4);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let l = widgets::label(t("Continue"));
    l.add_css_class("hero-label");
    l.set_hexpand(true);
    top.append(&l);
    if let Some(code) = fmt::episode_code(item) {
        let c = widgets::label(&code);
        c.add_css_class("hero-label");
        top.append(&c);
    }
    card.append(&top);
    let mid = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    mid.append(&gtk::Label::builder().label(((progress * 100.0) as i32).to_string()).css_classes(["big-number"]).valign(gtk::Align::End).build());
    mid.append(&gtk::Label::builder().label("%").css_classes(["big-number-unit"]).valign(gtk::Align::End).hexpand(true).xalign(0.0).build());
    let play = gtk::Button::builder().icon_name("media-playback-start-symbolic").tooltip_text(t("Play")).css_classes(["hero-play"]).valign(gtk::Align::Center).build();
    let (w, it) = (win.clone(), item.clone());
    play.connect_clicked(move |_| crate::ui::nav::play(&w, &it, false));
    mid.append(&play);
    card.append(&mid);
    let name = if item.kind() == "Episode" { item.series_name.clone().unwrap_or_else(|| item.name().into()) } else { item.name().into() };
    card.append(&gtk::Label::builder().label(&name).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build());
    let sub: Vec<String> = [if item.kind() == "Episode" { item.name.clone() } else { None }, fmt::time_left(item)].into_iter().flatten().collect();
    if !sub.is_empty() {
        card.append(&gtk::Label::builder().label(sub.join(" · ")).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["mono", "hero-sub"]).build());
    }
    let bar = widgets::progress(progress, "hero-progress");
    card.append(&bar);
    let click = gtk::GestureClick::new();
    let (w, it) = (win.clone(), item.clone());
    click.connect_released(move |g, _, _, _| {
        if let Some(c) = g.widget() {
            c.grab_focus();
            crate::ui::nav::open_item(&w, &it);
        }
    });
    card.add_controller(click);
    let (w, it) = (win.clone(), item.clone());
    cards::on_long_press(&card, Rc::new(move || crate::ui::actions::sheet(&w, &it)));
    card.upcast()
}

/// Full-bleed artwork carousel of new arrivals with Play and Details.
fn featured(win: &Window, client: &Client, items: &[Item]) -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 12);
    col.set_margin_top(14);
    let carousel = adw::Carousel::builder().spacing(10).allow_scroll_wheel(true).build();
    let n = items.len();
    for (i, item) in items.iter().enumerate() {
        let o = crate::ui::images::art(client.backdrop_image(item, 1280).as_deref(), -1, 460, None, "hero-art");
        o.set_hexpand(true);
        o.set_margin_start(GUTTER);
        o.set_margin_end(GUTTER);
        let shade = gtk::Box::builder().css_classes(["hero-shade"]).hexpand(true).vexpand(true).can_target(false).build();
        o.add_overlay(&shade);
        let info = gtk::Box::new(gtk::Orientation::Vertical, 10);
        info.set_valign(gtk::Align::End);
        info.set_margin_start(20);
        info.set_margin_end(20);
        info.set_margin_bottom(18);
        let lab = widgets::label(&f("NEW · {a0} OF {a1}", &[("a0", &(i + 1)), ("a1", &n)]));
        lab.add_css_class("accent-text");
        info.append(&lab);
        match client.logo_image(item, 800) {
            Some(logo) => info.append(&crate::ui::images::logo(&logo, item.name(), 240, 80, 2)),
            None => {
                info.append(&gtk::Label::builder().label(item.name()).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["title-1"]).build());
            }
        }
        let meta: Vec<String> = [
            item.production_year.map(|y| y.to_string()),
            Some(item.genres.iter().take(2).cloned().collect::<Vec<_>>().join(", ")).filter(|s| !s.is_empty()),
            if item.kind() == "Movie" { fmt::runtime(item.run_time_ticks) } else { item.child_count.map(|c| p("{n} season", "{n} seasons", c as i64, &[])) },
        ]
        .into_iter()
        .flatten()
        .collect();
        if !meta.is_empty() {
            info.append(&gtk::Label::builder().label(meta.join("  ·  ")).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["mono", "dim-label"]).build());
        }
        let buttons = gtk::Box::new(if widgets::large_text() { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }, 10);
        let (w, it) = (win.clone(), item.clone());
        buttons.append(&widgets::cta(t("Play"), Some("media-playback-start-symbolic"), move |_| crate::ui::nav::play(&w, &it, false)));
        let details = gtk::Button::builder().css_classes(["secondary-button"]).build();
        details.set_child(Some(&adw::ButtonContent::builder().icon_name("help-about-symbolic").label(t("Details")).build()));
        let (w, it) = (win.clone(), item.clone());
        crate::ui::fit::button(&details);
        details.connect_clicked(move |_| crate::ui::nav::open_item(&w, &it));
        buttons.append(&details);
        info.append(&buttons);
        o.add_overlay(&info);
        let click = gtk::GestureClick::new();
        let (w, it) = (win.clone(), item.clone());
        click.connect_released(move |_, _, _, _| crate::ui::nav::open_item(&w, &it));
        shade.set_can_target(true);
        shade.add_controller(click);
        carousel.append(&o);
    }
    col.append(&carousel);
    if n > 1 {
        col.append(&adw::CarouselIndicatorDots::builder().carousel(&carousel).build());
    }
    col.upcast()
}
