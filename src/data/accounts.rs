// SPDX-License-Identifier: GPL-3.0-only
//! Saved servers and accounts, and the one in use (SessionManager.kt).
//!
//! Access tokens are stored encrypted with a key kept in the keyring and, with the app lock on,
//! sealed with the lock's key as well, so they can only be read while JellyCtrl is unlocked. Each
//! account gets its own device id (derived from the install id), because Jellyfin keeps one session
//! per device id: signing into a second account would otherwise sign the first one out.

use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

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

#[derive(Clone, Default, Serialize, Deserialize)]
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
    static WATCHERS: RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn()>)>> = const { RefCell::new(Vec::new()) };
}

pub fn path() -> std::path::PathBuf {
    crate::data::prefs::dir().join("accounts.json")
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut g = STATE.lock().unwrap();
    let s = g.get_or_insert_with(State::default);
    if !s.loaded {
        s.stored = crate::intact::load(&path());
        // (Of a damaged row there may be too little left to be an account.)
        s.stored.accounts.retain(|a| !a.user_id.is_empty() && !a.server_url.is_empty());
        if s.stored.install_id.is_empty() {
            s.stored.install_id = uuid::Uuid::new_v4().to_string();
            persist(&s.stored);
        }
        s.loaded = true;
    }
    f(s)
}

fn persist_to(path: &std::path::Path, st: &Stored) -> bool {
    serde_json::to_vec_pretty(st).is_ok_and(|j| crate::intact::write(path, &j).is_ok())
}

fn persist(st: &Stored) -> bool {
    persist_to(&path(), st)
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
    // The owner keeps `f` (it goes with the owner's screen, release.rs); the list only a weak reference.
    let f: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(f);
    let f = crate::ui::release::tie(owner, f);
    WATCHERS.with(|w| w.borrow_mut().push((weak, f)));
}

/// Tells the screens the account changed. Main thread only.
pub fn changed() {
    let list: Vec<_> = WATCHERS
        .try_with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
            w.iter().filter_map(|(_, f)| f.upgrade()).collect()
        })
        .unwrap_or_default();
    for f in list {
        f();
    }
    crate::data::socket::poke();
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

/// The keyring didn't answer when a sign-in was read last: that isn't signed out.
static SILENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn silent() -> bool {
    SILENT.load(std::sync::atomic::Ordering::SeqCst)
}

/// The saved account that should be open but isn't, although the keyring answers: its sign-in can't be read any more.
/// (Asked where the sign-in page comes up by itself; its address and name are kept outside the keyring.)
pub fn gone() -> Option<Account> {
    if silent() || (lock::enabled() && !lock::is_open()) || active().is_some() {
        return None;
    }
    with(|s| s.stored.accounts.iter().find(|a| Some(a.key()) == s.stored.active).or(s.stored.accounts.first()).cloned())
}

/// The key to the saved sign-ins. False: the keyring doesn't answer.
pub fn ask_keyring() -> bool {
    let ok = keys::get(keys::CREDENTIALS, false).is_ok();
    SILENT.store(!ok, std::sync::atomic::Ordering::SeqCst);
    ok
}

/// [ask_keyring], waited for a moment only: before the first screen. The question itself goes on (a
/// locked keyring may be showing its password prompt), and [ask_keyring] has its answer later.
pub fn ask_keyring_first() -> bool {
    SILENT.store(true, std::sync::atomic::Ordering::SeqCst);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(ask_keyring());
    });
    rx.recv_timeout(std::time::Duration::from_millis(1500)).unwrap_or(false)
}

/// The token of `acc`, or None while it's sealed and the app is locked, or while the keyring
/// doesn't answer ([silent]).
fn token_of(acc: &Account, active: Option<&Session>) -> Option<String> {
    let read = keys::decrypt_secret(&acc.token_enc);
    SILENT.store(read.is_err(), std::sync::atomic::Ordering::SeqCst);
    let plain = read.ok().flatten().unwrap_or_default();
    if plain.is_empty() {
        return None;
    }
    if !lock::is_sealed(&plain) {
        return Some(plain);
    }
    lock::open(&plain).or_else(|| active.filter(|s| s.account.key() == acc.key()).and_then(|s| s.client.token.clone()))
}

/// The app lock is being turned off: nothing may be sealed with it any more, as its key goes in a moment.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// [LEAVING] for as long as this lives. Made on the main thread, as every sign-in is saved there: one saved meanwhile is
/// stored without the lock too.
pub struct Leaving;

impl Leaving {
    pub fn new() -> Leaving {
        LEAVING.store(true, SeqCst);
        Leaving
    }
}

impl Drop for Leaving {
    fn drop(&mut self) {
        LEAVING.store(false, SeqCst);
    }
}

/// Whether a token saved now is sealed.
fn seal_now() -> bool {
    lock::enabled() && !LEAVING.load(SeqCst)
}

/// Encrypts a token for saving: with the keyring key, and with the lock's key when it's on.
fn store_token(token: &str) -> anyhow::Result<String> {
    let inner = if seal_now() { lock::seal(token).ok_or_else(|| anyhow::anyhow!("{}", t("Unlock JellyCtrl first")))? } else { token.to_string() };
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
    let user = auth.user.as_ref().ok_or_else(|| anyhow::anyhow!("{}", t("Server returned no user")))?;
    let token = auth.access_token.as_deref().ok_or_else(|| anyhow::anyhow!("{}", t("Server returned no access token")))?;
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

/// The list without the account `key`, only when that gets on disk; else false, and `st` is as it was.
/// `in_use`: the account in use; when that is the one that goes, the first that is left comes after it.
fn take_out(path: &std::path::Path, st: &mut Stored, key: &str, in_use: Option<&str>) -> bool {
    let mut next = st.clone();
    next.accounts.retain(|a| a.key() != key);
    next.active = if in_use == Some(key) { next.accounts.first().map(|a| a.key()) } else { in_use.map(str::to_string) };
    // (The last one takes what was kept of a damaged list along.)
    if next.accounts.is_empty() && !super::kept_copies::delete(path) {
        return false;
    }
    let ok = persist_to(path, &next);
    if ok {
        *st = next;
    }
    ok
}

/// Forgets the account, then signs out on the server (revoking the token). False: it isn't on disk
/// (full), so nothing changed and the account is still signed in. Main thread.
pub fn sign_out(key: &str) -> bool {
    let Some(acc) = with(|s| s.stored.accounts.iter().find(|a| a.key() == key).cloned()) else { return true };
    let client = client_for(&acc);
    let gone = with(|s| {
        let in_use = s.active.as_ref().map(|x| x.account.key());
        if !take_out(&path(), &mut s.stored, key, in_use.as_deref()) {
            return None;
        }
        let next = s.stored.accounts.iter().find(|a| Some(a.key()) == s.stored.active).cloned();
        if next.is_none() {
            s.active = None;
        }
        Some(next)
    });
    let Some(next) = gone else { return false };
    if let Some(c) = client {
        crate::rt::rt().spawn(async move { c.logout().await });
    }
    if let Some(n) = next {
        activate(&n);
    }
    crate::ui::images::clear_cache();
    true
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

// ---------------------------------------------------------------- the app lock

/// With the lock on and open, seals any token still only keyring-encrypted.
pub fn seal_unsealed() {
    if !seal_now() || !lock::is_open() {
        return;
    }
    with(|s| {
        let mut changed = false;
        for a in s.stored.accounts.iter_mut() {
            // (Not readable now: at the next unlock.)
            let Ok(Some(plain)) = keys::decrypt_secret(&a.token_enc) else { continue };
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

/// Whether a saved sign-in (as it is on disk) can still only be read with the lock's key, or can't be read now to know.
pub fn needs_lock() -> bool {
    let saved: Stored = crate::intact::load(&path());
    saved.accounts.iter().any(|a| keys::decrypt_secret(&a.token_enc).map_or(true, |t| t.is_some_and(|t| lock::needs_key(&t))))
}

/// The lock was turned on (`seal`) or is being turned off: every token encrypted anew, all of them in
/// one write or none. False: one can't be read or encrypted now, and nothing changed. (A token whose
/// key is gone for good stays as it is: nothing can open it, with the lock or without.)
#[must_use]
pub fn reencrypt_tokens(seal: bool) -> bool {
    // (Tokens are encrypted without holding the list: when it changed meanwhile, once more with the new one.)
    (0..5).find_map(|_| reencrypt_once(seal)).unwrap_or(false)
}

/// None: the list of accounts changed while this was busy, and nothing was saved.
fn reencrypt_once(seal: bool) -> Option<bool> {
    let (active, was) = with(|s| (s.active.clone(), s.stored.accounts.clone()));
    let mut updated = was.clone();
    for a in updated.iter_mut() {
        let Some(token) = token_of(a, active.as_ref()) else {
            match keys::decrypt_secret(&a.token_enc) {
                Ok(p) if !lock::is_sealed(p.as_deref().unwrap_or_default()) => continue,
                _ => return Some(false),
            }
        };
        match if seal { store_token(&token) } else { keys::encrypt_secret(&token) } {
            Ok(e) => a.token_enc = e,
            Err(_) => return Some(false),
        }
    }
    with(|s| {
        if s.stored.accounts != was {
            return None;
        }
        let before = std::mem::replace(&mut s.stored.accounts, updated);
        if !persist(&s.stored) {
            s.stored.accounts = before;
            return Some(false);
        }
        if let Some(cur) = s.active.as_mut() {
            if let Some(a) = s.stored.accounts.iter().find(|a| a.key() == cur.account.key()) {
                cur.account = a.clone();
            }
        }
        Some(true)
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Turning the lock off: a token stored meanwhile isn't left behind sealed with a key that goes.
    #[test]
    fn a_token_saved_while_the_lock_goes_off_stays_readable() {
        let _one = lock::ONE.lock().unwrap_or_else(|e| e.into_inner());
        keys::remember(keys::CREDENTIALS, [3; 32]);
        lock::on_with([5; 32]);
        let plain = |e: &str| keys::decrypt_secret(e).unwrap().unwrap_or_default();
        let sealed = |e: &str| lock::is_sealed(&plain(e));
        let save = || store_token("first").unwrap();
        assert!(sealed(&save()));
        let leaving = Leaving::new();
        let e = save();
        assert!(!sealed(&e) && lock::enabled());
        // It stays on: sealed again.
        drop(leaving);
        assert!(sealed(&save()));
        assert!(lock::off_now() && !sealed(&save()));
        assert_eq!(plain(&e), "first");
        // One that only the lock's key can open keeps the lock on, a lost one doesn't.
        lock::on_with([5; 32]);
        let sealed = save();
        let keep = |enc: &str| persist_to(&path(), &Stored { accounts: vec![Account { token_enc: enc.into(), ..Default::default() }], ..Default::default() });
        assert!(keep(&sealed) && needs_lock());
        assert!(keep(&e) && !needs_lock());
        lock::on_with([6; 32]);
        assert!(keep(&sealed) && !needs_lock());
        assert!(lock::off_now());
        let _ = std::fs::remove_file(path());
    }

    /// (The build machine is root, whom a folder without write permission doesn't stop: only this thread isn't.)
    #[test]
    fn an_account_that_can_not_be_removed_stays() {
        use std::os::unix::fs::PermissionsExt;
        unsafe extern "C" {
            fn setfsuid(uid: u32) -> i32;
        }
        unsafe { setfsuid(65534) };
        let d = std::env::temp_dir().join(format!("jellyctrl-accounts-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("accounts.json");
        let account = |u: &str| Account { user_id: u.into(), server_url: "https://example.org".into(), ..Default::default() };
        let mut st = Stored { accounts: vec![account("alice"), account("bob")], ..Default::default() };
        let alice = st.accounts[0].key();
        st.active = Some(alice.clone());
        assert!(persist_to(&p, &st));
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(std::fs::write(d.join("x"), "x").is_err(), "nothing can be written here");
        let on_disk = || crate::intact::load::<Stored>(&p);
        assert!(!take_out(&p, &mut st, &alice, Some(&alice)));
        assert_eq!((st.accounts.len(), on_disk().accounts.len()), (2, 2), "here and on disk");
        assert_eq!(st.active.as_ref(), Some(&alice));
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(take_out(&p, &mut st, &alice, Some(&alice)));
        assert_eq!((st.accounts.len(), on_disk().accounts.len()), (1, 1));
        assert_eq!(on_disk().active, Some(st.accounts[0].key()), "the next account is in use");
        // The last one takes the kept copies along; when one can't go (a folder stands for that), it stays.
        let kept = |n: &str| d.join(format!("accounts.json.unreadable-{n}"));
        std::fs::write(kept("1"), "x").unwrap();
        st.accounts.push(account("carol"));
        let (bob, carol) = (st.accounts[0].key(), st.accounts[1].key());
        assert!(take_out(&p, &mut st, &carol, Some(&bob)) && kept("1").exists(), "not the last");
        std::fs::create_dir(kept("2")).unwrap();
        assert!(!take_out(&p, &mut st, &bob, Some(&bob)));
        assert_eq!((st.accounts.len(), on_disk().accounts.len()), (1, 1));
        std::fs::remove_dir(kept("2")).unwrap();
        assert!(take_out(&p, &mut st, &bob, Some(&bob)));
        assert!(on_disk().accounts.is_empty() && !kept("1").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
