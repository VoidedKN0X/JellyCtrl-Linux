// SPDX-License-Identifier: GPL-3.0-only
//! A typed wrapper over the Jellyfin HTTP API for one server and (optionally) one signed-in user
//! (JellyfinClient.kt, ServerAuthInterceptor.kt). Endpoints live in the files next to this one.
//!
//! The access token always travels in the Authorization header, never in an address, and only to
//! the signed-in server. Nothing carrying a token or a password goes over plain HTTP unless you
//! chose that server's http:// address yourself.

pub mod library;
pub mod models;
pub mod playback;
pub mod admin;
pub mod livetv;
pub mod subtitles;

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::Result;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub const CLIENT_NAME: &str = "JellyCtrl";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// An HTTP error from the server, with a message for people.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ApiError {}

/// The shared HTTP client: 15 s to connect, 60 s to read; redirects stay on the same server
/// (a 307/308 would send a password body along).
pub fn http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .user_agent(format!("JellyCtrl/{VERSION} (Linux)"))
            .redirect(reqwest::redirect::Policy::custom(|a| {
                let same = a.previous().first().is_some_and(|p| {
                    p.scheme() == a.url().scheme() && p.host_str() == a.url().host_str() && p.port_or_known_default() == a.url().port_or_known_default()
                });
                // Never from https down to http; another site only for plain media (reqwest drops the
                // Authorization header there by itself).
                let downgrade = a.previous().first().is_some_and(|p| p.scheme() == "https") && a.url().scheme() == "http";
                if downgrade || a.previous().len() > 8 {
                    a.stop()
                } else if same {
                    a.follow()
                } else {
                    a.follow()
                }
            }))
            .build()
            .expect("http client")
    })
}

/// A client that never follows redirects: sign-in and password changes, so the password goes only
/// to the address it was meant for.
fn http_no_redirect() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .user_agent(format!("JellyCtrl/{VERSION} (Linux)"))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("http client")
    })
}

/// In front of the host in the error of a change that was sent on.
const MOVED: &str = "jellyctrl-moved:";

/// For everything that isn't a GET. After 301, 302 or 303 a change goes on as a GET, and its "200 OK" would only
/// say that the page is there: that is an error. 307 and 308 keep the change, but it never goes to another server.
fn http_changes() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .user_agent(format!("JellyCtrl/{VERSION} (Linux)"))
            .redirect(reqwest::redirect::Policy::custom(|a| {
                let same = a.previous().first().is_some_and(|p| origin_of(p) == origin_of(a.url()));
                if same && matches!(a.status().as_u16(), 307 | 308) && a.previous().len() <= 8 {
                    a.follow()
                } else {
                    let host = a.url().host_str().unwrap_or("").to_string();
                    a.error(format!("{MOVED}{host}"))
                }
            }))
            .build()
            .expect("http client")
    })
}

/// The host a change was sent on to, when that is why it failed.
fn moved_to(e: &reqwest::Error) -> Option<String> {
    let mut at: Option<&dyn std::error::Error> = Some(e);
    while let Some(x) = at {
        if let Some(host) = x.to_string().strip_prefix(MOVED) {
            return Some(host.to_string());
        }
        at = x.source();
    }
    None
}

/// Origins (scheme://host:port) you agreed to use over plain HTTP during this run.
static CLEARTEXT_APPROVED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

pub fn origin_of(u: &url::Url) -> String {
    format!("{}://{}:{}", u.scheme(), u.host_str().unwrap_or("").to_lowercase(), u.port_or_known_default().unwrap_or(0))
}

/// Lets the sign-in flow reach an http:// server once you confirmed the unencrypted connection.
pub fn approve_cleartext(server_url: &str) {
    if let Ok(u) = url::Url::parse(&normalize_base_url(server_url)) {
        CLEARTEXT_APPROVED.lock().unwrap().get_or_insert_with(HashSet::new).insert(origin_of(&u));
    }
}

/// Plain-HTTP requests with credentials only go to a server you chose to use without encryption:
/// a saved http:// account, or one approved in the sign-in flow.
pub fn cleartext_allowed(u: &url::Url) -> bool {
    if u.scheme() == "https" {
        return true;
    }
    let o = origin_of(u);
    if CLEARTEXT_APPROVED.lock().unwrap().as_ref().is_some_and(|s| s.contains(&o)) {
        return true;
    }
    crate::data::accounts::list().iter().any(|a| url::Url::parse(&a.server_url).map(|x| origin_of(&x) == o).unwrap_or(false))
}

/// "jellyfin.example.com" → "https://jellyfin.example.com"; a pasted web UI path (/web/…) is dropped.
pub fn normalize_base_url(input: &str) -> String {
    let mut s = input.trim().trim_end_matches('/').to_string();
    let lower = s.to_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        s = format!("https://{s}");
    }
    if let Some(i) = s.to_lowercase().find("/web") {
        if i > 8 {
            s.truncate(i);
        }
    }
    s.trim_end_matches('/').to_string()
}

/// Query parameters, in order. Empty and missing values are left out.
#[derive(Default, Clone)]
pub struct Q(pub Vec<(String, String)>);

impl Q {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn s(mut self, k: &str, v: impl std::fmt::Display) -> Self {
        self.0.push((k.into(), v.to_string()));
        self
    }
    pub fn opt<T: std::fmt::Display>(self, k: &str, v: Option<T>) -> Self {
        match v {
            Some(v) => self.s(k, v),
            None => self,
        }
    }
    /// A comma-separated list (left out when empty).
    pub fn list<T: AsRef<str>>(self, k: &str, v: &[T]) -> Self {
        if v.is_empty() {
            return self;
        }
        let j = v.iter().map(|x| x.as_ref()).collect::<Vec<_>>().join(",");
        self.s(k, j)
    }
}

/// One server, and the user signed in on it (when there is one).
#[derive(Clone, Debug)]
pub struct Client {
    pub base_url: String,
    pub token: Option<String>,
    pub user_id: Option<String>,
    pub device_id: String,
    pub device_name: String,
}

impl Client {
    pub fn new(base_url: &str, token: Option<String>, user_id: Option<String>, device_id: &str) -> Self {
        Self { base_url: normalize_base_url(base_url), token, user_id, device_id: device_id.into(), device_name: device_name() }
    }

    pub fn auth_header(&self) -> String {
        let mut s = format!(
            "MediaBrowser Client=\"{CLIENT_NAME}\", Device=\"{}\", DeviceId=\"{}\", Version=\"{VERSION}\"",
            self.device_name.replace('"', ""),
            self.device_id
        );
        if let Some(t) = self.token.as_deref().filter(|t| !t.is_empty()) {
            s.push_str(&format!(", Token=\"{t}\""));
        }
        s
    }

    pub fn user(&self) -> Result<&str> {
        self.user_id.as_deref().ok_or_else(|| anyhow::anyhow!("{}", crate::i18n::t("Not signed in")))
    }

    /// The full address of `path` with `q`.
    pub fn url(&self, path: &str, q: &Q) -> String {
        let mut u = url::Url::parse(&format!("{}/", self.base_url)).expect("base url");
        {
            let mut segs = u.path_segments_mut().expect("path");
            segs.pop_if_empty();
            for p in path.trim_matches('/').split('/').filter(|p| !p.is_empty()) {
                segs.push(p);
            }
        }
        if !q.0.is_empty() {
            let mut qp = u.query_pairs_mut();
            for (k, v) in &q.0 {
                qp.append_pair(k, v);
            }
        }
        u.to_string()
    }

    /// True when `u` points at this server (exact scheme, host and port, under its base path).
    pub fn owns_url(&self, u: &str) -> bool {
        let (Ok(u), Ok(b)) = (url::Url::parse(u), url::Url::parse(&self.base_url)) else { return false };
        if u.scheme() != b.scheme() || u.host_str().map(|h| h.to_lowercase()) != b.host_str().map(|h| h.to_lowercase()) || u.port_or_known_default() != b.port_or_known_default() {
            return false;
        }
        let bp = b.path().trim_end_matches('/');
        bp.is_empty() || u.path() == bp || u.path().starts_with(&format!("{bp}/"))
    }

    /// A server-given relative address (TranscodingUrl, DeliveryUrl) made absolute, with any token
    /// the server put in the query removed (the header carries it).
    pub fn absolute(&self, relative: &str) -> String {
        let lower = relative.to_lowercase();
        let full = if lower.starts_with("http://") || lower.starts_with("https://") {
            relative.to_string()
        } else {
            format!("{}{}{}", self.base_url, if relative.starts_with('/') { "" } else { "/" }, relative)
        };
        if !self.owns_url(&full) {
            return full;
        }
        let Ok(mut u) = url::Url::parse(&full) else { return full };
        let pairs: Vec<(String, String)> = u.query_pairs().filter(|(k, _)| !matches!(k.to_lowercase().as_str(), "api_key" | "apikey")).map(|(k, v)| (k.to_string(), v.to_string())).collect();
        if pairs.is_empty() {
            u.set_query(None);
        } else {
            u.query_pairs_mut().clear().extend_pairs(pairs);
        }
        u.to_string()
    }

    pub fn image_url(&self, item_id: &str, kind: &str, tag: Option<&str>, max_width: Option<i32>, index: Option<i32>) -> String {
        let path = match index {
            Some(i) => format!("Items/{item_id}/Images/{kind}/{i}"),
            None => format!("Items/{item_id}/Images/{kind}"),
        };
        self.url(&path, &Q::new().opt("tag", tag).opt("fillWidth", max_width).s("quality", 90))
    }

    pub fn user_image_url(&self, user_id: &str, tag: Option<&str>) -> String {
        self.url(&format!("Users/{user_id}/Images/Primary"), &Q::new().opt("tag", tag).s("fillWidth", 200))
    }

    /// Adds the Authorization header when `u` is on this server, and refuses to send credentials
    /// over plain HTTP to a server you didn't choose that for.
    pub fn authorize(&self, req: reqwest::RequestBuilder, u: &str, password: bool) -> Result<reqwest::RequestBuilder> {
        let mine = self.owns_url(u);
        let parsed = url::Url::parse(u)?;
        let carries = (mine && self.token.is_some()) || password;
        if carries && !cleartext_allowed(&parsed) {
            anyhow::bail!("{}", crate::i18n::f("Blocked an unencrypted connection to {a0}. Add the server again and accept the HTTP warning to use it.", &[("a0", &parsed.host_str().unwrap_or(""))]));
        }
        Ok(if mine { req.header("Authorization", self.auth_header()) } else { req })
    }

    async fn execute(&self, method: reqwest::Method, path: &str, q: &Q, body: Option<&Value>) -> Result<String> {
        let u = self.url(path, q);
        let password = is_password_path(path);
        let client = if password {
            http_no_redirect()
        } else if method == reqwest::Method::GET {
            http()
        } else {
            http_changes()
        };
        let mut req = client.request(method.clone(), &u).header("Accept", "application/json");
        req = self.authorize(req, &u, password)?;
        if let Some(b) = body {
            req = req.header("Content-Type", "application/json").body(serde_json::to_vec(b)?);
        } else if method == reqwest::Method::POST || method == reqwest::Method::PUT {
            req = req.header("Content-Length", "0");
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                return Err(match moved_to(&e) {
                    Some(host) => ApiError { status: 0, message: crate::i18n::f("The server sent this change on to another address ({host}), so it wasn't carried out. Check the server address in JellyCtrl.", &[("host", &host)]) }.into(),
                    None => e.into(),
                });
            }
        };
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            let message = match status {
                401 => crate::i18n::t("Unauthorized - sign in again").to_string(),
                403 => crate::i18n::t("Not allowed for this user").to_string(),
                404 => crate::i18n::t("Not found").to_string(),
                _ => {
                    // An HTML page (a proxy's or CDN's error page) says nothing readable.
                    let t = redact(text.chars().take(300).collect::<String>().trim());
                    if t.is_empty() || t.starts_with('<') { format!("HTTP {status}") } else { t }
                }
            };
            return Err(ApiError { status, message }.into());
        }
        Ok(text)
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str, q: &Q) -> Result<T> {
        let t = self.execute(reqwest::Method::GET, path, q, None).await?;
        Ok(serde_json::from_str(if t.trim().is_empty() { "null" } else { &t })?)
    }
    pub async fn get_text(&self, path: &str, q: &Q) -> Result<String> {
        self.execute(reqwest::Method::GET, path, q, None).await
    }
    pub async fn post<T: DeserializeOwned>(&self, path: &str, q: &Q, body: Option<&Value>) -> Result<T> {
        let t = self.execute(reqwest::Method::POST, path, q, body).await?;
        Ok(serde_json::from_str(if t.trim().is_empty() { "null" } else { &t })?)
    }
    pub async fn post_unit(&self, path: &str, q: &Q, body: Option<&Value>) -> Result<()> {
        self.execute(reqwest::Method::POST, path, q, body).await.map(|_| ())
    }
    pub async fn delete_unit(&self, path: &str, q: &Q) -> Result<()> {
        self.execute(reqwest::Method::DELETE, path, q, None).await.map(|_| ())
    }

    /// The bytes at `url` (images, subtitles, trickplay tiles), authenticated when it's on this server.
    pub async fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let req = self.authorize(http().get(url), url, false)?;
        let resp = req.send().await?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(ApiError { status, message: format!("HTTP {status}") }.into());
        }
        Ok(resp.bytes().await?.to_vec())
    }
}

fn is_password_path(path: &str) -> bool {
    let p = path.to_lowercase();
    ["users/authenticatebyname", "users/authenticatewithquickconnect", "users/password", "users/new"].iter().any(|x| p.trim_matches('/').ends_with(x))
}

/// This computer's name for the server's device list ("Fairphone 6" on the phone).
pub fn device_name() -> String {
    static N: OnceLock<String> = OnceLock::new();
    N.get_or_init(|| {
        for f in ["/sys/firmware/devicetree/base/model", "/sys/devices/virtual/dmi/id/product_name"] {
            if let Ok(s) = std::fs::read_to_string(f) {
                let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
                if !s.is_empty() {
                    return s;
                }
            }
        }
        gtk::glib::host_name().to_string()
    })
    .clone()
}

/// Removes access tokens and passwords from text that may be shown (errors, server logs).
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let lower = text.to_lowercase();
    let keys = ["api_key", "apikey", "token", "password", "passwd", "currentpw", "newpw", "secret"];
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < text.len() {
        let mut matched = None;
        for k in keys {
            if lower[i..].starts_with(k) && text.is_char_boundary(i + k.len()) {
                matched = Some(k.len());
                break;
            }
        }
        if let Some(n) = matched {
            out.push_str(&text[i..i + n]);
            let mut j = i + n;
            // optional closing quote of a JSON key, spaces, then = or :
            if j < text.len() && bytes[j] == b'"' {
                out.push('"');
                j += 1;
            }
            let start_sep = j;
            while j < text.len() && bytes[j] == b' ' {
                j += 1;
            }
            if j < text.len() && (bytes[j] == b'=' || bytes[j] == b':') {
                j += 1;
                while j < text.len() && bytes[j] == b' ' {
                    j += 1;
                }
                out.push_str(&text[start_sep..j]);
                if j < text.len() && bytes[j] == b'"' {
                    let mut k = j + 1;
                    while k < text.len() && bytes[k] != b'"' {
                        k += if bytes[k] == b'\\' { 2 } else { 1 };
                    }
                    out.push_str("\"***\"");
                    i = (k + 1).min(text.len());
                } else {
                    let mut k = j;
                    while k < text.len() && !matches!(bytes[k], b'&' | b' ' | b'"' | b',' | b'\n' | b'\r' | b'\t') {
                        k += 1;
                    }
                    out.push_str("***");
                    i = k;
                }
                continue;
            }
            out.push_str(&text[start_sep..j]);
            i = j;
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    // "Bearer abc…"
    let mut res = String::new();
    let mut rest = out.as_str();
    while let Some(p) = rest.to_lowercase().find("bearer ") {
        res.push_str(&rest[..p + 7]);
        let after = &rest[p + 7..];
        let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || "._~+/=-".contains(c))).unwrap_or(after.len());
        res.push_str("***");
        rest = &after[end..];
    }
    res.push_str(rest);
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes() {
        assert_eq!(normalize_base_url("demo.jellyfin.org/stable/"), "https://demo.jellyfin.org/stable");
        assert_eq!(normalize_base_url("http://x:8096/web/index.html#!/home"), "http://x:8096");
    }

    #[test]
    fn urls() {
        let c = Client::new("https://demo.jellyfin.org/stable", None, None, "d");
        assert_eq!(c.url("Items/abc", &Q::new().s("a", "b c")), "https://demo.jellyfin.org/stable/Items/abc?a=b+c");
        assert!(c.owns_url("https://demo.jellyfin.org/stable/Videos/1/stream"));
        assert!(!c.owns_url("https://demo.jellyfin.org/other"));
        assert_eq!(c.absolute("/Videos/1/master.m3u8?api_key=x&a=1"), "https://demo.jellyfin.org/stable/Videos/1/master.m3u8?a=1");
    }

    #[test]
    fn redacts() {
        assert_eq!(redact("url?api_key=abc&x=1"), "url?api_key=***&x=1");
        assert_eq!(redact(r#"{"Password": "a b"}"#), r#"{"Password": "***"}"#);
        assert_eq!(redact("Authorization: Bearer abc.def"), "Authorization: Bearer ***");
    }
}

#[cfg(test)]
mod redirect_tests {
    use super::*;
    use std::sync::Arc;

    /// A server on this computer that sends "/old" on to "/new" (of `elsewhere`, when given) with `status`, and says
    /// yes to everything else; and the requests it got.
    fn moved(status: u16, elsewhere: &str) -> (Client, Arc<Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (at, seen) = (l.local_addr().unwrap(), Arc::new(Mutex::new(vec![])));
        let (log, to) = (seen.clone(), format!("{elsewhere}/new"));
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut b = [0u8; 4096];
                let n = c.read(&mut b).unwrap_or(0);
                let line = String::from_utf8_lossy(&b[..n]).lines().next().unwrap_or("").replace(" HTTP/1.1", "");
                let head = if line.ends_with("/old") { format!("{status} Moved\r\nLocation: {to}") } else { "200 OK".into() };
                log.lock().unwrap().push(line);
                let _ = write!(c, "HTTP/1.1 {head}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        (Client::new(&format!("http://{at}"), None, None, "d"), seen)
    }

    #[tokio::test]
    async fn a_change_that_would_go_on_as_a_get_isnt_done() {
        use reqwest::Method;
        for status in [301, 302, 303] {
            for m in [Method::DELETE, Method::POST, Method::PUT, Method::PATCH] {
                let (c, seen) = moved(status, "");
                let e = c.execute(m.clone(), "old", &Q::new(), None).await.unwrap_err();
                assert!(e.downcast_ref::<ApiError>().is_some_and(|a| a.message.contains("(127.0.0.1), so it wasn't carried out")), "{status} {m}: {e:?}");
                // Sent once, and nothing went on.
                assert_eq!(*seen.lock().unwrap(), [format!("{m} /old")]);
            }
        }
        // With 307 and 308 the change itself goes on, and what is only read may always go on.
        for (status, m) in [(307, Method::DELETE), (308, Method::POST), (302, Method::GET)] {
            let (c, seen) = moved(status, "");
            assert!(c.execute(m.clone(), "old", &Q::new(), None).await.is_ok());
            assert_eq!(*seen.lock().unwrap(), [format!("{m} /old"), format!("{m} /new")]);
        }
    }

    #[tokio::test]
    async fn a_change_never_goes_to_another_server() {
        use reqwest::Method;
        for status in [301, 302, 303, 307, 308] {
            let (other, there) = moved(200, "");
            let (c, seen) = moved(status, &other.base_url);
            assert!(c.execute(Method::POST, "old", &Q::new(), Some(&serde_json::json!({"a": 1}))).await.is_err());
            assert_eq!((seen.lock().unwrap().len(), there.lock().unwrap().len()), (1, 0));
        }
    }
}
