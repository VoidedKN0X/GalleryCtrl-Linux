// SPDX-License-Identifier: GPL-3.0-only
//! Where GalleryCtrl keeps things. The vault, the favourites list and the app lock's state live in
//! ~/.local/share/galleryctrl (Android's filesDir, readable only by you); settings live in
//! ~/.config/galleryctrl. GALLERYCTRL_DATA points both elsewhere (tests and checks on a device).

use std::path::{Path, PathBuf};

fn ensure(p: PathBuf) -> PathBuf {
    let _ = std::fs::create_dir_all(&p);
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700));
    p
}

/// Private app storage.
pub fn files_dir() -> PathBuf {
    if let Ok(d) = crate::test_env("GALLERYCTRL_DATA") {
        return ensure(PathBuf::from(d));
    }
    ensure(gtk::glib::user_data_dir().join("galleryctrl"))
}

pub fn config_dir() -> PathBuf {
    if let Ok(d) = crate::test_env("GALLERYCTRL_DATA") {
        return ensure(PathBuf::from(d).join("config"));
    }
    ensure(gtk::glib::user_config_dir().join("galleryctrl"))
}

/// Writes through a temporary file, a sync and a rename, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_file_name(format!("{}.tmp", path.file_name().and_then(|n| n.to_str()).unwrap_or("file")));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}
