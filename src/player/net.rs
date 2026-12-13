// SPDX-License-Identifier: GPL-3.0-only
//! Online and mobile-data checks (AppContainer.isOnline / isOnCellular), through GIO's network
//! monitor and NetworkManager's primary connection type over D-Bus.

use gtk::gio;
use gtk::prelude::*;

pub fn is_online() -> bool {
    gio::NetworkMonitor::default().is_network_available()
}

/// On mobile data (the primary connection is a modem).
pub fn is_on_cellular() -> bool {
    let Ok(p) = gio::DBusProxy::for_bus_sync(gio::BusType::System, gio::DBusProxyFlags::DO_NOT_AUTO_START, None, "org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager", "org.freedesktop.NetworkManager", gio::Cancellable::NONE) else {
        return false;
    };
    p.cached_property("PrimaryConnectionType").and_then(|v| v.str().map(str::to_string)).is_some_and(|t| t == "gsm" || t == "cdma")
}
