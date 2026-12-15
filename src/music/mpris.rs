// SPDX-License-Identifier: GPL-3.0-only
//! MPRIS 2 on the session bus (org.mpris.MediaPlayer2.jellyctrl): the Linux stand-in for Android's
//! media notification. Phosh shows the player on its lock screen and in quick settings, and
//! Bluetooth headsets' buttons reach it through the same interface. Only there while music is loaded.

use std::cell::RefCell;

use gtk::gio;
use gtk::glib;
use gtk::glib::prelude::*;
use gtk::prelude::TextureExt;

use super::{Repeat, State};

const PATH: &str = "/org/mpris/MediaPlayer2";
fn name() -> &'static str {
    #[cfg(feature = "testhooks")]
    if crate::test_mode() {
        return "org.mpris.MediaPlayer2.jellyctrl.test";
    }
    "org.mpris.MediaPlayer2.jellyctrl"
}

const XML: &str = r#"<node>
 <interface name="org.mpris.MediaPlayer2">
  <method name="Raise"/>
  <method name="Quit"/>
  <property name="CanQuit" type="b" access="read"/>
  <property name="CanRaise" type="b" access="read"/>
  <property name="HasTrackList" type="b" access="read"/>
  <property name="Identity" type="s" access="read"/>
  <property name="DesktopEntry" type="s" access="read"/>
  <property name="SupportedUriSchemes" type="as" access="read"/>
  <property name="SupportedMimeTypes" type="as" access="read"/>
 </interface>
 <interface name="org.mpris.MediaPlayer2.Player">
  <method name="Next"/>
  <method name="Previous"/>
  <method name="Pause"/>
  <method name="PlayPause"/>
  <method name="Stop"/>
  <method name="Play"/>
  <method name="Seek"><arg direction="in" name="Offset" type="x"/></method>
  <method name="SetPosition"><arg direction="in" name="TrackId" type="o"/><arg direction="in" name="Position" type="x"/></method>
  <method name="OpenUri"><arg direction="in" name="Uri" type="s"/></method>
  <signal name="Seeked"><arg name="Position" type="x"/></signal>
  <property name="PlaybackStatus" type="s" access="read"/>
  <property name="LoopStatus" type="s" access="readwrite"/>
  <property name="Rate" type="d" access="readwrite"/>
  <property name="Shuffle" type="b" access="readwrite"/>
  <property name="Metadata" type="a{sv}" access="read"/>
  <property name="Volume" type="d" access="readwrite"/>
  <property name="Position" type="x" access="read"/>
  <property name="MinimumRate" type="d" access="read"/>
  <property name="MaximumRate" type="d" access="read"/>
  <property name="CanGoNext" type="b" access="read"/>
  <property name="CanGoPrevious" type="b" access="read"/>
  <property name="CanPlay" type="b" access="read"/>
  <property name="CanPause" type="b" access="read"/>
  <property name="CanSeek" type="b" access="read"/>
  <property name="CanControl" type="b" access="read"/>
 </interface>
</node>"#;

#[derive(Default)]
struct Bus {
    owner: Option<gio::OwnerId>,
    conn: Option<gio::DBusConnection>,
    regs: Vec<gio::RegistrationId>,
    /// What was last announced: status, track, shuffle, loop, volume, art.
    last: Option<(String, String, bool, String, i32, Option<String>)>,
    /// Artwork saved for the lock screen (item id → file URI).
    art: Option<(String, String)>,
}

thread_local! {
    static BUS: RefCell<Bus> = RefCell::new(Bus::default());
}

fn status(s: &State) -> &'static str {
    if !s.has_media() {
        "Stopped"
    } else if s.playing {
        "Playing"
    } else {
        "Paused"
    }
}

fn loop_status(r: Repeat) -> &'static str {
    match r {
        Repeat::Off => "None",
        Repeat::All => "Playlist",
        Repeat::One => "Track",
    }
}

fn track_path(id: &str) -> glib::variant::ObjectPath {
    let clean: String = id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let p = if clean.is_empty() { "/org/mpris/MediaPlayer2/TrackList/NoTrack".to_string() } else { format!("/com/vknxworks/JellyCtrl/track/t{clean}") };
    glib::variant::ObjectPath::try_from(p).unwrap_or_else(|_| glib::variant::ObjectPath::try_from("/org/mpris/MediaPlayer2/TrackList/NoTrack".to_string()).unwrap())
}

fn metadata(s: &State) -> glib::Variant {
    let d = glib::VariantDict::new(None);
    if let Some(id) = &s.item_id {
        d.insert_value("mpris:trackid", &track_path(id).to_variant());
        d.insert_value("mpris:length", &(s.duration_ms * 1000).to_variant());
        d.insert_value("xesam:title", &s.title.clone().unwrap_or_default().to_variant());
        if let Some(a) = &s.artist {
            d.insert_value("xesam:artist", &vec![a.clone()].to_variant());
        }
        if let Some(a) = &s.album {
            d.insert_value("xesam:album", &a.to_variant());
        }
        let art = BUS.with(|b| b.borrow().art.as_ref().filter(|(i, _)| i == id).map(|(_, u)| u.clone()));
        if let Some(u) = art {
            d.insert_value("mpris:artUrl", &u.to_variant());
        }
    }
    d.end()
}

fn property(iface: &str, name: &str) -> glib::Variant {
    let s = super::state();
    match (iface, name) {
        (_, "CanQuit") => false.to_variant(),
        (_, "CanRaise") => true.to_variant(),
        (_, "HasTrackList") => false.to_variant(),
        (_, "Identity") => "JellyCtrl".to_variant(),
        (_, "DesktopEntry") => "com.vknxworks.JellyCtrl".to_variant(),
        (_, "SupportedUriSchemes") | (_, "SupportedMimeTypes") => Vec::<String>::new().to_variant(),
        (_, "PlaybackStatus") => status(&s).to_variant(),
        (_, "LoopStatus") => loop_status(s.repeat).to_variant(),
        (_, "Rate") | (_, "MinimumRate") | (_, "MaximumRate") => 1.0f64.to_variant(),
        (_, "Shuffle") => s.shuffle.to_variant(),
        (_, "Metadata") => metadata(&s),
        (_, "Volume") => (if s.muted { 0.0 } else { s.volume as f64 / 100.0 }).to_variant(),
        (_, "Position") => (s.position_ms * 1000).to_variant(),
        (_, "CanGoNext") => (s.index + 1 < s.queue.len() || s.repeat != Repeat::Off).to_variant(),
        (_, "CanGoPrevious") | (_, "CanPlay") | (_, "CanPause") | (_, "CanSeek") | (_, "CanControl") => s.has_media().to_variant(),
        _ => false.to_variant(),
    }
}

fn method(name: &str, params: &glib::Variant) {
    match name {
        "Raise" => {
            if let Some(w) = crate::ui::window::Window::current() {
                w.present();
                super::open_now_playing(&w);
            }
        }
        "Next" => super::next(),
        "Previous" => super::previous(),
        "Pause" => super::set_playing(false),
        "Play" => super::set_playing(true),
        "PlayPause" => super::toggle(),
        "Stop" => super::stop(),
        "Seek" => {
            if let Some((off,)) = params.get::<(i64,)>() {
                super::seek_to(super::position_ms() + off / 1000);
            }
        }
        "SetPosition" => {
            if let Some((_, pos)) = params.get::<(glib::variant::ObjectPath, i64)>() {
                super::seek_to(pos / 1000);
            }
        }
        _ => {}
    }
}

fn set(name: &str, value: &glib::Variant) -> bool {
    match name {
        "LoopStatus" => {
            let r = match value.str() {
                Some("Track") => Repeat::One,
                Some("Playlist") => Repeat::All,
                _ => Repeat::Off,
            };
            super::set_repeat(r);
        }
        "Shuffle" => super::set_shuffle(value.get::<bool>().unwrap_or(false)),
        "Volume" => {
            let v = value.get::<f64>().unwrap_or(1.0);
            super::set_volume((v * 100.0).round() as i32);
        }
        _ => {}
    }
    true
}

fn register(conn: &gio::DBusConnection) {
    let Ok(node) = gio::DBusNodeInfo::for_xml(XML) else { return };
    let mut regs = vec![];
    for iface in ["org.mpris.MediaPlayer2", "org.mpris.MediaPlayer2.Player"] {
        let Some(info) = node.lookup_interface(iface) else { continue };
        let r = conn
            .register_object(PATH, &info)
            .method_call(|_, _, _, _, method_name, params, inv| {
                // Answer first: a method may close windows or stop the bus name.
                inv.return_value(None);
                let (m, p) = (method_name.to_string(), params.clone());
                glib::idle_add_local_once(move || method(&m, &p));
            })
            .property(|_, _, _, iface, name| property(iface, name))
            .set_property(|_, _, _, _, name, value| {
                let (n, v) = (name.to_string(), value.clone());
                glib::idle_add_local_once(move || {
                    set(&n, &v);
                });
                true
            })
            .build();
        if let Ok(id) = r {
            regs.push(id);
        }
    }
    BUS.with(|b| {
        let mut b = b.borrow_mut();
        b.conn = Some(conn.clone());
        b.regs = regs;
        b.last = None;
    });
}

/// Puts the player on the bus (when music starts).
pub fn start() {
    if BUS.with(|b| b.borrow().owner.is_some()) {
        return;
    }
    let id = gio::bus_own_name(
        gio::BusType::Session,
        name(),
        gio::BusNameOwnerFlags::NONE,
        |conn, _| register(&conn),
        |_, _| update(&super::state()),
        |_, _| {},
    );
    BUS.with(|b| b.borrow_mut().owner = Some(id));
}

/// Takes the player off the bus (music stopped).
pub fn stop() {
    let (owner, conn, regs) = BUS.with(|b| {
        let mut b = b.borrow_mut();
        b.last = None;
        b.art = None;
        (b.owner.take(), b.conn.take(), std::mem::take(&mut b.regs))
    });
    if let Some(c) = conn {
        for r in regs {
            let _ = c.unregister_object(r);
        }
    }
    if let Some(o) = owner {
        gio::bus_unown_name(o);
    }
}

/// Saves the song's artwork as a file for the lock screen (MPRIS wants a file:// address; the
/// server's address would need the sign-in).
fn fetch_art(id: String, url: String) {
    crate::rt::spawn_local(async move {
        let Some(tex) = crate::ui::images::texture(url).await else { return };
        let dir = glib::user_cache_dir().join("jellyctrl").join("mpris");
        let _ = std::fs::create_dir_all(&dir);
        // One picture at a time: the previous song's goes.
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
        let name: String = id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let file = dir.join(format!("{name}.png"));
        if tex.save_to_png(&file).is_err() {
            return;
        }
        let uri = glib::filename_to_uri(&file, None).map(|u| u.to_string()).unwrap_or_default();
        BUS.with(|b| b.borrow_mut().art = Some((id, uri)));
        BUS.with(|b| b.borrow_mut().last = None);
        update(&super::state());
    });
}

/// Announces what changed (PropertiesChanged).
pub fn update(s: &State) {
    let Some(conn) = BUS.with(|b| b.borrow().conn.clone()) else { return };
    if let (Some(id), Some(url)) = (&s.item_id, &s.art) {
        let have = BUS.with(|b| b.borrow().art.as_ref().is_some_and(|(i, _)| i == id));
        if !have {
            BUS.with(|b| b.borrow_mut().art = Some((id.clone(), String::new())));
            fetch_art(id.clone(), url.clone());
        }
    }
    let art = BUS.with(|b| b.borrow().art.as_ref().map(|(_, u)| u.clone()));
    let now = (status(s).to_string(), s.item_id.clone().unwrap_or_default(), s.shuffle, loop_status(s.repeat).to_string(), if s.muted { 0 } else { s.volume }, art);
    let last = BUS.with(|b| b.borrow().last.clone());
    if last.as_ref() == Some(&now) {
        return;
    }
    let changed = glib::VariantDict::new(None);
    let l = last.unwrap_or_default();
    if l.0 != now.0 {
        changed.insert_value("PlaybackStatus", &now.0.to_variant());
    }
    if l.1 != now.1 || l.5 != now.5 {
        changed.insert_value("Metadata", &metadata(s));
        changed.insert_value("CanGoNext", &(s.index + 1 < s.queue.len() || s.repeat != Repeat::Off).to_variant());
        changed.insert_value("CanGoPrevious", &s.has_media().to_variant());
    }
    if l.2 != now.2 {
        changed.insert_value("Shuffle", &now.2.to_variant());
    }
    if l.3 != now.3 {
        changed.insert_value("LoopStatus", &now.3.to_variant());
    }
    if l.4 != now.4 {
        changed.insert_value("Volume", &(now.4 as f64 / 100.0).to_variant());
    }
    BUS.with(|b| b.borrow_mut().last = Some(now));
    let args = ("org.mpris.MediaPlayer2.Player", changed.end(), Vec::<String>::new()).to_variant();
    let _ = conn.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&args));
}

/// Tells MPRIS clients the position jumped.
pub fn seeked(ms: i64) {
    let Some(conn) = BUS.with(|b| b.borrow().conn.clone()) else { return };
    let _ = conn.emit_signal(None, PATH, "org.mpris.MediaPlayer2.Player", "Seeked", Some(&((ms * 1000),).to_variant()));
}
