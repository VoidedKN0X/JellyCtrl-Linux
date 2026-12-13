// SPDX-License-Identifier: GPL-3.0-only
//! Whether the phone is online, and on mobile data, from NetworkManager over D-Bus (the stand-in
//! for Android's ConnectivityManager). Works from any thread.

use gtk::gio;
use gtk::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    Offline,
    /// Mobile data, or a connection NetworkManager says is metered.
    Metered,
    /// Wi-Fi or cable.
    Unmetered,
}

/// The network state now. Without NetworkManager: assumed online and unmetered.
pub fn state() -> Net {
    let Ok(p) = gio::DBusProxy::for_bus_sync(
        gio::BusType::System,
        gio::DBusProxyFlags::DO_NOT_CONNECT_SIGNALS,
        None,
        "org.freedesktop.NetworkManager",
        "/org/freedesktop/NetworkManager",
        "org.freedesktop.NetworkManager",
        gio::Cancellable::NONE,
    ) else {
        return Net::Unmetered;
    };
    let u32_prop = |n: &str| p.cached_property(n).and_then(|v| v.get::<u32>());
    let Some(nm_state) = u32_prop("State") else { return Net::Unmetered };
    // NM_STATE_CONNECTED_LOCAL = 50, _SITE = 60, _GLOBAL = 70
    if nm_state < 50 {
        return Net::Offline;
    }
    let kind = p.cached_property("PrimaryConnectionType").and_then(|v| v.get::<String>()).unwrap_or_default();
    // NMMetered: 1 yes, 2 no, 3 guess yes, 4 guess no
    match u32_prop("Metered").unwrap_or(0) {
        1 | 3 => Net::Metered,
        2 | 4 => Net::Unmetered,
        _ if kind == "gsm" || kind == "cdma" || kind == "bluetooth" => Net::Metered,
        _ => Net::Unmetered,
    }
}

/// On mobile data (or a metered connection): the quality limit for mobile data applies.
pub fn on_mobile_data() -> bool {
    state() == Net::Metered
}
