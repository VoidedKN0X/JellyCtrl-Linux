// SPDX-License-Identifier: GPL-3.0-only
//! Finds Jellyfin servers on the local network with Jellyfin's UDP broadcast on port 7359
//! (ServerDiscovery.kt). Only a short "who is JellyfinServer?" goes out, on your own network.

use std::time::{Duration, Instant};

use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct Discovered {
    pub address: String,
    pub id: String,
    pub name: String,
    pub endpoint_address: Option<String>,
}

pub async fn discover(timeout: Duration) -> Vec<Discovered> {
    let mut found: Vec<Discovered> = vec![];
    // A test instance never searches the network.
    if crate::test_mode() {
        tracing::debug!("test instance: no search on the network");
        return found;
    }
    let Ok(sock) = tokio::net::UdpSocket::bind("0.0.0.0:0").await else { return found };
    if sock.set_broadcast(true).is_err() {
        return found;
    }
    if sock.send_to(b"who is JellyfinServer?", "255.255.255.255:7359").await.is_err() {
        return found;
    }
    let deadline = Instant::now() + timeout;
    let mut buf = vec![0u8; 4096];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match tokio::time::timeout(left, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, _))) => {
                if let Ok(d) = serde_json::from_slice::<Discovered>(&buf[..n]) {
                    if !d.address.is_empty() && !found.iter().any(|f| (if f.id.is_empty() { &f.address } else { &f.id }) == (if d.id.is_empty() { &d.address } else { &d.id })) {
                        found.push(d);
                    }
                }
            }
            _ => break,
        }
    }
    found
}
