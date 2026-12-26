// SPDX-License-Identifier: GPL-3.0-only
//! GalleryCtrl's settings (AppSettings.kt), in ~/.config/galleryctrl/settings.json.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::data::paths;

/// Seconds away before the app lock asks again; -1 = only when the app restarts (LockTimeout).
pub const LOCK_TIMEOUTS: [i64; 6] = [0, 60, 300, 900, 3600, -1];
/// The Android names of [LOCK_TIMEOUTS], as the settings file has them.
pub const LOCK_NAMES: [&str; 6] = ["IMMEDIATELY", "MINUTE_1", "MINUTES_5", "MINUTES_15", "HOUR_1", "RESTART"];
/// Slideshow seconds per photo (SlideInterval S2, S4, S8).
pub const SLIDES: [u32; 3] = [2, 4, 8];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Photos per row, 2 to 6.
    pub columns: u32,
    pub on_this_day: bool,
    /// Seconds per photo in a slideshow.
    pub slide_seconds: u32,
    /// The vault asks for the app PIN (when the app lock is on).
    pub lock_vault: bool,
    pub lock_timeout: i64,
    /// Kept for settings files from Android (Linux has no such switches; see the README).
    pub hide_screenshots: bool,
    pub hide_recents: bool,
    /// Folders (ids) left out of Photos, Albums, search, On this day and duplicates.
    pub hidden_albums: Vec<i64>,
    /// Folders shown first in Albums, in this order.
    pub pinned_albums: Vec<i64>,
    /// Folders added to the library besides Pictures and Videos.
    pub extra_folders: Vec<String>,
    /// Pictures and Videos are in the library (the user can take them out).
    pub use_xdg_folders: bool,
    /// System, Light, Dark or Black.
    pub theme: String,
    /// "Colour from wallpaper" (on by default since Ctrl Island): the tones come from the phone's
    /// accent colour instead of GalleryCtrl's orange. A new key, so the old switch (off by default
    /// before, and always written) doesn't carry over.
    pub wallpaper_colour: bool,
    pub reduce_transparency: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            columns: 4,
            on_this_day: true,
            slide_seconds: 4,
            lock_vault: true,
            lock_timeout: 0,
            hide_screenshots: false,
            hide_recents: false,
            hidden_albums: vec![],
            pinned_albums: vec![],
            extra_folders: vec![],
            use_xdg_folders: true,
            theme: "system".into(),
            wallpaper_colour: true,
            reduce_transparency: false,
        }
    }
}

static CACHE: Mutex<Option<Settings>> = Mutex::new(None);

pub fn path() -> std::path::PathBuf {
    paths::config_dir().join("settings.json")
}

fn clean(mut s: Settings) -> Settings {
    s.columns = s.columns.clamp(2, 6);
    if !SLIDES.contains(&s.slide_seconds) {
        s.slide_seconds = 4;
    }
    if !LOCK_TIMEOUTS.contains(&s.lock_timeout) {
        s.lock_timeout = 0;
    }
    let mut seen = std::collections::HashSet::new();
    s.pinned_albums.retain(|x| seen.insert(*x));
    s
}

pub fn load() -> Settings {
    let mut c = CACHE.lock().unwrap();
    if let Some(s) = c.as_ref() {
        return s.clone();
    }
    let s: Settings = crate::intact::load(&path());
    let s = clean(s);
    *c = Some(s.clone());
    s
}

/// Saves a change; returns the settings after it. A failing disk drops the change from the file (which is said,
/// saved.rs) but never closes the app.
pub fn update(f: impl FnOnce(&mut Settings)) -> Settings {
    change(f).0
}

/// As [update], and whether it was saved.
pub fn change(f: impl FnOnce(&mut Settings)) -> (Settings, bool) {
    let mut s = load();
    f(&mut s);
    let s = clean(s);
    *CACHE.lock().unwrap() = Some(s.clone());
    let ok = crate::saved::json(&s, |b| crate::intact::write(&path(), b));
    (s, ok)
}

/// Back to the defaults ("Forgot PIN?"). False: the old ones are still there.
pub fn reset() -> bool {
    if !erase(&path()) {
        return false;
    }
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Settings::default());
    true
}

/// [file] and what was set aside of it are off the disk. False: something is still there.
fn erase(file: &std::path::Path) -> bool {
    let gone = std::fs::remove_file(file).is_ok() || file.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    gone && file.parent().is_none_or(crate::intact::forget)
}

pub fn lock_name(seconds: i64) -> &'static str {
    LOCK_TIMEOUTS.iter().position(|x| *x == seconds).map(|i| LOCK_NAMES[i]).unwrap_or("IMMEDIATELY")
}

pub fn lock_from_name(n: &str) -> Option<i64> {
    LOCK_NAMES.iter().position(|x| *x == n).map(|i| LOCK_TIMEOUTS[i])
}

#[cfg(test)]
mod reset_tests {
    use super::*;

    #[test]
    fn settings_that_cannot_be_deleted_are_told() {
        // (Root may do everything: this thread becomes a user without rights.)
        if unsafe { libc::geteuid() } == 0 {
            unsafe { libc::syscall(libc::SYS_setfsuid, 65534) };
        }
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("reset-gallery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("settings.json");
        std::fs::write(&f, "{}").unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(std::fs::write(d.join("x"), "x").is_err(), "the folder can be written, so this proves nothing");
        assert!(!erase(&f));
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(erase(&f) && !f.exists());
        // Nothing there is fine too.
        assert!(erase(&f));
        let _ = std::fs::remove_dir_all(&d);
    }
}
