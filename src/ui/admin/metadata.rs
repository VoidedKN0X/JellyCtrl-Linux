// SPDX-License-Identifier: GPL-3.0-only
//! Edit metadata (EditMetadataScreen in AdminMiscScreens.kt): title, sort title, overview, year,
//! date, rating, scores, genres, tags and studios. The item's full JSON goes back to the server
//! with only these changed, so every other field is kept.

use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};

use super::{client, humanize_key, loader, mark_number, numbers_right, page, run};
use crate::api::admin::{merged, saving};
use crate::i18n::{f, t};
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

pub const KEYS: [&str; 12] = ["Name", "OriginalTitle", "SortName", "Overview", "ProductionYear", "PremiereDate", "OfficialRating", "CommunityRating", "CriticRating", "Genres", "Tags", "Studios"];
const NUMBERS: [&str; 3] = ["ProductionYear", "CommunityRating", "CriticRating"];
const LISTS: [&str; 3] = ["Genres", "Tags", "Studios"];

/// The text shown for each field.
pub fn field_texts(raw: &Value) -> HashMap<String, String> {
    KEYS.iter()
        .map(|k| {
            let s = match raw.get(*k) {
                Some(Value::Array(a)) => a.iter().map(|e| e.get("Name").and_then(|n| n.as_str()).map(str::to_string).or_else(|| e.as_str().map(str::to_string)).unwrap_or_default()).collect::<Vec<_>>().join(", "),
                Some(Value::String(s)) => s.clone(),
                Some(Value::Null) | None => String::new(),
                Some(v) => v.to_string(),
            };
            (k.to_string(), s)
        })
        .collect()
}

fn list(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect()
}

fn opt(s: &str) -> Value {
    if s.trim().is_empty() { Value::Null } else { json!(s) }
}

/// The number typed for `k`: null for an empty field, None when the text is no number ("8,5" is one).
fn number(k: &str, s: &str) -> Option<Value> {
    let s = s.trim();
    if s.is_empty() {
        return Some(Value::Null);
    }
    if k == "ProductionYear" {
        return s.parse::<i64>().ok().map(|y| json!(y));
    }
    s.replace(',', ".").parse::<f64>().ok().filter(|x| x.is_finite()).map(|x| json!(x))
}

/// `raw` with the edited fields set (withValues): blanks become null, numbers parsed, lists split.
pub fn updated_item(raw: &Value, f: &HashMap<String, String>) -> Value {
    let get = |k: &str| f.get(k).cloned().unwrap_or_default();
    let mut out = raw.clone();
    if !out.is_object() {
        out = json!({});
    }
    let m = out.as_object_mut().unwrap();
    m.insert("Name".into(), json!(get("Name")));
    m.insert("OriginalTitle".into(), opt(&get("OriginalTitle")));
    m.insert("SortName".into(), opt(&get("SortName")));
    m.insert("Overview".into(), json!(get("Overview")));
    m.insert("PremiereDate".into(), opt(&get("PremiereDate")));
    m.insert("OfficialRating".into(), opt(&get("OfficialRating")));
    for k in NUMBERS {
        // (No number: the item keeps what it had. The page doesn't save then.)
        if let Some(v) = number(k, &get(k)) {
            m.insert(k.into(), v);
        }
    }
    m.insert("Genres".into(), json!(list(&get("Genres"))));
    m.insert("Tags".into(), json!(list(&get("Tags"))));
    m.insert("Studios".into(), Value::Array(list(&get("Studios")).into_iter().map(|s| json!({"Name": s})).collect()));
    out
}

/// Edit an item's metadata (admins).
pub fn edit_metadata(win: &Window, id: &str) {
    let id = id.to_string();
    let w = win.clone();
    let id2 = id.clone();
    let (stack, _) = loader(
        move || {
            let id = id2.clone();
            async move { client()?.item_raw(&id).await }
        },
        move |raw, _| form(&w, &id, raw),
    );
    let (pg, _) = page(t("Edit metadata"), &stack, false);
    win.push(&pg);
}

pub(super) fn form(win: &Window, id: &str, raw: Value) -> gtk::Widget {
    let texts = field_texts(&raw);
    let body = widgets::column();
    let g = Group::new(None);
    let mut entries: Vec<(String, adw::EntryRow)> = vec![];
    let overview = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).top_margin(10).bottom_margin(10).left_margin(12).right_margin(12).css_classes(["metadata-overview"]).build();
    overview.buffer().set_text(texts.get("Overview").map(String::as_str).unwrap_or(""));
    for k in KEYS {
        if k == "Overview" {
            continue;
        }
        let title = if LISTS.contains(&k) { f("{a0} (comma separated)", &[("a0", &humanize_key(k))]) } else { humanize_key(k) };
        let e = adw::EntryRow::builder().title(glib::markup_escape_text(&title)).text(texts.get(k).map(String::as_str).unwrap_or("")).build();
        crate::ui::hint::fits(&e);
        super::name_room(&g, &e);
        if NUMBERS.contains(&k) {
            e.set_input_purpose(if k == "ProductionYear" { gtk::InputPurpose::Digits } else { gtk::InputPurpose::Number });
            e.connect_changed(move |e| mark_number(e, number(k, &e.text()).is_some()));
        }
        g.add(&e);
        entries.push((k.to_string(), e));
        if k == "SortName" {
            // The overview follows the titles, as on Android.
            let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
            row.set_margin_top(8);
            row.set_margin_bottom(8);
            row.append(&gtk::Label::builder().label(humanize_key("Overview")).xalign(0.0).margin_start(12).css_classes(["caption", "dim-label"]).build());
            overview.set_size_request(-1, 120);
            widgets::follows_width(&overview);
            widgets::follows_cursor(&overview);
            row.append(&overview);
            g.add(&row);
        }
    }
    body.append(&g.root);
    let save = widgets::cta(t("Save"), None, |_| {});
    save.set_margin_start(16);
    save.set_margin_end(16);
    save.set_margin_top(18);
    body.append(&save);
    let entries = Rc::new(entries);
    let (w, id, me) = (win.clone(), id.to_string(), body.downgrade());
    save.connect_clicked(move |_| {
        if !me.upgrade().is_some_and(|b| numbers_right(&w, &b)) {
            return;
        }
        let mut fields: HashMap<String, String> = entries.iter().map(|(k, e)| (k.clone(), e.text().to_string())).collect();
        let b = overview.buffer();
        fields.insert("Overview".into(), b.text(&b.start_iter(), &b.end_iter(), false).to_string());
        let (shown, edited) = (updated_item(&raw, &field_texts(&raw)), updated_item(&raw, &fields));
        let complete = raw.is_object();
        let Ok(c) = client() else { return };
        let (id, w2, me) = (id.clone(), w.clone(), me.clone());
        let save = async move {
            let _turn = saving().await;
            // Only what was changed here goes into the item as it is now.
            let now = if complete { c.item_raw(&id).await? } else { Value::Null };
            c.update_item(&id, &merged(&shown, &edited, &now)?).await
        };
        run(&w, save, Some(t("Saved")), move || {
            // Close the editor if it's still on screen.
            if me.upgrade().is_some_and(|b| b.is_mapped()) {
                w2.pop();
            }
        });
    });
    body.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_keep_other_fields() {
        let raw = json!({
            "Id": "abc", "Name": "Old", "SortName": "old", "ProductionYear": 1999, "CommunityRating": 7.5,
            "Genres": ["Drama"], "Studios": [{"Name": "A", "Id": "1"}], "ProviderIds": {"Tmdb": "603"}, "LockedFields": ["Name"]
        });
        let texts = field_texts(&raw);
        assert_eq!(texts["Studios"], "A");
        assert_eq!(texts["ProductionYear"], "1999");
        assert_eq!(texts["OriginalTitle"], "");
        let mut f = texts.clone();
        f.insert("Name".into(), "New".into());
        f.insert("SortName".into(), "".into());
        f.insert("Genres".into(), "Drama, Thriller,".into());
        f.insert("Studios".into(), "A, B".into());
        f.insert("CommunityRating".into(), "8".into());
        let u = updated_item(&raw, &f);
        assert_eq!(u["Name"], json!("New"));
        assert_eq!(u["SortName"], Value::Null);
        assert_eq!(u["Genres"], json!(["Drama", "Thriller"]));
        assert_eq!(u["Studios"], json!([{"Name": "A"}, {"Name": "B"}]));
        assert_eq!(u["CommunityRating"], json!(8.0));
        assert_eq!(u["ProductionYear"], json!(1999));
        assert_eq!(u["ProviderIds"], json!({"Tmdb": "603"}));
        assert_eq!(u["LockedFields"], json!(["Name"]));
        assert_eq!(u["Id"], json!("abc"));
        // A comma is a decimal point, an emptied field is emptied, text that is no number changes nothing.
        for (k, typed, saved) in [
            ("CommunityRating", "8,5", json!(8.5)),
            ("CommunityRating", "8.5", json!(8.5)),
            ("CommunityRating", " ", Value::Null),
            ("CommunityRating", "8,5x", json!(7.5)),
            ("ProductionYear", "2001", json!(2001)),
            ("ProductionYear", "", Value::Null),
            ("ProductionYear", "199a", json!(1999)),
            ("ProductionYear", "19,99", json!(1999)),
        ] {
            let mut f = texts.clone();
            f.insert(k.into(), typed.into());
            assert_eq!(updated_item(&raw, &f)[k], saved, "{k}: {typed}");
        }
    }
}
