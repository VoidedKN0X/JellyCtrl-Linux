// SPDX-License-Identifier: GPL-3.0-only
//! A small file encrypted at rest with the app's data key (SealedStore.kt, SealedFile.kt,
//! DataKeyStore.kt): the download list and the offline positions. The key lives in the keyring.
//!
//! A file that can't be opened (the key is gone or changed, or the file is damaged) is never
//! written over: it's "unreadable" until it opens again or is set aside on purpose.

use std::sync::atomic::{AtomicBool, Ordering};
use std::path::PathBuf;

use crate::data::keys;

const MAGIC: &[u8] = b"JCSEALED1\n";

pub struct Sealed {
    pub path: PathBuf,
    pub unreadable: bool,
    /// Unreadable only because the keyring didn't answer: read again after a while.
    pub silent: bool,
    /// The newest state isn't in the file yet (the keyring didn't answer, or the disk is full).
    unsaved: AtomicBool,
}

/// What reading found.
pub enum Read {
    /// No file yet.
    Missing,
    Ok(Vec<u8>),
    /// There is a file, but it can't be opened.
    Unreadable,
}

impl Sealed {
    pub fn new(path: PathBuf) -> Self {
        Self { path, unreadable: false, silent: false, unsaved: AtomicBool::new(false) }
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// `key` is the keyring's answer for the data key ([keys::DATA]): asked by the caller, who may hold
    /// other things up while waiting for it.
    pub fn read(&mut self, key: &Result<Option<[u8; 32]>, ()>) -> Read {
        self.silent = false;
        let bytes = match crate::intact::bytes(&self.path) {
            Ok(Some(b)) => b,
            Ok(None) => {
                self.unreadable = false;
                return Read::Missing;
            }
            Err(_) => {
                self.unreadable = true;
                return Read::Unreadable;
            }
        };
        let r = if let Some(body) = bytes.strip_prefix(MAGIC) {
            match key.map(|k| k.and_then(|k| keys::open(&k, body))) {
                Ok(Some(p)) => Read::Ok(p),
                Ok(None) => Read::Unreadable,
                Err(()) => {
                    self.silent = true;
                    Read::Unreadable
                }
            }
        } else if bytes.first() == Some(&b'[') || bytes.first() == Some(&b'{') {
            // Written while there was no keyring: plain JSON.
            Read::Ok(bytes)
        } else {
            Read::Unreadable
        };
        self.unreadable = matches!(r, Read::Unreadable);
        r
    }

    pub fn unsaved(&self) -> bool {
        self.unsaved.load(Ordering::SeqCst)
    }

    /// There is something to write, once the file has been read.
    pub fn write_later(&self) {
        self.unsaved.store(true, Ordering::SeqCst);
    }

    /// Writes `plain`, encrypted when there's a data key. Nothing is written while unreadable.
    pub fn write(&self, plain: &[u8]) -> bool {
        let ok = self.put(plain);
        self.unsaved.store(!ok && !self.unreadable, Ordering::SeqCst);
        ok
    }

    fn put(&self, plain: &[u8]) -> bool {
        if self.unreadable {
            return false;
        }
        let data = match keys::get_within(keys::DATA, true, std::time::Duration::from_secs(5)) {
            Ok(Some(k)) => {
                let mut v = MAGIC.to_vec();
                v.extend(keys::seal(&k, plain));
                v
            }
            // No answer, or a key that can't be used: never written unencrypted for that, but saved again later
            // ([Self::unsaved]).
            Ok(None) | Err(()) => return false,
        };
        crate::intact::write(&self.path, &data).is_ok()
    }

    /// "Start empty": the file that can't be opened is renamed to `<name>.unreadable` (-2, -3, ...), not deleted.
    pub fn set_aside(&mut self) -> bool {
        let name = |n: u32| {
            let mut p = self.path.clone().into_os_string();
            p.push(if n < 2 { ".unreadable".into() } else { format!(".unreadable-{n}") });
            PathBuf::from(p)
        };
        let Some(aside) = (1..1000).map(name).find(|p| !p.exists()) else { return false };
        if !self.path.exists() || std::fs::rename(&self.path, aside).is_ok() {
            self.unreadable = false;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_keyring_is_no_empty_list() {
        let dir = std::env::temp_dir().join(format!("jellyctrl-sealed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let k = [7u8; 32];
        let mut file = MAGIC.to_vec();
        file.extend(keys::seal(&k, b"[1]"));
        std::fs::write(dir.join("index.json"), &file).unwrap();
        let mut s = Sealed::new(dir.join("index.json"));
        assert!(matches!(s.read(&Err(())), Read::Unreadable) && s.unreadable && s.silent);
        assert!(!s.write(b"[]"), "what is there stays");
        assert_eq!(std::fs::read(dir.join("index.json")).unwrap(), file);
        // It answers: the key is gone, or the list is back.
        assert!(matches!(s.read(&Ok(None)), Read::Unreadable) && s.unreadable && !s.silent);
        assert!(matches!(s.read(&Ok(Some(k))), Read::Ok(b) if b == b"[1]") && !s.unreadable && !s.silent);
        // A key that is there but doesn't fit.
        assert!(matches!(s.read(&Ok(Some([8; 32]))), Read::Unreadable) && s.unreadable && !s.silent);
        // No file is no file, whatever the keyring says.
        assert!(matches!(Sealed::new(dir.join("none.json")).read(&Err(())), Read::Missing));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
