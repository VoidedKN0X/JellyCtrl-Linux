// SPDX-License-Identifier: GPL-3.0-only
//! Search and download subtitles with the server's subtitle plugins (SubtitleSearch.kt). Used by
//! the video player and the item page.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use crate::api::ApiError;
use crate::api::models::MediaStream;
use crate::api::subtitles::RemoteSubtitleInfo;
use crate::data::accounts;
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::util::humanize;
use crate::ui::widgets;
use crate::ui::window::Window;

enum State {
    Loading,
    Results(Vec<RemoteSubtitleInfo>),
    NoProvider,
    Failed(String),
}

/// Your subtitle language from Jellyfin, else this phone's language, else English (three letters).
fn start_language(preferred: &str, cultures: &[crate::api::subtitles::CultureDto]) -> String {
    let pref = preferred.trim().to_lowercase();
    let phone = match crate::i18n::language() {
        "nl" => "nld",
        "fr" => "fra",
        "de" => "deu",
        _ => "eng",
    };
    for wanted in [pref.as_str(), phone] {
        if wanted.is_empty() {
            continue;
        }
        if let Some(c) = cultures.iter().find(|c| c.codes().iter().any(|x| x == wanted)) {
            if let Some(code) = &c.three_letter {
                return code.to_lowercase();
            }
        }
        if wanted == pref && wanted.len() == 3 {
            return wanted.to_string();
        }
    }
    "eng".into()
}

/// The search sheet. `on_downloaded` gets the new subtitle stream (None while the server hasn't
/// listed it yet).
pub fn open(win: &Window, item_id: &str, source_id: Option<String>, title: Option<String>, on_downloaded: Rc<dyn Fn(Option<MediaStream>)>) {
    let Some(client) = accounts::client() else { return };
    let d = adw::Dialog::builder().title(t("Download subtitles")).content_width(460).content_height(640).build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_bottom(18);
    if let Some(tl) = title.filter(|s| !s.is_empty()) {
        body.append(&gtk::Label::builder().label(&tl).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).margin_start(6).build());
    }
    let lang_list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let lang_row = widgets::row(t("Language"), Some("…"), Some("preferences-desktop-locale-symbolic"));
    lang_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    lang_row.set_activatable(true);
    lang_list.append(&lang_row);
    body.append(&lang_list);
    let results = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&results);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&widgets::sheet_bar(t("Download subtitles")));
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));

    let languages: Rc<RefCell<Vec<(String, String)>>> = Rc::new(RefCell::new(vec![]));
    let language: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let downloading: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let item_id = item_id.to_string();

    // Shows a state below the language row.
    let render: Rc<RefCell<Option<Rc<dyn Fn(State)>>>> = Rc::new(RefCell::new(None));
    let search: Rc<dyn Fn()> = {
        let (client, item_id, language, render) = (client.clone(), item_id.clone(), language.clone(), render.clone());
        Rc::new(move || {
            let Some(lang) = language.borrow().clone() else { return };
            let Some(r) = render.borrow().clone() else { return };
            r(State::Loading);
            let (c, id) = (client.clone(), item_id.clone());
            rt::spawn_local(async move {
                let st = rt::run(async move {
                    match c.search_remote_subtitles(&id, &lang).await {
                        Ok(found) => {
                            if found.is_empty() && c.subtitle_provider_count().await == Some(0) {
                                return State::NoProvider;
                            }
                            let mut seen = std::collections::HashSet::new();
                            let mut v: Vec<RemoteSubtitleInfo> = found.into_iter().filter(|s| s.id.as_deref().is_some_and(|i| !i.is_empty()) && seen.insert(s.id.clone())).collect();
                            v.sort_by(|a, b| (b.is_hash_match == Some(true)).cmp(&(a.is_hash_match == Some(true))).then(b.download_count.unwrap_or(0).cmp(&a.download_count.unwrap_or(0))));
                            State::Results(v)
                        }
                        Err(e) => {
                            if e.downcast_ref::<ApiError>().is_some_and(|a| a.status == 403) {
                                State::Failed(t("This account isn't allowed to manage subtitles. A server admin can allow it in the user's settings (Allow subtitle management).").into())
                            } else if c.subtitle_provider_count().await == Some(0) {
                                State::NoProvider
                            } else {
                                State::Failed(humanize(&e))
                            }
                        }
                    }
                })
                .await;
                r(st);
            });
        })
    };
    {
        let (results, d2, client, item_id, source_id, downloading, on_downloaded, render2) = (results.clone(), d.clone(), client.clone(), item_id.clone(), source_id.clone(), downloading.clone(), on_downloaded.clone(), render.clone());
        let r: Rc<dyn Fn(State)> = Rc::new(move |st: State| {
            while let Some(c) = results.first_child() {
                results.remove(&c);
            }
            let message = |title: &str, body: &str| {
                let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
                b.set_margin_top(20);
                b.set_margin_start(12);
                b.set_margin_end(12);
                b.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["heading"]).build());
                b.append(&widgets::text(body, &["dim-label"]));
                b
            };
            match st {
                State::Loading => results.append(&widgets::loading()),
                State::NoProvider => results.append(&message(t("No subtitle provider on the server"), t("Your Jellyfin server has no subtitle plugin. A server admin can install one (for example OpenSubtitles) in the Jellyfin dashboard under Plugins, then sign in to it in the plugin's settings."))),
                State::Failed(m) => results.append(&message(t("Couldn't search for subtitles"), &m)),
                State::Results(list) if list.is_empty() => results.append(&message(t("No subtitles found"), t("The subtitle providers on your server found nothing in this language. Try another language. If no search ever finds anything, the server may not have a subtitle plugin such as OpenSubtitles installed."))),
                State::Results(list) => {
                    let lb = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).margin_top(10).build();
                    for sub in list {
                        let details: Vec<String> = [
                            sub.provider_name.clone(),
                            sub.format.as_ref().map(|f| f.to_uppercase()),
                            sub.community_rating.filter(|r| *r > 0.0).map(|r| f("★ {a0}", &[("a0", &crate::ui::fmt::decimal(&format!("{r:.1}")))])),
                            sub.download_count.filter(|c| *c > 0).map(|c| f("{a0} downloads", &[("a0", &c)])),
                        ]
                        .into_iter()
                        .flatten()
                        .collect();
                        let mut tags = vec![];
                        if sub.is_hash_match == Some(true) {
                            tags.push(t("Exact match"));
                        }
                        if sub.hearing_impaired == Some(true) {
                            tags.push(t("Hearing impaired"));
                        }
                        if sub.forced == Some(true) {
                            tags.push(t("Forced"));
                        }
                        if sub.machine_translated == Some(true) || sub.ai_translated == Some(true) {
                            tags.push(t("Machine translated"));
                        }
                        let mut lines = details.join(" · ");
                        if !tags.is_empty() {
                            lines.push_str(&format!("\n{}", tags.join(" · ").to_uppercase()));
                        }
                        let row = widgets::row(sub.name.as_deref().or(sub.comment.as_deref()).unwrap_or(t("Unknown")), Some(&lines), None);
                        let icon = gtk::Button::builder().icon_name("folder-download-symbolic").tooltip_text(t("Download")).css_classes(["flat"]).valign(gtk::Align::Center).build();
                        row.add_suffix(&icon);
                        row.set_activatable_widget(Some(&icon));
                        let (d3, client, item_id, source_id, downloading, on_downloaded, render3) = (d2.clone(), client.clone(), item_id.clone(), source_id.clone(), downloading.clone(), on_downloaded.clone(), render2.clone());
                        let id = sub.id.clone().unwrap_or_default();
                        icon.connect_clicked(move |b| {
                            if downloading.replace(true) {
                                return;
                            }
                            let sp = adw::Spinner::new();
                            b.set_child(Some(&sp));
                            let (d3, client, item_id, source_id, downloading, on_downloaded, render3, id) = (d3.clone(), client.clone(), item_id.clone(), source_id.clone(), downloading.clone(), on_downloaded.clone(), render3.clone(), id.clone());
                            rt::spawn_local(async move {
                                let r = rt::run(async move { client.download_subtitle_and_find(&item_id, source_id.as_deref(), &id).await }).await;
                                downloading.set(false);
                                match r {
                                    Ok(stream) => {
                                        d3.close();
                                        on_downloaded(stream);
                                    }
                                    Err(e) => {
                                        let m = if e.downcast_ref::<ApiError>().is_some_and(|a| a.status == 403) {
                                            t("This account isn't allowed to manage subtitles. A server admin can allow it in the user's settings (Allow subtitle management).").to_string()
                                        } else {
                                            f("The download failed: {a0}", &[("a0", &humanize(&e))])
                                        };
                                        if let Some(r) = render3.borrow().clone() {
                                            r(State::Failed(m));
                                        }
                                    }
                                }
                            });
                        });
                        lb.append(&row);
                    }
                    results.append(&lb);
                }
            }
        });
        render.replace(Some(r));
        // The render closure holds itself (through `render`): let go when the sheet closes.
        let render = render.clone();
        crate::ui::release::on_close(&body, move || drop(render.take()));
    }
    {
        let (win, languages, language, lang_row, search, downloading) = (win.clone(), languages.clone(), language.clone(), lang_row.clone(), search.clone(), downloading.clone());
        lang_row.clone().connect_activated(move |_| {
            if languages.borrow().is_empty() || downloading.get() {
                return;
            }
            let (language, lang_row, search, langs) = (language.clone(), lang_row.clone(), search.clone(), languages.borrow().clone());
            let langs2 = langs.clone();
            let current = language.borrow().clone();
            widgets::choose(&win, t("Language"), None, langs, current, move |code| {
                lang_row.set_subtitle(&langs2.iter().find(|(c, _)| *c == code).map(|(_, n)| n.clone()).unwrap_or_default());
                language.replace(Some(code));
                search();
            });
        });
    }
    if let Some(r) = render.borrow().clone() {
        r(State::Loading);
    }
    {
        let (languages, language, lang_row, search) = (languages.clone(), language.clone(), lang_row.clone(), search.clone());
        rt::spawn_local(async move {
            let c = client.clone();
            let (cultures, pref) = rt::run(async move { (c.cultures().await.unwrap_or_default(), c.preferred_subtitle_language().await) }).await;
            let mut list: Vec<(String, String)> = cultures.iter().filter_map(|c| c.three_letter.as_ref().map(|code| (code.to_lowercase(), c.display_name.clone().or(c.name.clone()).unwrap_or(code.clone())))).collect();
            let mut seen_c = std::collections::HashSet::new();
            let mut seen_n = std::collections::HashSet::new();
            list.retain(|(c, n)| seen_c.insert(c.clone()) && seen_n.insert(n.clone()));
            list.sort_by(|a, b| a.1.cmp(&b.1));
            let start = start_language(&pref, &cultures);
            lang_row.set_subtitle(&list.iter().find(|(c, _)| *c == start).map(|(_, n)| n.clone()).unwrap_or(start.to_uppercase()));
            languages.replace(list);
            language.replace(Some(start));
            search();
        });
    }
    d.present(Some(win.widget()));
}
