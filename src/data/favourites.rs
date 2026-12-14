// SPDX-License-Identifier: GPL-3.0-only
//! Favourites (MediaStore's IS_FAVORITE on Android): the files you marked, by path, in
//! ~/.local/share/galleryctrl/favourites.json. Moving or renaming in GalleryCtrl keeps them.

use std::collections::HashSet;
use std::sync::Mutex;

use crate::data::paths;

static CACHE: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn path() -> std::path::PathBuf {
    paths::files_dir().join("favourites.json")
}

pub fn all() -> HashSet<String> {
    let mut c = CACHE.lock().unwrap();
    if let Some(s) = c.as_ref() {
        return s.clone();
    }
    let s: HashSet<String> = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    *c = Some(s.clone());
    s
}

fn save(s: HashSet<String>) {
    let mut v: Vec<&String> = s.iter().collect();
    v.sort();
    let _ = paths::write_atomic(&path(), &serde_json::to_vec(&v).unwrap_or_default());
    *CACHE.lock().unwrap() = Some(s);
}

pub fn set(paths: &[std::path::PathBuf], on: bool) {
    let mut s = all();
    for p in paths {
        let k = p.to_string_lossy().to_string();
        if on {
            s.insert(k);
        } else {
            s.remove(&k);
        }
    }
    save(s);
}

/// A file moved or was renamed in GalleryCtrl.
pub fn moved(from: &std::path::Path, to: &std::path::Path) {
    let mut s = all();
    if s.remove(&from.to_string_lossy().to_string()) {
        s.insert(to.to_string_lossy().to_string());
        save(s);
    }
}

