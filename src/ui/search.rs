// SPDX-License-Identifier: GPL-3.0-only
//! The Search tab (SearchScreen.kt): type at least two letters and everything on the server that
//! matches shows up in rows by kind (movies, shows, episodes, collections, albums, artists, songs,
//! music videos, videos, playlists, channels, programmes, books, people).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use crate::api::library::{ItemQuery, strings};
use crate::api::models::Item;
use crate::data::accounts;
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::cards::GUTTER;
use crate::ui::widgets;
use crate::ui::window::Window;

fn groups() -> Vec<(&'static str, Vec<String>)> {
    vec![
        (t("Movies"), strings(&["Movie"])),
        (t("Shows"), strings(&["Series"])),
        (t("Episodes"), strings(&["Episode"])),
        (t("Collections"), strings(&["BoxSet"])),
        (t("Albums"), strings(&["MusicAlbum"])),
        (t("Artists"), strings(&["MusicArtist"])),
        (t("Songs"), strings(&["Audio"])),
        (t("Music videos"), strings(&["MusicVideo"])),
        (t("Videos"), strings(&["Video"])),
        (t("Playlists"), strings(&["Playlist"])),
        (t("Channels"), strings(&["TvChannel"])),
        (t("Programs"), strings(&["Program"])),
        (t("Books"), strings(&["Book", "AudioBook"])),
        (t("People"), strings(&["Person"])),
    ]
}

pub fn tab(win: &Window) -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let l = widgets::label(&format!("{} · {}", "JELLYCTRL", t("Search").to_uppercase()));
    l.set_margin_start(GUTTER);
    l.set_margin_top(6);
    col.append(&l);
    col.append(&widgets::tab_title(win, t("Search")));
    let entry = gtk::SearchEntry::builder().placeholder_text(t("Films, shows, music, people")).margin_start(GUTTER).margin_end(GUTTER).margin_bottom(6).css_classes(["search-field"]).build();
    crate::ui::hint::fits(&entry);
    crate::ui::widgets::said_as(&entry, t("Films, shows, music, people"));
    col.append(&entry);
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).transition_type(gtk::StackTransitionType::Crossfade).build();
    stack.add_named(&widgets::above_bars(widgets::empty("system-search-symbolic", t("Find anything on your server"), Some(t("Start typing a title, actor, artist or song.")))), Some("idle"));
    stack.add_named(&widgets::loading(), Some("loading"));
    col.append(&stack);
    let generation = Rc::new(Cell::new(0u32));
    let last: Rc<RefCell<Option<(String, Vec<(&'static str, Vec<Item>)>)>>> = Rc::new(RefCell::new(None));
    let render: Rc<dyn Fn()> = {
        let (win, stack, last) = (win.clone(), stack.clone(), last.clone());
        Rc::new(move || {
            let Some((q, results)) = last.borrow().clone() else { return };
            let w: gtk::Widget = if results.is_empty() {
                widgets::above_bars(widgets::empty("system-search-symbolic", t("No matches"), Some(&f("Nothing on your server matches \"{a0}\". Check the spelling or try fewer words.", &[("a0", &q)])))).upcast()
            } else {
                let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
                widgets::clear_of_bars(&body, 24);
                if let Some(client) = accounts::client() {
                    for (label, items) in &results {
                        let landscape = items.first().is_some_and(|i| matches!(i.kind(), "Episode" | "Video"));
                        if let Some(r) = crate::ui::cards::item_row(&win, &client, label, items, landscape, None, None, true) {
                            body.append(&r);
                        }
                    }
                }
                gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build().upcast()
            };
            if let Some(old) = stack.child_by_name("results") {
                stack.remove(&old);
            }
            stack.add_named(&w, Some("results"));
            stack.set_visible_child_name("results");
        })
    };
    // Watched or favourite changes show on the results at once.
    {
        let (last, render) = (last.clone(), render.clone());
        crate::ui::events::watch(&stack, move |ch| {
            let has = last.borrow().is_some();
            if has {
                if let Some((_, r)) = last.borrow_mut().as_mut() {
                    for (_, items) in r.iter_mut() {
                        items.retain(|i| !(ch.gone && Item::same_id(&i.id, &ch.item_id)));
                        for i in items.iter_mut() {
                            ch.apply(i);
                        }
                    }
                }
                render();
            }
        });
    }
    entry.set_search_delay(350);
    let (st, gen2) = (stack.clone(), generation.clone());
    entry.connect_search_changed(move |e| {
        let q = e.text().trim().to_string();
        let g = gen2.get() + 1;
        gen2.set(g);
        if q.chars().count() < 2 {
            last.replace(None);
            st.set_visible_child_name("idle");
            return;
        }
        if last.borrow().is_none() {
            st.set_visible_child_name("loading");
        }
        let (st, gen2, last, render) = (st.clone(), gen2.clone(), last.clone(), render.clone());
        rt::spawn_local(async move {
            let q2 = q.clone();
            let r = rt::run(async move {
                let c = accounts::require()?;
                let futs = groups().into_iter().map(|(label, types)| {
                    let (c, q) = (c.clone(), q2.clone());
                    async move {
                        let iq = ItemQuery { search_term: Some(q), include_item_types: types, recursive: true, ..Default::default() };
                        (label, c.items(&iq, 0, 24).await.map(|r| r.items).unwrap_or_default())
                    }
                });
                let all = futures_util::future::join_all(futs).await;
                anyhow::Ok(all.into_iter().filter(|(_, v)| !v.is_empty()).collect::<Vec<_>>())
            })
            .await;
            if gen2.get() != g {
                return;
            }
            match r {
                Ok(results) => {
                    last.replace(Some((q, results)));
                    render();
                }
                Err(e) => {
                    let w = widgets::above_bars(widgets::empty("system-search-symbolic", t("Search didn't work"), Some(&crate::ui::util::humanize(&e))));
                    if let Some(old) = st.child_by_name("results") {
                        st.remove(&old);
                    }
                    st.add_named(&w, Some("results"));
                    st.set_visible_child_name("results");
                }
            }
        });
    });
    // For checking on a device: JELLYCTRL_SEARCH=<text> searches straight away.
    if let Ok(q) = crate::hook!("JELLYCTRL_SEARCH") {
        entry.set_text(&q);
    }
    col.upcast()
}
