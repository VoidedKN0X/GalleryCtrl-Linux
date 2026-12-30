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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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

fn index() -> PathBuf {
    dir().join("index.bin")
}

/// The vault's files: when each was written, and its id. Err: that can't be told now.
fn files() -> std::io::Result<Vec<(i64, String)>> {
    let mut l = vec![];
    for e in std::fs::read_dir(dir())? {
        let e = e?;
        let Some(id) = e.file_name().to_string_lossy().strip_suffix(".gcv").map(str::to_string) else { continue };
        let when = e.metadata()?.modified()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        l.push((when, id));
    }
    l.sort();
    Ok(l)
}

/// There is no vault yet: no list, and no files either. Only then may a key be made or an empty list be saved:
/// files without a list are photos nobody else has.
pub fn new_vault() -> bool {
    index().symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) && files().is_ok_and(|f| f.is_empty())
}

/// There is a vault, but it can't be opened now: nothing is changed in it, and it isn't called empty.
pub fn shut() -> bool {
    ENTRIES.lock().unwrap().is_none() && !new_vault()
}

/// The vault is [shut] because the keyring no longer has its key.
pub fn key_lost() -> bool {
    shut() && keys::none_there()
}

/// Files in the vault that can be read but not opened. They stay where they are.
static DAMAGED: AtomicUsize = AtomicUsize::new(0);
/// The list was gone, and was made again from the files (in this run).
static NAMES_LOST: AtomicBool = AtomicBool::new(false);

pub fn damaged_files() -> usize {
    DAMAGED.load(Ordering::SeqCst)
}

pub fn names_lost() -> bool {
    NAMES_LOST.load(Ordering::SeqCst)
}

/// Reads the encrypted index (worker thread). The vault stays [shut] without the key (keyring locked), with
/// one that opens neither the index nor anything else in the vault (that is another key, not a damaged list),
/// and while something in it can't be read.
pub fn load() {
    let _op = OP.lock().unwrap_or_else(|e| e.into_inner());
    load_now();
}

/// [load], for who has [OP] already.
fn load_now() {
    // Half-written files from an add that was cut off.
    if let Ok(rd) = std::fs::read_dir(dir()) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().ends_with(".tmp") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    // (A list that is known already stays: it is newer than nothing.)
    if let Some(list) = if new_vault() { Some(vec![]) } else { read_list() } {
        *ENTRIES.lock().unwrap() = Some(list);
    }
    crate::events::send(crate::events::Event::Vault);
    sweep_thumbnails();
}

fn read_list() -> Option<Vec<VaultEntry>> {
    let key = keys::get(false)?;
    let index = index();
    let saved = crate::intact::bytes(&index).ok()?;
    let list = saved.as_ref().and_then(|b| vaultformat::open_sealed(&key, b)).and_then(|b| serde_json::from_slice::<Vec<VaultEntry>>(&b).ok());
    if let Some(mut l) = list {
        settle(&l);
        // An entry whose file is really gone shows nothing. One that can't be read now stays.
        let gone = |p: PathBuf| p.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        l.retain(|e| !(gone(chunked(&e.id)) && gone(leaving(&e.id))));
        // (What isn't in the list but opens was being added when GalleryCtrl stopped: the library still has it.)
        if let Ok((lost, damaged, _)) = look(&key, |id| !l.iter().any(|e| e.id == id)) {
            DAMAGED.store(damaged, Ordering::SeqCst);
            // With an earlier list set aside, it may be from that one: it comes back.
            let old = if lost.is_empty() { vec![] } else { lists_aside() };
            if !old.is_empty() {
                let names: Vec<VaultEntry> = old.iter().filter_map(|p| std::fs::read(p).ok()).filter_map(|b| vaultformat::open_sealed(&key, &b)).filter_map(|b| serde_json::from_slice::<Vec<VaultEntry>>(&b).ok()).flatten().collect();
                for e in lost {
                    let known = names.iter().find(|n| n.id == e.id).cloned();
                    if known.is_none() {
                        NAMES_LOST.store(true, Ordering::SeqCst);
                    }
                    l.push(known.unwrap_or(e));
                }
                // (Not saved, on a full phone: shown all the same, and looked for again next time.)
                let _ = save(&key, l.clone());
            }
        }
        return Some(l);
    }
    // The list is gone or damaged: what is in the vault says itself what it is, except for its name.
    let (l, damaged, key_fits) = look(&key, |_| true).ok()?;
    if damaged > 0 && !key_fits {
        return None;
    }
    if saved.is_some() {
        crate::intact::damaged(&index);
    } else {
        NAMES_LOST.store(true, Ordering::SeqCst);
    }
    DAMAGED.store(damaged, Ordering::SeqCst);
    // (Not saved, on a full phone: shown all the same, and made again next time.)
    let _ = save(&key, l.clone());
    Some(l)
}

/// Lists that couldn't be opened and were kept: by intact.rs, and as "index.unreadable-<time>.bin" by GalleryCtrl
/// 1.0.11 and before, which started an empty list then.
fn lists_aside() -> Vec<PathBuf> {
    let kept = |n: &str| n.starts_with("index.unreadable-") || n.starts_with("index.bin.unreadable-");
    std::fs::read_dir(dir()).into_iter().flatten().flatten().filter(|e| kept(&e.file_name().to_string_lossy())).map(|e| e.path()).collect()
}

/// Opens the vault's files that `which` asks for: those that open, how many don't, and whether the key fits
/// any of them. Err: one can't be read now, so nothing can be said about it.
fn look(key: &[u8; 32], which: impl Fn(&str) -> bool) -> std::io::Result<(Vec<VaultEntry>, usize, bool)> {
    use std::io::ErrorKind::InvalidData;
    // (Known from before in this run: with its name.)
    let known = entries();
    let (mut list, mut damaged, mut key_fits) = (vec![], 0, false);
    for (date, id) in files()?.into_iter().filter(|(_, id)| which(id)) {
        let mut r = match ChunkedReader::open(&chunked(&id), key) {
            Ok(r) => r,
            Err(e) if e.kind() == InvalidData => {
                damaged += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        key_fits = true;
        let mut head = [0u8; 512];
        let n = match r.read_at(0, &mut head) {
            Ok(n) => n,
            Err(e) if e.kind() == InvalidData => {
                damaged += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        if let Some(e) = known.iter().find(|e| e.id == id) {
            list.push(e.clone());
            continue;
        }
        let mime = gtk::gio::content_type_guess(None::<&std::path::Path>, &head[..n]).0.to_string();
        let ext = match mime.split('/').nth(1).unwrap_or("bin") {
            "jpeg" => "jpg",
            "quicktime" => "mov",
            "x-matroska" => "mkv",
            other => other,
        };
        list.push(VaultEntry { name: format!("{}.{ext}", list.len() + 1), id, mime, date, size: r.size, width: 0, height: 0 });
    }
    Ok((list, damaged, key_fits))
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
    crate::intact::write(&dir().join("index.bin"), &sealed)?;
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
/// stored (their originals are deleted next); none while the vault is [shut]. Worker thread.
pub fn add(items: &[MediaItem]) -> Vec<MediaItem> {
    let _op = OP.lock().unwrap_or_else(|e| e.into_inner());
    if ENTRIES.lock().unwrap().is_none() {
        load_now();
    }
    let Some(mut list) = ENTRIES.lock().unwrap().clone() else { return vec![] };
    let Some(key) = keys::get(new_vault()) else { return vec![] };
    let before = list.len();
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
    if CLOSED.load(Ordering::SeqCst) {
        return vec![];
    }
    if !done.is_empty() && save(&key, list.clone()).is_err() {
        // (They stay in the library.)
        list[before..].iter().for_each(delete_files);
        return vec![];
    }
    done
}

fn delete_files(e: &VaultEntry) {
    let _ = std::fs::remove_file(chunked(&e.id));
    let _ = std::fs::remove_file(thumb_file(&e.id));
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
    if let Some(t) = ChunkedReader::open(&thumb_file(&e.id), &key).and_then(|mut r| r.read_all()).ok().filter(|b| crate::picsize::opens(b, crate::picsize::OWN)).and_then(|b| gdk::Texture::from_bytes(&glib::Bytes::from_owned(b)).ok()) {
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

/// How [restore] ended.
#[derive(Debug, PartialEq)]
pub enum Restored {
    Yes,
    /// It's in the library, but couldn't be taken out of the vault's list: it's in both.
    AlsoInVault,
    /// It's only in the vault, as before.
    No,
}

/// Puts an entry back in the library and removes it from the vault, piece by piece straight from
/// the encrypted file. The vault lets go of it only once the new file and its name are on the disk.
pub fn restore(e: &VaultEntry) -> Restored {
    let dest = restore_dir(e.is_video());
    let made = !dest.exists();
    if std::fs::create_dir_all(&dest).is_err() {
        return Restored::No;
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
        return Restored::No;
    }
    let sync = |d: &std::path::Path| std::fs::File::open(d).and_then(|d| d.sync_all()).is_ok();
    let kept = sync(&dest) && (!made || dest.parent().is_none_or(sync));
    if kept && remove(e) { Restored::Yes } else { Restored::AlsoInVault }
}

/// Deletes one entry for good. False: it is still there, and in the list. The file is put out of the way first,
/// then the list is saved without it, then the file goes: cut off anywhere, the list says which it is ([settle]).
pub fn remove(e: &VaultEntry) -> bool {
    let _op = OP.lock().unwrap_or_else(|x| x.into_inner());
    let Some(list) = ENTRIES.lock().unwrap().clone() else { return false };
    let Some(key) = keys::get(false) else { return false };
    let missing = |r: std::io::Result<()>| r.is_err_and(|x| x.kind() == std::io::ErrorKind::NotFound);
    let away = std::fs::rename(chunked(&e.id), leaving(&e.id));
    if away.is_err() && !missing(away) {
        return false;
    }
    let ok = save(&key, list.iter().filter(|x| x.id != e.id).cloned().collect()).is_ok();
    let gone = ok && {
        let r = std::fs::remove_file(leaving(&e.id));
        r.is_ok() || missing(r)
    };
    if !gone {
        let _ = std::fs::rename(leaving(&e.id), chunked(&e.id));
        if ok {
            let _ = save(&key, list);
        }
        return false;
    }
    let _ = std::fs::remove_file(thumb_file(&e.id));
    true
}

/// Where a file is while it is being deleted.
fn leaving(id: &str) -> PathBuf {
    dir().join(format!("{id}.leaving"))
}

/// Ends what [remove] was doing when GalleryCtrl stopped: what is still in the list stays, the rest goes.
fn settle(list: &[VaultEntry]) {
    for f in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".leaving") else { continue };
        if !list.iter().any(|e| e.id == id) {
            let _ = std::fs::remove_file(f.path());
            let _ = std::fs::remove_file(thumb_file(id));
        } else if !chunked(id).exists() {
            let _ = std::fs::rename(f.path(), chunked(id));
        }
    }
}

/// What [export_to] wrote.
#[derive(Debug, PartialEq)]
pub struct Exported {
    pub items: usize,
    /// Names of what couldn't be read, so isn't in the file.
    pub missing: Vec<String>,
    /// Files in the vault that aren't in its list because they can't be opened.
    pub unnamed: usize,
}

#[derive(Debug, PartialEq)]
pub enum ExportError {
    Shut,
    Io,
}

/// Writes a password-protected copy of everything in the vault to [dest] ([vaultexport]); the
/// vault itself is left as it is. [progress] gets (done, total). What was at [dest] is only replaced by a
/// finished export with something in it.
pub fn export_to(dest: &std::path::Path, password: &str, progress: &dyn Fn(usize, usize)) -> Result<Exported, ExportError> {
    use crate::media::vaultexport::{Details, Writer};
    let _op = OP.lock().unwrap_or_else(|x| x.into_inner());
    let Some(list) = ENTRIES.lock().unwrap().clone() else { return Err(ExportError::Shut) };
    let key = keys::get(false).ok_or(ExportError::Shut)?;
    let tmp = dest.with_extension("gcvault.part");
    let r = (|| {
        let mut w = Writer::create(&tmp, password)?;
        let mut missing = vec![];
        for (i, e) in list.iter().enumerate() {
            progress(i, list.len());
            // Read through first: a record that stops half-way would spoil the whole file.
            let whole = ChunkedReader::open(&chunked(&e.id), &key).and_then(|mut r| r.copy_to(&mut std::io::sink()).map(|_| r));
            let Ok(mut r) = whole else {
                missing.push(e.name.clone());
                continue;
            };
            let thumb = ChunkedReader::open(&thumb_file(&e.id), &key).and_then(|mut r| r.read_all()).unwrap_or_default();
            let d = Details { name: e.name.clone(), mime: e.mime.clone(), date: e.date, size: r.size, width: e.width, height: e.height };
            w.add(&d, &thumb, |out| r.copy_to(out).map(|_| ()))?;
        }
        let items = w.finish()? as usize;
        if items == 0 {
            return Err(std::io::Error::other("nothing to export"));
        }
        std::fs::rename(&tmp, dest)?;
        Ok(Exported { items, missing, unnamed: damaged_files() })
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.map_err(|_| ExportError::Io)
}

/// Adds everything from a vault export to the vault. What is already there (same name, size and
/// date) is left alone; the export file isn't changed.
pub fn import_from(src: &std::path::Path, password: &str, progress: &dyn Fn(usize)) -> Result<crate::media::vaultexport::Imported, crate::media::vaultexport::ImportError> {
    use crate::media::vaultexport::{ImportError, Imported, Next, Reader};
    let _op = OP.lock().unwrap_or_else(|x| x.into_inner());
    if ENTRIES.lock().unwrap().is_none() {
        load_now();
    }
    let Some(mut list) = ENTRIES.lock().unwrap().clone() else { return Err(ImportError::Shut) };
    let mut r = Reader::open(src, password)?;
    // The password is checked on the first record before the vault's key is made or asked for.
    let mut next = r.next()?;
    let key = keys::get(new_vault()).ok_or(ImportError::Shut)?;
    let _ = std::fs::create_dir_all(dir());
    if CLOSED.load(Ordering::SeqCst) {
        return Err(ImportError::Io("closed".into()));
    }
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
                        if let Err(x) = save(&key, list.clone()) {
                            list.last().inspect(|e| delete_files(e));
                            return Err(ImportError::Io(x.to_string()));
                        }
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
    crate::intact::forget(&dir());
    DAMAGED.store(0, Ordering::SeqCst);
    NAMES_LOST.store(false, Ordering::SeqCst);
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
        assert_eq!(restore(&photo), Restored::Yes);
        assert_eq!(std::fs::read(work.join("GalleryCtrl/IMG_0003.jpg")).unwrap(), std::fs::read(work.join("IMG_0003.jpg")).unwrap());
        assert_eq!(entries().len(), 2);
        let clip = entries().into_iter().find(|x| x.is_video()).unwrap();
        let r = std::sync::Arc::new(Mutex::new(reader(&clip).unwrap()));
        assert!(video::frame(&video::Src::Vault(r), 128).is_some(), "video from the encrypted file");
        delete_all();
        assert!(entries().is_empty());
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The list is lost: what is in the vault is still there, and the damaged list is kept.
    #[test]
    fn a_damaged_list_loses_no_photo() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        *ENTRIES.lock().unwrap() = None;
        let tmp = std::env::temp_dir().join(format!("gc-vault-damaged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        unsafe { std::env::set_var("GALLERYCTRL_DATA", tmp.join("data")) };
        let Some(key) = keys::get(true) else { return };
        let png = b"\x89PNG\r\n\x1a\n and the rest";
        let e = VaultEntry { id: new_id(), name: "beach.png".into(), mime: "image/png".into(), date: 5, size: png.len() as u64, width: 1, height: 1 };
        vaultformat::write_file(&chunked(&e.id), &key, |w| w.write_all(png)).unwrap();
        save(&key, vec![e.clone()]).unwrap();
        let index = index();
        for damage in [&b""[..], b"\0\0\0", &std::fs::read(&index).unwrap()[..20]] {
            std::fs::write(&index, damage).unwrap();
            *ENTRIES.lock().unwrap() = None;
            load();
            let l = entries();
            assert!(l.len() == 1 && l[0].id == e.id && l[0].mime == "image/png" && l[0].name == "1.png");
            assert_eq!(reader(&l[0]).unwrap().read_all().unwrap(), png);
            assert!(crate::intact::take_notice(&dir()) && !crate::intact::complete(&index));
        }
        // Another key opens neither the list nor the photo: nothing is changed, and nothing goes in.
        save(&key, vec![e.clone()]).unwrap();
        let (list, other) = (std::fs::read(&index).unwrap(), [8u8; 32]);
        let foreign = vaultformat::seal(&other, b"[]");
        vaultformat::write_file(&chunked(&e.id), &other, |w| w.write_all(png)).unwrap();
        for l in [&foreign, &list[..20].to_vec()] {
            std::fs::write(&index, l).unwrap();
            *ENTRIES.lock().unwrap() = None;
            load();
            assert!(shut() && entries().is_empty());
            assert!(add(&[]).is_empty());
            assert_eq!(&std::fs::read(&index).unwrap(), l);
            assert!(!crate::intact::take_notice(&dir()), "not called damaged");
        }
        // With nothing in the vault there is nothing to lose.
        std::fs::remove_file(chunked(&e.id)).unwrap();
        load();
        assert!(!shut() && entries().is_empty() && crate::intact::take_notice(&dir()));
        assert!(delete_all());
        open_again();
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// A vault of its own with `n` made-up photos, sealed with the test key.
    fn made_up(name: &str, n: usize) -> (PathBuf, Vec<VaultEntry>) {
        *ENTRIES.lock().unwrap() = None;
        DAMAGED.store(0, Ordering::SeqCst);
        NAMES_LOST.store(false, Ordering::SeqCst);
        keys::NO_KEY.set(false);
        let tmp = std::env::temp_dir().join(format!("gc-vault-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        unsafe { std::env::set_var("GALLERYCTRL_DATA", tmp.join("data")) };
        let key = keys::get(true).unwrap();
        let list: Vec<_> = (0..n).map(|k| VaultEntry { id: new_id(), name: format!("photo-{k}.png"), mime: "image/png".into(), date: 5, size: PNG.len() as u64, width: 1, height: 1 }).collect();
        for e in &list {
            vaultformat::write_file(&chunked(&e.id), &key, |w| w.write_all(PNG)).unwrap();
        }
        save(&key, list.clone()).unwrap();
        (tmp, list)
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and the rest";

    /// GalleryCtrl starts again.
    fn restart() {
        *ENTRIES.lock().unwrap() = None;
        load();
    }

    fn ids(l: &[VaultEntry]) -> Vec<String> {
        let mut v: Vec<_> = l.iter().map(|e| e.id.clone()).collect();
        v.sort();
        v
    }

    /// The list is gone, the files are there: never a new vault, never a new key.
    #[test]
    fn files_without_a_list_are_no_new_vault() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (tmp, list) = made_up("gone", 2);
        std::fs::remove_file(index()).unwrap();
        // Without the key.
        keys::NO_KEY.set(true);
        restart();
        assert!(shut() && !new_vault() && entries().is_empty());
        assert!(add(&[]).is_empty() && !index().exists());
        assert_eq!(export_to(&tmp.join("x"), "a long password", &|_, _| {}), Err(ExportError::Shut));
        assert_eq!(import_from(&tmp.join("x"), "a long password", &|_| {}).err(), Some(crate::media::vaultexport::ImportError::Shut));
        assert!(!remove(&list[0]) && chunked(&list[0].id).exists());
        assert!(keys::NO_KEY.get(), "no key was made");
        // With it: they are back, and in a list again.
        keys::NO_KEY.set(false);
        restart();
        assert!(!shut() && names_lost() && damaged_files() == 0);
        assert_eq!(ids(&entries()), ids(&list));
        restart();
        assert_eq!(ids(&entries()), ids(&list));
        // Nothing at all: a new vault, which gets a key.
        assert!(delete_all());
        open_again();
        keys::NO_KEY.set(true);
        restart();
        assert!(new_vault() && !shut() && entries().is_empty() && !names_lost());
        add(&[]);
        assert!(!keys::NO_KEY.get());
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// GalleryCtrl 1.0.11 set a list aside that it couldn't open and went on with an empty one: its photos come back.
    #[test]
    fn photos_of_an_older_list_come_back() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (tmp, list) = made_up("older", 3);
        let key = keys::get(true).unwrap();
        // Not in the list and no older list: it was being added.
        save(&key, list[2..].to_vec()).unwrap();
        restart();
        assert_eq!(ids(&entries()), ids(&list[2..]));
        // An older list that opens: with names. Once, not again and again.
        let old = dir().join("index.unreadable-5.bin");
        std::fs::write(&old, vaultformat::seal(&key, &serde_json::to_vec(&list[..2]).unwrap())).unwrap();
        for _ in 0..2 {
            restart();
            assert_eq!(ids(&entries()), ids(&list));
            assert!(entries().iter().all(|e| e.name.starts_with("photo-")) && !names_lost() && old.exists());
        }
        // What is deleted now stays deleted.
        assert!(remove(&list[0]));
        restart();
        assert_eq!(ids(&entries()), ids(&list[1..]));
        // Cut off while deleting: before the list was saved it stays, after it the photo is gone.
        std::fs::rename(chunked(&list[1].id), leaving(&list[1].id)).unwrap();
        restart();
        assert!(ids(&entries()) == ids(&list[1..]) && reader(&list[1]).is_some() && !leaving(&list[1].id).exists());
        std::fs::rename(chunked(&list[1].id), leaving(&list[1].id)).unwrap();
        save(&key, list[2..].to_vec()).unwrap();
        restart();
        assert!(ids(&entries()) == ids(&list[2..]) && !leaving(&list[1].id).exists() && !chunked(&list[1].id).exists());
        // An entry whose file is really gone isn't shown; nothing is called damaged or lost.
        save(&key, list[1..].to_vec()).unwrap();
        restart();
        assert!(ids(&entries()) == ids(&list[2..]) && damaged_files() == 0 && !names_lost());
        vaultformat::write_file(&chunked(&list[1].id), &key, |w| w.write_all(PNG)).unwrap();
        // One that doesn't open: without names, and said.
        std::fs::write(&old, b"damaged").unwrap();
        save(&key, list[2..].to_vec()).unwrap();
        restart();
        assert_eq!(ids(&entries()), ids(&list[1..]));
        assert!(names_lost() && old.exists());
        // "Forgot PIN?" takes the older list too.
        assert!(delete_all() && !old.exists());
        open_again();
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// A file that can't be read isn't gone, and a delete that fails keeps the photo and its place in the list.
    #[test]
    fn a_failed_delete_keeps_the_photo() {
        use std::os::unix::fs::PermissionsExt;
        unsafe extern "C" {
            fn setfsuid(uid: u32) -> i32;
        }
        unsafe { setfsuid(65534) };
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (tmp, list) = made_up("faildel", 2);
        let rights = |p: PathBuf, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        rights(chunked(&list[0].id), 0);
        restart();
        assert!(ids(&entries()) == ids(&list) && reader(&list[0]).is_none());
        rights(chunked(&list[0].id), 0o600);
        rights(dir(), 0o500);
        assert!(std::fs::write(dir().join("x"), b"x").is_err(), "nothing can be changed there");
        assert!(!remove(&list[0]));
        assert!(ids(&entries()) == ids(&list) && reader(&list[0]).is_some());
        restart();
        assert!(ids(&entries()) == ids(&list) && reader(&list[0]).is_some());
        rights(dir(), 0o700);
        // The list can't be saved: the file comes back to its place.
        std::fs::remove_file(index()).unwrap();
        std::fs::create_dir(index()).unwrap();
        assert!(!remove(&list[0]) && reader(&list[0]).is_some() && ids(&entries()) == ids(&list));
        // The file itself can't be deleted (there is a folder in its place, with something in it).
        std::fs::remove_dir(index()).unwrap();
        std::fs::remove_file(chunked(&list[1].id)).unwrap();
        std::fs::create_dir_all(chunked(&list[1].id).join("x")).unwrap();
        assert!(!remove(&list[1]) && chunked(&list[1].id).join("x").is_dir() && ids(&entries()) == ids(&list));
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// A file that can't be read now isn't damaged; one that is, is counted and kept.
    #[test]
    fn unreadable_is_not_damaged() {
        use std::os::unix::fs::PermissionsExt;
        // (The build machine is root, whom a file without rights doesn't stop: only this thread isn't.)
        unsafe extern "C" {
            fn setfsuid(uid: u32) -> i32;
        }
        unsafe { setfsuid(65534) };
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (tmp, list) = made_up("rights", 3);
        let good = std::fs::read(index()).unwrap();
        let rights = |m| std::fs::set_permissions(chunked(&list[1].id), std::fs::Permissions::from_mode(m)).unwrap();
        for damaged in [true, false] {
            if damaged { std::fs::write(index(), b"damaged").unwrap() } else { std::fs::remove_file(index()).unwrap() }
            rights(0);
            assert!(std::fs::read(chunked(&list[1].id)).is_err(), "can't be read");
            restart();
            assert!(shut() && entries().is_empty() && damaged_files() == 0);
            assert_eq!(std::fs::read(index()).ok(), damaged.then(|| b"damaged".to_vec()), "nothing was written");
            rights(0o600);
            restart();
            assert_eq!(ids(&entries()), ids(&list));
        }
        // Cut off: left out, counted, kept, and still counted with a good list.
        std::fs::write(chunked(&list[1].id), &std::fs::read(chunked(&list[1].id)).unwrap()[..30]).unwrap();
        std::fs::remove_file(index()).unwrap();
        restart();
        assert_eq!((entries().len(), damaged_files()), (2, 1));
        restart();
        assert_eq!((entries().len(), damaged_files()), (2, 1));
        assert!(chunked(&list[1].id).exists());
        assert_ne!(std::fs::read(index()).unwrap(), good);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The list can't be saved: nothing is deleted.
    #[test]
    fn nothing_is_deleted_before_the_list() {
        use std::os::unix::fs::PermissionsExt;
        unsafe extern "C" {
            fn setfsuid(uid: u32) -> i32;
        }
        unsafe { setfsuid(65534) };
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (tmp, list) = made_up("delete", 2);
        restart();
        // (The list is a link into a folder nobody can write in; the vault's own folder can be written.)
        let shelf = tmp.join("shelf");
        std::fs::create_dir(&shelf).unwrap();
        std::fs::rename(index(), shelf.join("index.bin")).unwrap();
        std::os::unix::fs::symlink(shelf.join("index.bin"), index()).unwrap();
        std::fs::set_permissions(&shelf, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(std::fs::write(shelf.join("x"), b"x").is_err(), "nothing can be written there");
        assert!(!remove(&list[0]));
        assert!(chunked(&list[0].id).exists() && entries().len() == 2);
        std::fs::set_permissions(&shelf, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(remove(&list[0]));
        assert!(!chunked(&list[0].id).exists() && entries().len() == 1);
        restart();
        assert_eq!(ids(&entries()), ids(&list[1..]));
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The storage is full while a photo goes in: it stays in the library, and nothing half stays in the
    /// vault. Needs a small file system of its own: GALLERYCTRL_TEST_FULL=<its folder, 1 MiB> .
    #[test]
    fn a_full_storage_leaves_nothing_half() {
        let Ok(small) = crate::test_env("GALLERYCTRL_TEST_FULL").map(PathBuf::from) else { return };
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (tmp, list) = made_up("full", 2);
        std::fs::remove_dir_all(small.join("data")).ok();
        std::fs::create_dir_all(small.join("data/vault")).unwrap();
        for e in std::fs::read_dir(dir()).unwrap().flatten() {
            std::fs::copy(e.path(), small.join("data/vault").join(e.file_name())).unwrap();
        }
        unsafe { std::env::set_var("GALLERYCTRL_DATA", small.join("data")) };
        restart();
        let photo = |name: &str, size: usize| {
            let path = tmp.join(name);
            std::fs::write(&path, vec![7u8; size]).unwrap();
            MediaItem { id: 1, path, name: name.into(), mime: "image/png", album: String::new(), album_id: 0, relative_path: String::new(), date: 5, size: size as u64, width: 1, height: 1, duration_ms: 0, favorite: false, mtime: 1 }
        };
        let files = || {
            let mut v: Vec<_> = std::fs::read_dir(dir()).unwrap().flatten().map(|e| (e.file_name(), std::fs::read(e.path()).unwrap())).collect();
            v.sort();
            v
        };
        let before = files();
        // Too big; one that fits is taken, the one after it isn't.
        let big = photo("big.png", 3 << 20);
        assert!(add(&[big.clone()]).is_empty());
        assert!(files() == before && big.path.exists() && ids(&entries()) == ids(&list));
        let done = add(&[photo("small.png", 1000), big.clone()]);
        assert!(done.len() == 1 && done[0].name == "small.png" && big.path.exists());
        assert!(entries().len() == 3 && files().len() == before.len() + 1);
        // The photo still fits, the list doesn't any more.
        let before = files();
        let fill = small.join("fill");
        let mut f = std::fs::File::create(&fill).unwrap();
        while std::io::Write::write_all(&mut f, &[0u8; 4096]).is_ok() {}
        f.set_len(f.metadata().unwrap().len() - 4096).unwrap();
        let tiny = photo("tiny.png", 1000);
        assert!(add(&[tiny.clone()]).is_empty());
        assert!(files() == before && tiny.path.exists() && entries().len() == 3);
        std::fs::remove_file(&fill).unwrap();
        restart();
        assert!(entries().len() == 3 && entries().iter().all(|e| reader(e).unwrap().read_all().is_ok()));
        std::fs::remove_dir_all(&tmp).ok();
        std::fs::remove_dir_all(small.join("data")).ok();
    }

    /// An export replaces an older one only when it's finished; what can't be read is named.
    #[test]
    fn an_older_export_stays() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (tmp, list) = made_up("export-old", 2);
        restart();
        let file = tmp.join("copy.gcvault");
        std::fs::write(&file, b"the older one").unwrap();
        let export = || export_to(&file, "a long password", &|_, _| {});
        let known = ENTRIES.lock().unwrap().take();
        assert_eq!(export(), Err(ExportError::Shut));
        *ENTRIES.lock().unwrap() = known;
        let whole = std::fs::read(chunked(&list[0].id)).unwrap();
        for e in &list {
            let b = std::fs::read(chunked(&e.id)).unwrap();
            std::fs::write(chunked(&e.id), &b[..b.len() - 3]).unwrap();
        }
        assert_eq!(export(), Err(ExportError::Io), "nothing can be read");
        assert_eq!(std::fs::read(&file).unwrap(), b"the older one");
        assert_eq!(std::fs::read_dir(&tmp).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).count(), 0);
        std::fs::write(chunked(&list[0].id), whole).unwrap();
        assert_eq!(export().unwrap(), Exported { items: 1, missing: vec!["photo-1.png".into()], unnamed: 0 });
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// A vault goes into a password-protected file and comes back from it on an emptied vault.
    #[test]
    fn export_and_bring_back() {
        use crate::media::vaultexport::ImportError;
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        *ENTRIES.lock().unwrap() = None;
        DAMAGED.store(0, Ordering::SeqCst);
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
        assert_eq!(export_to(&file, "a long password", &|_, _| {}).unwrap(), Exported { items: 2, missing: vec![], unnamed: 0 });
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
