// SPDX-License-Identifier: GPL-3.0-only
//! Move, copy, rename and delete (Edits.kt, Actions.kt). Deleting is for good: there is no trash
//! bin, so nothing lingers in a hidden folder. Copies keep the photo's date; a copy is written
//! under a temporary name first, so a failed copy never shows up half-written.

use std::path::{Path, PathBuf};

/// Checks for folder and file names typed in GalleryCtrl (FolderNames).
pub fn clean(name: &str, max: usize) -> Option<String> {
    let t = name.trim();
    if t.is_empty() || t.chars().count() > max || t == "." || t == ".." || t.starts_with('.') {
        return None;
    }
    if t.chars().any(|c| c == '/' || c == '\\' || c == '\0' || (c as u32) < 0x20) {
        return None;
    }
    Some(t.to_string())
}

/// Where new folders go: in Pictures (Android allows both photos and videos there).
pub fn new_folder_parent() -> PathBuf {
    if let Ok(v) = crate::test_env("GALLERYCTRL_LIBRARY") {
        if let Some(first) = v.split(':').find(|s| !s.is_empty()) {
            return PathBuf::from(first);
        }
    }
    gtk::glib::user_special_dir(gtk::glib::UserDirectory::Pictures).unwrap_or_else(|| gtk::glib::home_dir().join("Pictures"))
}

pub fn new_folder_path(name: &str) -> Option<PathBuf> {
    clean(name, 80).map(|n| new_folder_parent().join(n))
}

/// The new full file name: [base] plus the old file's extension (which can't be changed here).
pub fn with_extension(base: &str, old: &str) -> Option<String> {
    let b = clean(base, 120)?;
    match old.rfind('.') {
        Some(i) if i > 0 => Some(format!("{b}.{}", &old[i + 1..])),
        _ => Some(b),
    }
}

pub fn base_name(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

pub fn extension(name: &str) -> Option<&str> {
    match name.rfind('.') {
        Some(i) if i > 0 => Some(&name[i + 1..]),
        _ => None,
    }
}

/// A free name in [dir] for [name]: "name.jpg", then "name (1).jpg", as Android does.
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (b, e) = (base_name(name), extension(name).map(|e| format!(".{e}")).unwrap_or_default());
    (1..).map(|i| dir.join(format!("{b} ({i}){e}"))).find(|p| !p.exists()).unwrap()
}

/// Moves [from] into [dir]; the new path.
pub fn move_to(from: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    if from.parent() == Some(dir) {
        return Ok(from.to_path_buf());
    }
    std::fs::create_dir_all(dir)?;
    let to = free_name(dir, &from.file_name().unwrap_or_default().to_string_lossy());
    match std::fs::rename(from, &to) {
        Ok(()) => {}
        // Another disk: copy, then remove the original.
        Err(_) => {
            copy_to(from, dir).and_then(|c| {
                std::fs::rename(&c, &to)?;
                std::fs::remove_file(from)
            })?;
        }
    }
    crate::data::favourites::moved(from, &to);
    crate::media::thumbs::forget_file(from);
    Ok(to)
}

/// Copies [from] into [dir] as a new file, keeping its time; the copy's path.
pub fn copy_to(from: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = from.file_name().unwrap_or_default().to_string_lossy().to_string();
    let to = free_name(dir, &name);
    let tmp = dir.join(format!(".{name}.galleryctrl-part"));
    let r = (|| {
        std::fs::copy(from, &tmp)?;
        let f = std::fs::File::options().write(true).open(&tmp)?;
        if let Ok(m) = std::fs::metadata(from).and_then(|m| m.modified()) {
            let _ = f.set_modified(m);
        }
        f.sync_all()?;
        std::fs::rename(&tmp, &to)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.map(|_| to)
}

/// Renames one file; [new_name] is the full name with its extension. Refuses to overwrite.
pub fn rename(from: &Path, new_name: &str) -> std::io::Result<PathBuf> {
    let to = from.with_file_name(new_name);
    if to == from {
        return Ok(to);
    }
    if to.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "exists"));
    }
    std::fs::rename(from, &to)?;
    crate::data::favourites::moved(from, &to);
    crate::media::thumbs::forget_file(from);
    Ok(to)
}

/// Deletes for good.
pub fn delete(p: &Path) -> std::io::Result<()> {
    std::fs::remove_file(p)?;
    crate::media::thumbs::forget_file(p);
    crate::data::favourites::set(&[p.to_path_buf()], false);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(clean("  Holiday ", 80).as_deref(), Some("Holiday"));
        assert_eq!(clean("a/b", 80), None);
        assert_eq!(clean(".hidden", 80), None);
        assert_eq!(clean("..", 80), None);
        assert_eq!(with_extension("beach", "IMG_1.JPG").as_deref(), Some("beach.JPG"));
        assert_eq!(with_extension("x", ".profile").as_deref(), Some("x"));
        assert_eq!(base_name("a.b.jpg"), "a.b");
        let d = std::env::temp_dir().join(format!("gc-edits-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.jpg"), b"1").unwrap();
        assert_eq!(free_name(&d, "a.jpg"), d.join("a (1).jpg"));
        let c = copy_to(&d.join("a.jpg"), &d.join("sub")).unwrap();
        assert_eq!(std::fs::read(&c).unwrap(), b"1");
        std::fs::remove_dir_all(&d).unwrap();
    }
}

/// The original of something moved into the vault: deleted for good.
pub fn wipe_or_delete(p: &Path) {
    if delete(p).is_err() {
        let _ = std::fs::remove_file(p);
    }
    // Also when the file was gone already: nothing of it stays readable.
    if !p.exists() {
        crate::media::thumbs::forget_file(p);
        crate::data::favourites::set(&[p.to_path_buf()], false);
    }
}
