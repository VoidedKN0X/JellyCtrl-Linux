// SPDX-License-Identifier: GPL-3.0-only
//! A watched or favourite change you just made, an item whose details were edited or that was deleted, so
//! every screen showing that item can update (UserDataEvents). Main thread only.

use std::cell::RefCell;
use std::rc::Rc;

use crate::api::models::{Item, UserItemData};

#[derive(Clone, Debug, Default)]
pub struct UserDataChange {
    pub item_id: String,
    pub played: Option<bool>,
    pub favorite: Option<bool>,
    /// The item as it is after its details were edited.
    pub now: Option<Box<Item>>,
    /// It was deleted from the server.
    pub gone: bool,
}

impl UserDataChange {
    /// `item` with this change applied, or unchanged if it's another item.
    pub fn apply(&self, item: &mut Item) {
        if !Item::same_id(&item.id, &self.item_id) {
            return;
        }
        if let Some(now) = &self.now {
            // (Its place in a playlist belongs to the list, not to the item.)
            let entry = item.playlist_item_id.take();
            *item = Item { playlist_item_id: entry, ..(**now).clone() };
        }
        let ud = item.user_data.get_or_insert_with(UserItemData::default);
        if let Some(p) = self.played {
            ud.played = p;
            if p {
                ud.playback_position_ticks = 0;
                ud.played_percentage = None;
                if ud.unplayed_item_count.is_some() {
                    ud.unplayed_item_count = Some(0);
                }
            } else {
                ud.unplayed_item_count = None;
            }
        }
        if let Some(f) = self.favorite {
            ud.is_favorite = f;
        }
    }
}

type Watcher = (gtk::glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn(&UserDataChange)>);

thread_local! {
    static WATCHERS: RefCell<Vec<Watcher>> = const { RefCell::new(Vec::new()) };
}

/// Calls `f` after every change while `owner` is alive.
pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn(&UserDataChange) + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    // The owner keeps `f` (it goes with the owner's screen, release.rs); the list only a weak reference.
    let f: Rc<dyn Fn(&UserDataChange)> = Rc::new(f);
    let f = crate::ui::release::tie(owner, f);
    WATCHERS.with(|w| w.borrow_mut().push((weak, f)));
}

pub fn emit(item_id: &str, played: Option<bool>, favorite: Option<bool>) {
    tell(&UserDataChange { item_id: item_id.to_string(), played, favorite, ..Default::default() });
}

/// After the details of an item were edited: the pages that show it get it as it is now, once the server has answered.
pub fn edited(item_id: &str) {
    let id = item_id.to_string();
    crate::rt::spawn_local(async move {
        let i2 = id.clone();
        let now = crate::rt::run(async move { crate::data::accounts::require()?.item(&i2).await }).await.ok().map(Box::new);
        tell(&UserDataChange { item_id: id, now, ..Default::default() });
    });
}

pub fn deleted(item_id: &str) {
    tell(&UserDataChange { item_id: item_id.to_string(), gone: true, ..Default::default() });
}

fn tell(c: &UserDataChange) {
    let list: Vec<_> = WATCHERS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
        w.iter().filter_map(|(_, f)| f.upgrade()).collect()
    });
    for f in list {
        f(c);
    }
}
