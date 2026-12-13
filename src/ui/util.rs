// SPDX-License-Identifier: GPL-3.0-only
//! Errors in plain words, the same everywhere (friendlyMessage in Loaders.kt). Never shows a token
//! or password: everything goes through `redact`.

use crate::api::{ApiError, redact};
use crate::i18n::{f, t};

/// The app is locked, so the sign-in can't be read.
#[derive(Debug)]
pub struct Locked;
impl std::fmt::Display for Locked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(t("Unlock JellyCtrl first"))
    }
}
impl std::error::Error for Locked {}

/// An error whose text is already meant for people (shown as is).
#[derive(Debug)]
pub struct Message(pub String);
impl std::fmt::Display for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Message {}

/// `Err(Message(text))`.
pub fn fail<T>(text: impl Into<String>) -> anyhow::Result<T> {
    Err(Message(text.into()).into())
}

/// The failure `err` in plain words.
pub fn humanize(err: &anyhow::Error) -> String {
    redact(&raw(err))
}

fn raw(err: &anyhow::Error) -> String {
    if let Some(a) = err.downcast_ref::<ApiError>() {
        return if a.message.is_empty() { t("Server error").into() } else { a.message.clone() };
    }
    if err.downcast_ref::<Locked>().is_some() || err.downcast_ref::<Message>().is_some() {
        return err.to_string();
    }
    for cause in err.chain() {
        if let Some(r) = cause.downcast_ref::<reqwest::Error>() {
            let text = format!("{r:?}").to_lowercase();
            if text.contains("dns") || text.contains("failed to lookup") || text.contains("name or service") {
                return t("Can't reach the server - check the address and your connection").into();
            }
            if text.contains("connection refused") {
                return t("Connection refused - is the server running?").into();
            }
            if r.is_timeout() {
                return t("The server took too long to respond").into();
            }
            if text.contains("certificate") || text.contains("tls") || text.contains("handshake") {
                return f("Secure connection failed: {a0}", &[("a0", &t("certificate problem"))]);
            }
            if r.is_connect() || r.is_request() {
                return t("Can't reach the server - check the address and your connection").into();
            }
            if r.is_decode() {
                return t("Server error").into();
            }
            return t("Network error").into();
        }
        if cause.downcast_ref::<serde_json::Error>().is_some() {
            return t("Server error").into();
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return if io.kind() == std::io::ErrorKind::TimedOut { t("The server took too long to respond").into() } else { t("Network error").into() };
        }
    }
    let s = err.to_string();
    if s.is_empty() { t("Something went wrong").into() } else { s }
}

/// The error was a TLS / certificate problem (never fall back to plain HTTP after one).
pub fn is_tls_problem(err: &anyhow::Error) -> bool {
    err.chain().any(|c| {
        let s = format!("{c:?}").to_lowercase();
        s.contains("certificate") || s.contains("invalidcertificate") || s.contains("tls") && s.contains("alert")
    })
}

/// The error was "couldn't connect" (not an HTTP answer, not an unknown name).
pub fn is_connect_problem(err: &anyhow::Error) -> bool {
    if err.downcast_ref::<ApiError>().is_some() {
        return false;
    }
    err.chain().any(|c| {
        c.downcast_ref::<reqwest::Error>().is_some_and(|r| {
            let s = format!("{r:?}").to_lowercase();
            (r.is_connect() || r.is_timeout()) && !s.contains("dns") && !s.contains("failed to lookup")
        })
    })
}

/// Unauthorized: the server no longer accepts the sign-in.
pub fn is_unauthorized(err: &anyhow::Error) -> bool {
    err.downcast_ref::<ApiError>().is_some_and(|a| a.status == 401)
}
