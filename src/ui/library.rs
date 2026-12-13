// SPDX-License-Identifier: GPL-3.0-only
//! The Library tab and library screens (LibrariesScreen.kt, LibraryScreen.kt, ListScreen.kt).
//!
//! STUB: filled in by the browse work.

#[allow(unused_imports)]
use adw::prelude::*;

use crate::ui::window::Window;

/// A generic list of items: kind = genre | studio | resume | nextup | latest | person | tag | year (ListRoute).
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

pub fn libraries_tab(_win: &Window) -> gtk::Widget {
    gtk::Box::new(gtk::Orientation::Vertical, 0).upcast()
}

pub fn open_library(_win: &Window, _id: &str, _name: &str, _collection_type: Option<&str>) {}

pub fn open_list(_win: &Window, _spec: ListSpec) {}
