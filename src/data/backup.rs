// SPDX-License-Identifier: GPL-3.0-only
//! A GalleryCtrl settings file (SettingsBackup.kt), the same JSON as the Android app's: only
//! switches and choices, never the PIN, keys, the vault or photos. Every field is optional, so a
//! file from an older or newer version restores what it can. Privacy settings only get stricter.

use serde::{Deserialize, Serialize};

use crate::data::settings::{self, Settings, LOCK_TIMEOUTS};

pub const FORMAT: &str = "galleryctrl-settings";
pub const VERSION: i32 = 1;
pub const MAX_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct BackupFolder {
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Backup {
    pub format: String,
    pub version: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_this_day: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slide_interval: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_vault: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_timeout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_screenshots: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_recents: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden_folders: Option<Vec<BackupFolder>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned_folders: Option<Vec<BackupFolder>>,
}

impl Default for Backup {
    fn default() -> Self {
        Backup { format: FORMAT.into(), version: VERSION, app_version: None, created_at: None, columns: None, on_this_day: None, slide_interval: None, lock_vault: None, lock_timeout: None, hide_screenshots: None, hide_recents: None, hidden_folders: None, pinned_folders: None }
    }
}

#[derive(Debug, PartialEq)]
pub enum BackupError {
    NotValid,
    TooNew,
}

/// [names] gives a folder's name for its id, for the file (ids alone mean nothing to a person).
pub fn export(s: &Settings, names: &dyn Fn(i64) -> Option<String>, now: &str) -> String {
    let mut hidden = s.hidden_albums.clone();
    hidden.sort();
    let b = Backup {
        app_version: Some(env!("CARGO_PKG_VERSION").into()),
        created_at: Some(now.into()),
        columns: Some(s.columns as i64),
        on_this_day: Some(s.on_this_day),
        slide_interval: Some(format!("S{}", s.slide_seconds)),
        lock_vault: Some(s.lock_vault),
        lock_timeout: Some(settings::lock_name(s.lock_timeout).into()),
        hide_screenshots: Some(s.hide_screenshots),
        hide_recents: Some(s.hide_recents),
        hidden_folders: Some(hidden.iter().map(|id| BackupFolder { id: *id, name: names(*id).unwrap_or_default() }).collect()),
        pinned_folders: Some(s.pinned_albums.iter().map(|id| BackupFolder { id: *id, name: names(*id).unwrap_or_default() }).collect()),
        ..Backup::default()
    };
    serde_json::to_string_pretty(&b).unwrap_or_default()
}

pub fn parse(text: &str) -> Result<Backup, BackupError> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|_| BackupError::NotValid)?;
    if v.get("format").and_then(|f| f.as_str()) != Some(FORMAT) {
        return Err(BackupError::NotValid);
    }
    let b: Backup = serde_json::from_value(v).map_err(|_| BackupError::NotValid)?;
    if b.version > VERSION {
        return Err(BackupError::TooNew);
    }
    Ok(b)
}

/// Whether [a] asks again at least as soon as [b] ("only after a restart" is the longest).
fn stricter(a: i64, b: i64) -> bool {
    let rank = |x: i64| LOCK_TIMEOUTS.iter().position(|y| *y == x).unwrap_or(0);
    rank(a) <= rank(b)
}

/// [b] restored over [cur]: library settings and folders are replaced; privacy only gets stricter.
pub fn apply(b: &Backup, cur: &Settings) -> Settings {
    let mut s = cur.clone();
    if let Some(c) = b.columns.filter(|c| (2..=6).contains(c)) {
        s.columns = c as u32;
    }
    if let Some(v) = b.on_this_day {
        s.on_this_day = v;
    }
    if let Some(v) = b.slide_interval.as_deref().and_then(|n| n.strip_prefix('S')).and_then(|n| n.parse::<u32>().ok()).filter(|n| settings::SLIDES.contains(n)) {
        s.slide_seconds = v;
    }
    s.lock_vault = cur.lock_vault || b.lock_vault == Some(true);
    if let Some(t) = b.lock_timeout.as_deref().and_then(settings::lock_from_name) {
        if stricter(t, cur.lock_timeout) {
            s.lock_timeout = t;
        }
    }
    s.hide_screenshots = cur.hide_screenshots || b.hide_screenshots == Some(true);
    s.hide_recents = cur.hide_recents || b.hide_recents == Some(true);
    if let Some(h) = &b.hidden_folders {
        s.hidden_albums = h.iter().map(|f| f.id).collect();
    }
    if let Some(p) = &b.pinned_folders {
        let mut seen = std::collections::HashSet::new();
        s.pinned_albums = p.iter().map(|f| f.id).filter(|id| seen.insert(*id)).collect();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_stricter_only() {
        let mut s = Settings::default();
        s.columns = 3;
        s.slide_seconds = 8;
        s.hidden_albums = vec![5, 2];
        s.pinned_albums = vec![9];
        s.lock_timeout = 300;
        let text = export(&s, &|id| Some(format!("F{id}")), "2026-01-02T10:00:00+01:00");
        let b = parse(&text).unwrap();
        assert_eq!(b.hidden_folders.as_ref().unwrap()[0], BackupFolder { id: 2, name: "F2".into() });
        let mut cur = Settings::default();
        cur.lock_timeout = 60;
        cur.lock_vault = false;
        let back = apply(&b, &cur);
        assert_eq!(back.columns, 3);
        assert_eq!(back.slide_seconds, 8);
        assert_eq!(back.pinned_albums, vec![9]);
        // A file never makes "Lock again" wait longer, never turns the vault PIN off.
        assert_eq!(back.lock_timeout, 60);
        assert!(back.lock_vault);
    }

    #[test]
    fn android_file() {
        let text = r#"{"format":"galleryctrl-settings","version":1,"columns":9,"slideInterval":"S2","lockTimeout":"RESTART","hideScreenshots":true,"unknown":1}"#;
        let s = apply(&parse(text).unwrap(), &Settings::default());
        assert_eq!(s.columns, 4);
        assert_eq!(s.slide_seconds, 2);
        assert_eq!(s.lock_timeout, 0);
        assert!(s.hide_screenshots);
        assert_eq!(parse("{}"), Err(BackupError::NotValid));
        assert_eq!(parse(r#"{"format":"galleryctrl-settings","version":2}"#), Err(BackupError::TooNew));
    }
}
