// SPDX-License-Identifier: GPL-3.0-only
//! A small file encrypted at rest with the app's data key (SealedStore.kt, SealedFile.kt,
//! DataKeyStore.kt): the download list and the offline positions. The key lives in the keyring.
//!
//! A file that can't be opened (the key is gone or changed, or the file is damaged) is never
//! written over: it's "unreadable" until it opens again or is set aside on purpose.

use std::path::PathBuf;

use crate::data::keys;

const MAGIC: &[u8] = b"JCSEALED1\n";

pub struct Sealed {
    pub path: PathBuf,
    pub unreadable: bool,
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
        Self { path, unreadable: false }
    }

    pub fn read(&mut self) -> Read {
        let Ok(bytes) = std::fs::read(&self.path) else {
            self.unreadable = false;
            return Read::Missing;
        };
        let r = if let Some(body) = bytes.strip_prefix(MAGIC) {
            match keys::get(keys::DATA, false).and_then(|k| keys::open(&k, body)) {
                Some(p) => Read::Ok(p),
                None => Read::Unreadable,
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

    /// Writes `plain`, encrypted when there's a data key. Nothing is written while unreadable.
    pub fn write(&self, plain: &[u8]) -> bool {
        if self.unreadable {
            return false;
        }
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let data = match keys::get(keys::DATA, true) {
            Some(k) => {
                let mut v = MAGIC.to_vec();
                v.extend(keys::seal(&k, plain));
                v
            }
            None => plain.to_vec(),
        };
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, data).is_ok() && std::fs::rename(&tmp, &self.path).is_ok()
    }

    /// "Start empty": the file that can't be opened is renamed to `<name>.unreadable`, not deleted.
    pub fn set_aside(&mut self) -> bool {
        let mut aside = self.path.clone().into_os_string();
        aside.push(".unreadable");
        if !self.path.exists() || std::fs::rename(&self.path, aside).is_ok() {
            self.unreadable = false;
            return true;
        }
        false
    }

    /// Removes the file whatever state it's in ("Forgot PIN?").
    pub fn clear(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        self.unreadable = false;
    }
}
