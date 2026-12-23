// SPDX-License-Identifier: GPL-3.0-only
//! The private vault (Vault.kt): photos and videos moved here are encrypted inside GalleryCtrl's
//! own storage (~/.local/share/galleryctrl/vault), and the originals are deleted from the library
//! after you confirm.
//!
//! - Every file (`<id>.gcv`) has its own random AES-256 key, wrapped by the vault key in the
//!   keyring, and is encrypted in 64 KB pieces ([vaultformat]). Videos stream straight from the
//!   encrypted file (play and seek, no decrypted copy), and restoring copies piece by piece.
//! - Every entry has a small encrypted thumbnail (`<id>.thumb`), so the grid never decrypts the
//!   originals. The list of what's in the vault (`index.bin`) is encrypted too.
//! - Photos are decrypted in memory only. Deleting everything ("Forgot PIN?") deletes the key too.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use gtk::prelude::*;
use gtk::{gdk, glib};
use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::data::{keys, paths};
use crate::media::library::MediaItem;
use crate::media::vaultformat::{self, ChunkedReader};
use crate::media::{decode, video};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct VaultEntry {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub date: i64,
    pub size: u64,
    pub width: u32,
    pub height: u32,
}

impl VaultEntry {
    pub fn is_video(&self) -> bool {
        self.mime.starts_with("video/")
    }
}

const THUMB_PX: u32 = 384;

static ENTRIES: Mutex<Option<Vec<VaultEntry>>> = Mutex::new(None);
/// Adds, removes and restores happen one at a time.
static OP: Mutex<()> = Mutex::new(());

pub fn dir() -> PathBuf {
    let d = paths::files_dir().join("vault");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn chunked(id: &str) -> PathBuf {
    dir().join(format!("{id}.gcv"))
}
fn thumb_file(id: &str) -> PathBuf {
    dir().join(format!("{id}.thumb"))
}

/// What's in the vault; empty until [load] ran.
pub fn entries() -> Vec<VaultEntry> {
    ENTRIES.lock().unwrap().clone().unwrap_or_default()
}

/// Reads the encrypted index (worker thread). Without the key (keyring locked) it stays unread.
pub fn load() {
    let _op = OP.lock().unwrap_or_else(|e| e.into_inner());
    let index = dir().join("index.bin");
    // Half-written files from an add that was cut off.
    if let Ok(rd) = std::fs::read_dir(dir()) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().ends_with(".tmp") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let list = if index.exists() {
        let Some(key) = keys::get(false) else {
            sweep_thumbnails();
            return;
        };
        match std::fs::read(&index).ok().and_then(|b| vaultformat::open_sealed(&key, &b)).and_then(|b| serde_json::from_slice::<Vec<VaultEntry>>(&b).ok()) {
            Some(l) => l,
            None => {
                // Never overwrite an index that can't be read right now: keep it aside.
                let _ = std::fs::rename(&index, dir().join(format!("index.unreadable-{}.bin", paths::now_ms())));
                vec![]
            }
        }
    } else {
        vec![]
    };
    *ENTRIES.lock().unwrap() = Some(list);
    crate::events::send(crate::events::Event::Vault);
    sweep_thumbnails();
}

/// Once per run, when the vault's list was looked for: removes thumbnails in the shared store
/// (~/.cache/thumbnails) of files that are gone. Earlier versions left readable thumbnails there
/// of photos moved into the vault; this clears them, and whatever another program's delete left.
/// On a thread of its own, so nothing waits for it.
fn sweep_thumbnails() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if cfg!(test) || DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let names = entries().into_iter().map(|e| e.name).collect();
    let roots = crate::media::library::roots();
    std::thread::spawn(move || crate::media::thumbs::sweep(&roots, &names));
}

fn save(key: &[u8; 32], list: Vec<VaultEntry>) -> std::io::Result<()> {
    let sealed = vaultformat::seal(key, &serde_json::to_vec(&list).unwrap_or_default());
    paths::write_atomic(&dir().join("index.bin"), &sealed)?;
    *ENTRIES.lock().unwrap() = Some(list);
    crate::events::send(crate::events::Event::Vault);
    Ok(())
}

fn new_id() -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

fn write_thumb(key: &[u8; 32], id: &str, t: &gdk::Texture) {
    let png = t.save_to_png_bytes();
    let _ = vaultformat::write_file(&thumb_file(id), key, |w| w.write_all(&png));
}

/// Encrypts copies of [items] into the vault, each with an encrypted thumbnail. Returns the items
/// stored (their originals are deleted next). Worker thread.
pub fn add(items: &[MediaItem]) -> Vec<MediaItem> {
    let _op = OP.lock().unwrap_or_else(|e| e.into_inner());
    let Some(key) = keys::get(true) else { return vec![] };
    if ENTRIES.lock().unwrap().is_none() {
        drop(_op);
        load();
        return add(items);
    }
    let mut list = entries();
    let mut done = vec![];
    for i in items {
        if CLOSED.load(Ordering::SeqCst) {
            return vec![];
        }
        let id = new_id();
        let ok = vaultformat::write_file(&chunked(&id), &key, |w| {
            let mut f = std::fs::File::open(&i.path)?;
            std::io::copy(&mut f, w).map(|_| ())
        });
        if ok.is_err() {
            let _ = std::fs::remove_file(chunked(&id));
            continue;
        }
        if let Some(t) = crate::media::thumbs::load_private(&i.path, i.mime, i.mtime, THUMB_PX) {
            write_thumb(&key, &id, &t);
        }
        list.push(VaultEntry { id, name: i.name.clone(), mime: i.mime.to_string(), date: i.date, size: i.size, width: i.width, height: i.height });
        done.push(i.clone());
    }
    if CLOSED.load(Ordering::SeqCst) || !done.is_empty() && save(&key, list).is_err() {
        return vec![];
    }
    done
}

/// A reader of [e]'s plaintext (videos stream from it).
pub fn reader(e: &VaultEntry) -> Option<ChunkedReader> {
    let key = keys::get(false)?;
    ChunkedReader::open(&chunked(&e.id), &key).ok()
}

/// A photo from the vault, decrypted in memory, at most [max_edge] on its longer side.
pub fn image(e: &VaultEntry, max_edge: u32) -> Option<gdk::Texture> {
    let bytes = reader(e)?.read_all().ok()?;
    decode::load(decode::Source::Bytes(glib::Bytes::from_owned(bytes)), max_edge).ok()
}

/// The decrypted bytes of a photo, for animations.
pub fn bytes(e: &VaultEntry) -> Option<glib::Bytes> {
    Some(glib::Bytes::from_owned(reader(e)?.read_all().ok()?))
}

/// The small thumbnail, from the encrypted thumbnail file (made from the file when missing).
pub fn thumbnail(e: &VaultEntry) -> Option<gdk::Texture> {
    let key = keys::get(false)?;
    if let Some(t) = ChunkedReader::open(&thumb_file(&e.id), &key).and_then(|mut r| r.read_all()).ok().and_then(|b| gdk::Texture::from_bytes(&glib::Bytes::from_owned(b)).ok()) {
        return Some(t);
    }
    let t = if e.is_video() {
        let r = reader(e)?;
        video::frame(&video::Src::Vault(std::sync::Arc::new(Mutex::new(r))), THUMB_PX)
    } else {
        image(e, THUMB_PX)
    }?;
    if entries().iter().any(|x| x.id == e.id) {
        write_thumb(&key, &e.id, &t);
    }
    Some(t)
}

/// Where restored items go: Pictures/GalleryCtrl or Videos/GalleryCtrl.
fn restore_dir(video: bool) -> PathBuf {
    if let Ok(v) = crate::test_env("GALLERYCTRL_LIBRARY") {
        if let Some(first) = v.split(':').find(|s| !s.is_empty()) {
            return PathBuf::from(first).join("GalleryCtrl");
        }
    }
    let d = if video { glib::UserDirectory::Videos } else { glib::UserDirectory::Pictures };
    glib::user_special_dir(d).unwrap_or_else(|| glib::home_dir().join(if video { "Videos" } else { "Pictures" })).join("GalleryCtrl")
}

/// Puts an entry back in the library and removes it from the vault, piece by piece straight from
/// the encrypted file. False if it failed: the entry stays and nothing half-written is left.
pub fn restore(e: &VaultEntry) -> bool {
    let dest = restore_dir(e.is_video());
    if std::fs::create_dir_all(&dest).is_err() {
        return false;
    }
    let name = crate::media::edits::clean(&e.name, 255).unwrap_or_else(|| format!("restored.{}", e.mime.split('/').nth(1).unwrap_or("bin")));
    let to = crate::media::edits::free_name(&dest, &name);
    let tmp = dest.join(format!(".{name}.galleryctrl-part"));
    let ok = (|| -> std::io::Result<()> {
        let mut r = reader(e).ok_or_else(|| std::io::Error::other("no key"))?;
        let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        r.copy_to(&mut f)?;
        let f = f.into_inner().map_err(|x| x.into_error())?;
        let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(e.date.max(0) as u64));
        f.sync_all()?;
        std::fs::rename(&tmp, &to)
    })();
    if ok.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    remove(e);
    true
}

/// Deletes one entry for good.
pub fn remove(e: &VaultEntry) {
    let _op = OP.lock().unwrap_or_else(|x| x.into_inner());
    let Some(key) = keys::get(false) else { return };
    let _ = std::fs::remove_file(chunked(&e.id));
    let _ = std::fs::remove_file(thumb_file(&e.id));
    let _ = save(&key, entries().into_iter().filter(|x| x.id != e.id).collect());
}

/// Writes a password-protected copy of everything in the vault to [dest] ([vaultexport]); the
/// vault itself is left as it is. Returns the number of items written. [progress] gets (done, total).
pub fn export_to(dest: &std::path::Path, password: &str, progress: &dyn Fn(usize, usize)) -> std::io::Result<usize> {
    use crate::media::vaultexport::{Details, Writer};
    let _op = OP.lock().unwrap_or_else(|x| x.into_inner());
    let key = keys::get(false).ok_or_else(|| std::io::Error::other("no key"))?;
    let list = entries();
    let tmp = dest.with_extension("gcvault.part");
    let r = (|| {
        let mut w = Writer::create(&tmp, password)?;
        for (i, e) in list.iter().enumerate() {
            progress(i, list.len());
            let thumb = ChunkedReader::open(&thumb_file(&e.id), &key).and_then(|mut r| r.read_all()).unwrap_or_default();
            let mut r = ChunkedReader::open(&chunked(&e.id), &key)?;
            let d = Details { name: e.name.clone(), mime: e.mime.clone(), date: e.date, size: r.size, width: e.width, height: e.height };
            w.add(&d, &thumb, |out| r.copy_to(out).map(|_| ()))?;
        }
        let n = w.finish()?;
        std::fs::rename(&tmp, dest)?;
        Ok(n as usize)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Adds everything from a vault export to the vault. What is already there (same name, size and
/// date) is left alone; the export file isn't changed.
pub fn import_from(src: &std::path::Path, password: &str, progress: &dyn Fn(usize)) -> Result<crate::media::vaultexport::Imported, crate::media::vaultexport::ImportError> {
    use crate::media::vaultexport::{ImportError, Imported, Next, Reader};
    if ENTRIES.lock().unwrap().is_none() {
        load();
    }
    let _op = OP.lock().unwrap_or_else(|x| x.into_inner());
    let mut r = Reader::open(src, password)?;
    // The password is checked on the first record before the vault's key is made or asked for.
    let mut next = r.next()?;
    let key = keys::get(true).ok_or_else(|| ImportError::Io("no key".into()))?;
    let _ = std::fs::create_dir_all(dir());
    if CLOSED.load(Ordering::SeqCst) {
        return Err(ImportError::Io("closed".into()));
    }
    let mut list = entries();
    let mut res = Imported::default();
    let mut seen = 0u64;
    loop {
        match next {
            Next::Entry(e) => {
                seen += 1;
                progress(seen as usize);
                let d = &e.details;
                if list.iter().any(|x| x.name == d.name && x.size == d.size && x.date == d.date) {
                    res.already += 1;
                } else {
                    let id = new_id();
                    let scratch = dir().join(format!("{id}.import.tmp"));
                    let ok = vaultformat::write_file(&chunked(&id), &key, |w| r.copy_entry(&e, &scratch, w));
                    if ok.is_err() {
                        let _ = std::fs::remove_file(chunked(&id));
                        res.damaged += 1;
                    } else {
                        if !e.thumbnail.is_empty() {
                            let _ = vaultformat::write_file(&thumb_file(&id), &key, |w| w.write_all(&e.thumbnail));
                        }
                        list.push(VaultEntry { id, name: d.name.clone(), mime: d.mime.clone(), date: d.date, size: d.size, width: d.width, height: d.height });
                        res.added += 1;
                        // Kept as it goes, so nothing brought in is lost if the app is closed half-way.
                        save(&key, list.clone()).map_err(|x| ImportError::Io(x.to_string()))?;
                    }
                }
            }
            Next::End(n) => {
                res.complete = n == seen;
                break;
            }
            Next::CutOff => break,
        }
        next = match r.next() {
            Ok(n) => n,
            // A damaged record in the middle: what came before it is kept.
            Err(_) => break,
        };
    }
    Ok(res)
}

/// "Forgot PIN?" is emptying the vault: what was still being added stays in the library.
static CLOSED: AtomicBool = AtomicBool::new(false);

/// After [delete_all]: the vault takes files again.
pub fn open_again() {
    CLOSED.store(false, Ordering::SeqCst);
}

/// Deletes every file in the vault and its key: what's left on disk can't be decrypted any more.
/// False when a file is still there. Nothing is added until [open_again].
pub fn delete_all() -> bool {
    CLOSED.store(true, Ordering::SeqCst);
    let _op = OP.lock().unwrap_or_else(|x| x.into_inner());
    if let Ok(rd) = std::fs::read_dir(dir()) {
        for e in rd.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    if let Ok(d) = std::fs::File::open(dir()) {
        let _ = d.sync_all();
    }
    let empty = std::fs::read_dir(dir()).is_ok_and(|mut d| d.next().is_none());
    if !empty {
        CLOSED.store(false, Ordering::SeqCst);
        return false;
    }
    keys::delete();
    *ENTRIES.lock().unwrap() = Some(vec![]);
    crate::events::send(crate::events::Event::Vault);
    true
}


#[cfg(test)]
mod tests {
    use super::*;

    /// The vault's folder and list are per process: one vault test at a time.
    static ONE: Mutex<()> = Mutex::new(());

    /// Moves synthetic photos and a video into a test vault and back (GALLERYCTRL_TEST_LIB).
    #[test]
    fn add_view_restore() {
        let Ok(lib) = crate::test_env("GALLERYCTRL_TEST_LIB") else { return };
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        *ENTRIES.lock().unwrap() = None;
        let tmp = std::env::temp_dir().join(format!("gc-vault-{}", std::process::id()));
        let work = tmp.join("lib");
        std::fs::create_dir_all(&work).unwrap();
        for f in ["Camera/IMG_0003.jpg", "Videos/clip.mp4", "Animations/spin.gif"] {
            std::fs::copy(std::path::Path::new(&lib).join(f), work.join(std::path::Path::new(f).file_name().unwrap())).unwrap();
        }
        unsafe {
            std::env::set_var("GALLERYCTRL_DATA", tmp.join("data"));
            std::env::set_var("GALLERYCTRL_LIBRARY", &work);
            std::env::set_var("XDG_CACHE_HOME", tmp.join("cache"));
        }
        load();
        let items = crate::media::library::folder_items(&work);
        assert_eq!(items.len(), 3);
        let stored = add(&items);
        assert_eq!(stored.len(), 3);
        let e = entries();
        assert_eq!(e.len(), 3);
        // The index is encrypted: no names in it.
        let index = std::fs::read(dir().join("index.bin")).unwrap();
        assert!(crate::media::meta::find(&index, b"IMG_0003").is_none());
        *ENTRIES.lock().unwrap() = None;
        load();
        assert_eq!(entries().len(), 3);
        for x in entries() {
            assert!(thumbnail(&x).is_some(), "thumb {}", x.name);
            let mut r = reader(&x).unwrap();
            assert_eq!(r.read_all().unwrap(), std::fs::read(work.join(&x.name)).unwrap());
        }
        let photo = entries().into_iter().find(|x| x.name == "IMG_0003.jpg").unwrap();
        assert!(image(&photo, 512).is_some());
        assert!(restore(&photo));
        assert_eq!(std::fs::read(work.join("GalleryCtrl/IMG_0003.jpg")).unwrap(), std::fs::read(work.join("IMG_0003.jpg")).unwrap());
        assert_eq!(entries().len(), 2);
        let clip = entries().into_iter().find(|x| x.is_video()).unwrap();
        let r = std::sync::Arc::new(Mutex::new(reader(&clip).unwrap()));
        assert!(video::frame(&video::Src::Vault(r), 128).is_some(), "video from the encrypted file");
        delete_all();
        assert!(entries().is_empty());
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// A vault goes into a password-protected file and comes back from it on an emptied vault.
    #[test]
    fn export_and_bring_back() {
        use crate::media::vaultexport::ImportError;
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        *ENTRIES.lock().unwrap() = None;
        let tmp = std::env::temp_dir().join(format!("gc-vault-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        unsafe { std::env::set_var("GALLERYCTRL_DATA", tmp.join("data")) };
        load();
        let key = keys::get(true).unwrap();
        let contents: Vec<(&str, Vec<u8>)> = vec![("beach.jpg", b"jpeg bytes of the beach".to_vec()), ("clip.mp4", (0..150_000u32).map(|i| (i % 253) as u8).collect())];
        let mut list = vec![];
        for (k, (name, body)) in contents.iter().enumerate() {
            let id = new_id();
            vaultformat::write_file(&chunked(&id), &key, |w| w.write_all(body)).unwrap();
            vaultformat::write_file(&thumb_file(&id), &key, |w| w.write_all(format!("thumb {name}").as_bytes())).unwrap();
            list.push(VaultEntry { id, name: name.to_string(), mime: if k == 0 { "image/jpeg" } else { "video/mp4" }.into(), date: 1_766_000_000_000 + k as i64, size: body.len() as u64, width: 40, height: 30 });
        }
        save(&key, list.clone()).unwrap();
        let file = tmp.join("copy.gcvault");
        assert_eq!(export_to(&file, "a long password", &|_, _| {}).unwrap(), 2);
        assert_eq!(entries().len(), 2, "the vault is left as it is");
        let raw = std::fs::read(&file).unwrap();
        assert!(crate::media::meta::find(&raw, b"beach").is_none() && crate::media::meta::find(&raw, b"jpeg bytes").is_none());
        // Bringing it into the same vault adds nothing twice.
        let r = import_from(&file, "a long password", &|_| {}).unwrap();
        assert_eq!((r.added, r.already, r.damaged, r.complete), (0, 2, 0, true));
        // An emptied vault gets everything back.
        for e in entries() {
            let _ = std::fs::remove_file(chunked(&e.id));
            let _ = std::fs::remove_file(thumb_file(&e.id));
        }
        save(&key, vec![]).unwrap();
        assert_eq!(import_from(&file, "another password", &|_| {}).err(), Some(ImportError::WrongPassword));
        assert!(entries().is_empty(), "a wrong password changes nothing");
        let r = import_from(&file, "a long password", &|_| {}).unwrap();
        assert_eq!((r.added, r.already, r.damaged, r.complete), (2, 0, 0, true));
        *ENTRIES.lock().unwrap() = None;
        load();
        let back = entries();
        assert_eq!(back.len(), 2);
        for (e, (old, (name, body))) in back.iter().zip(list.iter().zip(contents.iter())) {
            assert_eq!((e.name.as_str(), e.mime.as_str(), e.date, e.size, e.width, e.height), (*name, old.mime.as_str(), old.date, old.size, 40, 30));
            assert_eq!(&reader(e).unwrap().read_all().unwrap(), body);
            assert_eq!(ChunkedReader::open(&thumb_file(&e.id), &key).unwrap().read_all().unwrap(), format!("thumb {name}").into_bytes());
        }
        assert!(!std::fs::read_dir(dir()).unwrap().flatten().any(|f| f.file_name().to_string_lossy().ends_with(".tmp")), "no scratch files left");
        // A cut-off export gives back what is whole and says so.
        std::fs::write(&file, &raw[..raw.len() - 30]).unwrap();
        save(&key, vec![]).unwrap();
        let r = import_from(&file, "a long password", &|_| {}).unwrap();
        assert_eq!((r.added, r.complete), (2, false));
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The files in the thumbnail store that belong to [items] (other tests use the store too).
    fn store_files(items: &[MediaItem]) -> Vec<PathBuf> {
        fn walk(d: &std::path::Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                if e.path().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
            }
        }
        let names: Vec<String> = items.iter().map(|i| format!("{}.png", crate::media::thumbs::md5_hex(video::uri(&i.path).as_bytes()))).collect();
        let mut out = vec![];
        walk(&crate::media::thumbs::store_dir(), &mut out);
        out.retain(|p| names.iter().any(|n| p.file_name().unwrap().to_string_lossy() == *n));
        out
    }

    /// Nothing of a vault item stays readable outside the vault: its thumbnails in the shared
    /// store (ours and other programs', every size) go with the original, and the thumbnail the
    /// vault makes for itself never passes through the store.
    #[test]
    fn no_plain_thumbnails_left() {
        let Ok(lib) = crate::test_env("GALLERYCTRL_TEST_LIB") else { return };
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        *ENTRIES.lock().unwrap() = None;
        let tmp = std::env::temp_dir().join(format!("gc-vault-leak-{}", std::process::id()));
        let work = tmp.join("lib");
        std::fs::create_dir_all(&work).unwrap();
        for f in ["Camera/IMG_0003.jpg", "Camera/IMG_0004.jpg", "Videos/clip.mp4"] {
            std::fs::copy(std::path::Path::new(&lib).join(f), work.join(std::path::Path::new(f).file_name().unwrap())).unwrap();
        }
        unsafe {
            std::env::set_var("GALLERYCTRL_DATA", tmp.join("data"));
            std::env::set_var("GALLERYCTRL_LIBRARY", &work);
            std::env::set_var("XDG_CACHE_HOME", tmp.join("cache"));
        }
        load();
        let items = crate::media::library::folder_items(&work);
        assert_eq!(items.len(), 3);
        // The grid showed them (128 and 256), and a file manager made its own (xx-large, a failed one).
        for i in &items {
            for px in [128, 256] {
                assert!(crate::media::thumbs::load_blocking(&i.path, i.mime, i.mtime, px).is_some());
            }
            let name = format!("{}.png", crate::media::thumbs::md5_hex(video::uri(&i.path).as_bytes()));
            for d in ["xx-large", "fail/gnome-thumbnail-factory"] {
                let d = crate::media::thumbs::store_dir().join(d);
                std::fs::create_dir_all(&d).unwrap();
                std::fs::write(d.join(&name), b"x").unwrap();
            }
        }
        assert_eq!(store_files(&items).len(), 12);
        let keep = items.iter().find(|i| i.name == "IMG_0004.jpg").unwrap().clone();
        let moved: Vec<_> = items.iter().filter(|i| i.name != keep.name).cloned().collect();
        let stored = add(&moved);
        assert_eq!(stored.len(), 2);
        // Adding made no new plain thumbnail (the vault's own is encrypted).
        assert_eq!(store_files(&items).len(), 12);
        for i in &stored {
            crate::media::edits::wipe_or_delete(&i.path);
        }
        // Only the photo that stayed in the library still has thumbnails.
        assert_eq!(store_files(&stored).len(), 0);
        assert_eq!(store_files(&[keep]).len(), 4);
        for x in entries() {
            assert!(thumbnail(&x).is_some());
        }
        delete_all();
        std::fs::remove_dir_all(&tmp).ok();
    }
}
