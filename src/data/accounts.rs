// SPDX-License-Identifier: GPL-3.0-only
//! Saved servers and accounts, and the one in use (SessionManager.kt).
//!
//! Access tokens are stored encrypted with a key kept in the keyring and, with the app lock on,
//! sealed with the lock's key as well, so they can only be read while JellyCtrl is unlocked. Each
//! account gets its own device id (derived from the install id), because Jellyfin keeps one session
//! per device id: signing into a second account would otherwise sign the first one out.

use std::cell::RefCell;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::api::Client;
use crate::api::models::AuthenticationResult;
use crate::data::{keys, lock};
use crate::i18n::t;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
    pub server_id: String,
    pub server_name: String,
    pub server_url: String,
    pub user_id: String,
    pub user_name: String,
    pub user_image_tag: Option<String>,
    pub token_enc: String,
    pub device_id: String,
    pub is_admin: bool,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            server_id: String::new(),
            server_name: String::new(),
            server_url: String::new(),
            user_id: String::new(),
            user_name: String::new(),
            user_image_tag: None,
            token_enc: String::new(),
            device_id: String::new(),
            is_admin: false,
        }
    }
}

impl Account {
    pub fn key(&self) -> String {
        format!("{}:{}", self.server_id, self.user_id)
    }
}

#[derive(Clone, Debug)]
pub struct Session {
    pub account: Account,
    pub client: Client,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Stored {
    accounts: Vec<Account>,
    active: Option<String>,
    install_id: String,
}

#[derive(Default)]
struct State {
    stored: Stored,
    active: Option<Session>,
    loaded: bool,
    /// The app is locked (only with the app lock on).
    locked: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Set by the app: music, a video or downloads are running. They keep the session (and its token)
/// in memory while the app is locked, so they carry on.
static MEDIA_BUSY: Mutex<Option<fn() -> bool>> = Mutex::new(None);

thread_local! {
    static WATCHERS: RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Rc<dyn Fn()>)>> = const { RefCell::new(Vec::new()) };
}

fn path() -> std::path::PathBuf {
    crate::data::prefs::dir().join("accounts.json")
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut g = STATE.lock().unwrap();
    let s = g.get_or_insert_with(State::default);
    if !s.loaded {
        s.stored = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if s.stored.install_id.is_empty() {
            s.stored.install_id = uuid::Uuid::new_v4().to_string();
            persist(&s.stored);
        }
        s.loaded = true;
    }
    f(s)
}

fn persist(st: &Stored) {
    let p = path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(j) = serde_json::to_vec_pretty(st) {
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, j).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

pub fn set_media_busy(f: fn() -> bool) {
    *MEDIA_BUSY.lock().unwrap() = Some(f);
}

fn media_busy() -> bool {
    MEDIA_BUSY.lock().unwrap().map(|f| f()).unwrap_or(false)
}

/// Calls `f` (on the main loop) whenever the account in use changes, while `owner` is alive.
pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn() + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    WATCHERS.with(|w| w.borrow_mut().push((weak, std::rc::Rc::new(f))));
}

/// Tells the screens the account changed. Main thread only.
pub fn changed() {
    let list: Vec<_> = WATCHERS
        .try_with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|(r, _)| r.upgrade().is_some());
            w.iter().map(|(_, f)| f.clone()).collect()
        })
        .unwrap_or_default();
    for f in list {
        f();
    }
}

pub fn list() -> Vec<Account> {
    with(|s| s.stored.accounts.clone())
}

pub fn install_id() -> String {
    with(|s| s.stored.install_id.clone())
}

/// The account in use, with its client. None before signing in, and while locked (unless media
/// still needs it).
pub fn active() -> Option<Session> {
    with(|s| s.active.clone())
}

/// The client of the account in use.
pub fn client() -> Option<Client> {
    active().map(|s| s.client)
}

/// The client, or an error to show ("Not signed in", "JellyCtrl is locked").
pub fn require() -> anyhow::Result<Client> {
    if let Some(c) = client() {
        return Ok(c);
    }
    if lock::enabled() && !lock::is_open() {
        return Err(crate::ui::util::Locked.into());
    }
    anyhow::bail!("{}", t("Not signed in"))
}

/// The token of `acc`, or None while it's sealed and the app is locked.
fn token_of(acc: &Account, active: Option<&Session>) -> Option<String> {
    let plain = keys::decrypt_secret(&acc.token_enc);
    if plain.is_empty() {
        return None;
    }
    if !lock::is_sealed(&plain) {
        return Some(plain);
    }
    lock::open(&plain).or_else(|| active.filter(|s| s.account.key() == acc.key()).and_then(|s| s.client.token.clone()))
}

/// Encrypts a token for saving: with the keyring key, and with the lock's key when it's on.
fn store_token(token: &str) -> anyhow::Result<String> {
    let inner = if lock::enabled() { lock::seal(token).ok_or_else(|| anyhow::anyhow!("{}", t("Unlock JellyCtrl first")))? } else { token.to_string() };
    keys::encrypt_secret(&inner)
}

/// A client for `acc`, or None while its token is sealed and nothing has it in memory.
pub fn client_for(acc: &Account) -> Option<Client> {
    let active = with(|s| s.active.clone());
    let token = token_of(acc, active.as_ref())?;
    Some(Client::new(&acc.server_url, Some(token), Some(acc.user_id.clone()), &acc.device_id))
}

/// A client with no user, for probing a server and signing in.
pub fn anonymous_client(server_url: &str, device_id: Option<&str>) -> Client {
    let id = device_id.map(str::to_string).unwrap_or_else(provisional_device_id);
    Client::new(server_url, None, None, &id)
}

/// The device id for `user` on `server_url`, the same every time.
pub fn device_id_for(server_url: &str, user_name: &str) -> String {
    let name = format!("{}|{}|{}", install_id(), crate::api::normalize_base_url(server_url), user_name.to_lowercase());
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, name.as_bytes()).to_string()
}

pub fn provisional_device_id() -> String {
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, format!("{}|probe", install_id()).as_bytes()).to_string()
}

/// Opens the saved account in use (at start and after unlocking). Main thread.
pub fn activate_saved() {
    let (list, active_key) = with(|s| (s.stored.accounts.clone(), s.stored.active.clone()));
    let acc = list.iter().find(|a| Some(a.key()) == active_key).or(list.first()).cloned();
    match acc {
        Some(a) => activate(&a),
        None => {
            with(|s| s.active = None);
        }
    }
}

fn activate(acc: &Account) {
    let client = client_for(acc);
    with(|s| s.active = client.clone().map(|c| Session { account: acc.clone(), client: c }));
    if let Some(c) = client {
        let remote = crate::data::prefs::load().remote_control;
        crate::rt::rt().spawn(async move { c.post_capabilities(remote).await });
    }
}

/// Saves a new sign-in and makes it the account in use.
pub fn add_account(server_url: &str, server_name: &str, auth: &AuthenticationResult, device_id: &str) -> anyhow::Result<Account> {
    let user = auth.user.as_ref().ok_or_else(|| anyhow::anyhow!("{}", t("The server returned no user")))?;
    let token = auth.access_token.as_deref().ok_or_else(|| anyhow::anyhow!("{}", t("The server returned no access token")))?;
    let account = Account {
        server_id: auth.server_id.clone().or(user.server_id.clone()).unwrap_or_else(|| server_url.to_string()),
        server_name: server_name.to_string(),
        server_url: crate::api::normalize_base_url(server_url),
        user_id: user.id.clone(),
        user_name: user.name.clone().unwrap_or_else(|| t("User").into()),
        user_image_tag: user.primary_image_tag.clone(),
        token_enc: store_token(token)?,
        device_id: device_id.to_string(),
        is_admin: user.policy.as_ref().is_some_and(|p| p.is_administrator),
    };
    with(|s| {
        s.stored.accounts.retain(|a| a.key() != account.key());
        s.stored.accounts.push(account.clone());
        s.stored.active = Some(account.key());
        persist(&s.stored);
    });
    activate(&account);
    Ok(account)
}

pub fn switch_to(key: &str) {
    let acc = with(|s| {
        let a = s.stored.accounts.iter().find(|a| a.key() == key).cloned();
        if a.is_some() {
            s.stored.active = Some(key.to_string());
            persist(&s.stored);
        }
        a
    });
    if let Some(a) = acc {
        activate(&a);
    }
}

/// Signs out on the server (revoking the token) and forgets the account. Call from Tokio or the
/// main loop; the server call runs on Tokio.
pub async fn sign_out(key: String) {
    let acc = with(|s| s.stored.accounts.iter().find(|a| a.key() == key).cloned());
    let Some(acc) = acc else { return };
    if let Some(c) = client_for(&acc) {
        let _ = crate::rt::run(async move { c.logout().await }).await;
    }
    let next = with(|s| {
        s.stored.accounts.retain(|a| a.key() != key);
        let was_active = s.active.as_ref().is_some_and(|x| x.account.key() == key);
        let next = if was_active { s.stored.accounts.first().cloned() } else { s.active.as_ref().map(|x| x.account.clone()) };
        s.stored.active = next.as_ref().map(|a| a.key());
        persist(&s.stored);
        if next.is_none() {
            s.active = None;
        }
        next
    });
    if let Some(n) = next {
        activate(&n);
    }
    crate::ui::images::clear_cache();
}

/// The server refused the token: drop the account so you sign in again.
pub fn invalidate_active() {
    let next = with(|s| {
        let Some(cur) = s.active.take() else { return None };
        s.stored.accounts.retain(|a| a.key() != cur.account.key());
        s.stored.active = s.stored.accounts.first().map(|a| a.key());
        persist(&s.stored);
        s.stored.accounts.first().cloned()
    });
    if let Some(n) = next {
        activate(&n);
    }
    crate::ui::images::clear_cache();
}

pub fn update_admin_flag(is_admin: bool) {
    with(|s| {
        let Some(cur) = s.active.as_mut() else { return };
        if cur.account.is_admin == is_admin {
            return;
        }
        cur.account.is_admin = is_admin;
        let key = cur.account.key();
        for a in s.stored.accounts.iter_mut() {
            if a.key() == key {
                a.is_admin = is_admin;
            }
        }
        persist(&s.stored);
    });
}

/// Updates the profile picture tag of the account in use.
pub fn update_image_tag(tag: Option<String>) {
    with(|s| {
        let Some(cur) = s.active.as_mut() else { return };
        cur.account.user_image_tag = tag.clone();
        let key = cur.account.key();
        for a in s.stored.accounts.iter_mut() {
            if a.key() == key {
                a.user_image_tag = tag.clone();
            }
        }
        persist(&s.stored);
    });
}

// ---------------------------------------------------------------- the app lock

/// With the lock on and open, seals any token still only keyring-encrypted.
pub fn seal_unsealed() {
    if !lock::enabled() || !lock::is_open() {
        return;
    }
    with(|s| {
        let mut changed = false;
        for a in s.stored.accounts.iter_mut() {
            let plain = keys::decrypt_secret(&a.token_enc);
            if plain.is_empty() || lock::is_sealed(&plain) {
                continue;
            }
            if let Some(sealed) = lock::seal(&plain) {
                if let Ok(e) = keys::encrypt_secret(&sealed) {
                    a.token_enc = e;
                    changed = true;
                }
            }
        }
        if changed {
            persist(&s.stored);
            if let Some(cur) = s.active.as_mut() {
                if let Some(a) = s.stored.accounts.iter().find(|a| a.key() == cur.account.key()) {
                    cur.account = a.clone();
                }
            }
        }
    });
}

/// The lock was turned on (`seal`) or is being turned off: every token re-encrypted.
pub fn reencrypt_tokens(seal: bool) {
    let active = with(|s| s.active.clone());
    let list = list();
    let updated: Vec<Account> = list
        .into_iter()
        .map(|mut a| {
            if let Some(token) = token_of(&a, active.as_ref()) {
                let enc = if seal { store_token(&token) } else { keys::encrypt_secret(&token) };
                if let Ok(e) = enc {
                    a.token_enc = e;
                }
            }
            a
        })
        .collect();
    with(|s| {
        s.stored.accounts = updated;
        persist(&s.stored);
        if let Some(cur) = s.active.as_mut() {
            if let Some(a) = s.stored.accounts.iter().find(|a| a.key() == cur.account.key()) {
                cur.account = a.clone();
            }
        }
    });
}

/// Locked: forget the session and its token until the next unlock, unless media still needs it.
pub fn on_locked() {
    if !lock::enabled() {
        return;
    }
    with(|s| s.locked = true);
    if !media_busy() {
        with(|s| s.active = None);
    }
}

/// Music, a video or downloads stopped: while locked, nothing needs the session any more.
pub fn media_stopped() {
    if with(|s| s.locked) && lock::enabled() && !media_busy() {
        with(|s| s.active = None);
    }
}

/// Unlocked: decrypt the token and open the session again.
pub fn on_unlocked() {
    with(|s| s.locked = false);
    seal_unsealed();
    if active().is_none() {
        activate_saved();
    }
}

/// "Forgot PIN?": the sealed tokens can't be read any more, so forget every account.
pub fn forget_all() {
    with(|s| {
        s.active = None;
        s.stored.accounts.clear();
        s.stored.active = None;
        s.locked = false;
        persist(&s.stored);
    });
    crate::ui::images::clear_cache();
}
