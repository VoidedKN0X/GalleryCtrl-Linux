// SPDX-License-Identifier: GPL-3.0-only
//! Thumbnails from the shared freedesktop thumbnail store (~/.cache/thumbnails, Android's own
//! thumbnail store on the phone): read from there when present and up to date, otherwise made here
//! (photos through glycin, videos through GStreamer) and stored there by the thumbnail spec, so the
//! file manager and GalleryCtrl share them. In memory, a 64 MB cache; at most four are made at a
//! time, newest request first, and a tile scrolled away cancels its request.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use gtk::prelude::*;
use gtk::{gdk, glib};

use crate::media::library::MediaItem;
use crate::media::{decode, video};

const LOADERS: usize = 4;
const MEMORY: usize = 64 * 1024 * 1024;

/// The store's sizes: normal, large, x-large.
fn class(px: u32) -> (u32, &'static str) {
    match px {
        0..=128 => (128, "normal"),
        129..=256 => (256, "large"),
        _ => (512, "x-large"),
    }
}

pub fn store_dir() -> PathBuf {
    // Unit tests get a store of their own, whatever the environment says.
    if cfg!(test) {
        return std::env::temp_dir().join(format!("gc-test-store-{}", std::process::id())).join("thumbnails");
    }
    glib::user_cache_dir().join("thumbnails")
}

// ---------- MD5 (the store names thumbnails by the MD5 of the file's URI) ----------

pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21];
    let k: Vec<u32> = (0..64).map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32).collect();
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend(bits.to_le_bytes());
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk.chunks(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f2 = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f2.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    [a0, b0, c0, d0].iter().flat_map(|x| x.to_le_bytes()).map(|b| format!("{b:02x}")).collect()
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for b in data {
        c ^= *b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// [png] with tEXt chunks added right after IHDR.
fn with_text(png: &[u8], text: &[(&str, String)]) -> Vec<u8> {
    if png.len() < 33 {
        return png.to_vec();
    }
    let mut out = png[..33].to_vec();
    for (k, v) in text {
        let mut body = b"tEXt".to_vec();
        body.extend(k.as_bytes());
        body.push(0);
        body.extend(v.as_bytes());
        out.extend(((body.len() - 4) as u32).to_be_bytes());
        out.extend(&body);
        out.extend(crc32(&body).to_be_bytes());
    }
    out.extend(&png[33..]);
    out
}

/// The tEXt value of [key] in a PNG.
fn text_of(png: &[u8], key: &str) -> Option<String> {
    let mut i = 8;
    while i + 8 <= png.len() {
        let len = u32::from_be_bytes(png[i..i + 4].try_into().ok()?) as usize;
        let ty = &png[i + 4..i + 8];
        if ty == b"IDAT" {
            return None;
        }
        if ty == b"tEXt" {
            let body = png.get(i + 8..i + 8 + len)?;
            if let Some(z) = body.iter().position(|b| *b == 0) {
                if &body[..z] == key.as_bytes() {
                    return Some(String::from_utf8_lossy(&body[z + 1..]).to_string());
                }
            }
        }
        i += 12 + len;
    }
    None
}

fn uri(path: &Path) -> String {
    video::uri(path)
}

/// A thumbnail of a library file (blocking; for worker threads): from the store when it's up to
/// date, otherwise made and stored.
pub fn load_blocking(path: &Path, mime: &str, mtime: i64, px: u32) -> Option<gdk::Texture> {
    load(path, mime, mtime, px, true)
}

/// [load_blocking] that never writes to the store: for files on their way into the vault, which
/// must not leave a readable thumbnail behind.
pub fn load_private(path: &Path, mime: &str, mtime: i64, px: u32) -> Option<gdk::Texture> {
    load(path, mime, mtime, px, false)
}

fn load(path: &Path, mime: &str, mtime: i64, px: u32, store: bool) -> Option<gdk::Texture> {
    let (edge, dir) = class(px);
    let u = uri(path);
    let file = store_dir().join(dir).join(format!("{}.png", md5_hex(u.as_bytes())));
    if let Ok(bytes) = std::fs::read(&file) {
        // A stored thumbnail larger than its class is made again (versions up to 1.0.7 stored JPEG
        // photos at their full size).
        let fits = bytes.get(16..24).is_some_and(|d| u32::from_be_bytes([d[0], d[1], d[2], d[3]]).max(u32::from_be_bytes([d[4], d[5], d[6], d[7]])) <= edge);
        if fits && crate::picsize::opens(&bytes, crate::picsize::OWN) && text_of(&bytes, "Thumb::MTime").and_then(|m| m.parse::<i64>().ok()) == Some(mtime) {
            if let Ok(t) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)) {
                return Some(t);
            }
        }
    }
    let tex = if mime.starts_with("video/") { video::frame(&video::Src::File(path.to_path_buf()), edge) } else { decode::load(decode::Source::File(path), edge).ok() }?;
    if !store {
        return Some(tex);
    }
    // Stored for next time (and for other apps); a failure to store is no reason not to show it.
    let png = tex.save_to_png_bytes();
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let data = with_text(&png, &[("Thumb::URI", u), ("Thumb::MTime", mtime.to_string()), ("Thumb::Size", size.to_string()), ("Thumb::Mimetype", mime.to_string()), ("Software", "GalleryCtrl".into())]);
    let _ = std::fs::create_dir_all(file.parent().unwrap());
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(store_dir(), std::fs::Permissions::from_mode(0o700));
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&tmp, &data).is_ok() {
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        let _ = std::fs::rename(&tmp, &file);
    }
    // The file went away while its thumbnail was being made (deleted, or moved into the vault):
    // no thumbnail of it stays.
    if !path.exists() {
        let _ = std::fs::remove_file(&file);
    }
    Some(tex)
}

// ---------- Thumbnails of files that are gone ----------

/// The store's folders that hold thumbnails: every size (other programs' too) and the
/// "couldn't make one" markers under fail/.
fn store_folders() -> Vec<PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(store_dir()).into_iter().flatten().flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        if e.file_name() == "fail" {
            out.extend(std::fs::read_dir(&p).into_iter().flatten().flatten().map(|x| x.path()).filter(|x| x.is_dir()));
        } else {
            out.push(p);
        }
    }
    out
}

/// Removes every stored thumbnail of [path], whoever made it and at every size. Called when
/// GalleryCtrl deletes, moves or renames a file, and when an original goes after its move into the
/// vault: a deleted or hidden photo must not stay readable as a thumbnail.
pub fn forget_file(path: &Path) {
    let name = format!("{}.png", md5_hex(uri(path).as_bytes()));
    for d in store_folders() {
        let _ = std::fs::remove_file(d.join(&name));
    }
}

/// The start of a file: enough for a thumbnail's text chunks, which come before its pixels.
fn head(p: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut buf = Vec::with_capacity(4096);
    if let Ok(f) = std::fs::File::open(p) {
        let _ = f.take(4096).read_to_end(&mut buf);
    }
    buf
}

/// Removes stored thumbnails whose file no longer exists, for files inside the library's folders
/// ([roots], only those that are there right now) and for files named like something in the vault
/// ([vault_names]). This clears what earlier versions left behind for photos moved into the vault,
/// and what stays when another program deletes a photo. Returns how many were removed. Worker
/// thread.
pub fn sweep(roots: &[PathBuf], vault_names: &HashSet<String>) -> usize {
    let roots: Vec<&PathBuf> = roots.iter().filter(|r| r.is_dir()).collect();
    let mut removed = 0;
    for d in store_folders() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("png") {
                continue;
            }
            let Some(u) = text_of(&head(&p), "Thumb::URI") else { continue };
            let Ok((file, _)) = glib::filename_from_uri(&u) else { continue };
            let ours = roots.iter().any(|r| file.starts_with(r)) || file.file_name().and_then(|n| n.to_str()).is_some_and(|n| vault_names.contains(n));
            // Only when it's certain the file is gone (not when it can't be looked at).
            if ours && matches!(file.try_exists(), Ok(false)) && std::fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

// ---------- The loaders ----------

type Done = Box<dyn FnOnce(Option<gdk::Texture>) + Send>;

struct Job {
    path: PathBuf,
    mime: &'static str,
    mtime: i64,
    px: u32,
    cancel: Arc<AtomicBool>,
    done: Done,
}

struct Queue {
    jobs: Mutex<Vec<Job>>,
    cv: Condvar,
}

fn queue() -> &'static Queue {
    static Q: std::sync::OnceLock<Queue> = std::sync::OnceLock::new();
    Q.get_or_init(|| {
        let q = Queue { jobs: Mutex::new(vec![]), cv: Condvar::new() };
        for _ in 0..LOADERS {
            std::thread::spawn(|| loop {
                let job = {
                    let q = queue();
                    let mut j = q.jobs.lock().unwrap();
                    loop {
                        // Newest first: what's on screen now.
                        if let Some(job) = j.pop() {
                            break job;
                        }
                        j = q.cv.wait(j).unwrap();
                    }
                };
                if job.cancel.load(Ordering::Relaxed) {
                    (job.done)(None);
                    continue;
                }
                let t = load_blocking(&job.path, job.mime, job.mtime, job.px);
                (job.done)(t);
            });
        }
        q
    })
}

/// Runs a blocking job on the thumbnail loaders (the vault's thumbnails use them too).
pub fn submit(path: PathBuf, mime: &'static str, mtime: i64, px: u32, cancel: Arc<AtomicBool>, done: Done) {
    let q = queue();
    q.jobs.lock().unwrap().push(Job { path, mime, mtime, px, cancel, done });
    q.cv.notify_one();
}

thread_local! {
    static MEM: RefCell<Mem> = RefCell::new(Mem::default());
}

#[derive(Default)]
struct Mem {
    map: HashMap<(u64, u32), (gdk::Texture, usize, u64)>,
    bytes: usize,
    tick: u64,
    failed: HashSet<(u64, i64)>,
}

fn key(item: &MediaItem, px: u32) -> (u64, u32) {
    (item.id ^ (item.mtime as u64).rotate_left(17), class(px).0)
}

/// The thumbnail if it's in memory already (main thread).
pub fn cached(item: &MediaItem, px: u32) -> Option<gdk::Texture> {
    MEM.with(|m| {
        let mut m = m.borrow_mut();
        m.tick += 1;
        let tick = m.tick;
        m.map.get_mut(&key(item, px)).map(|e| {
            e.2 = tick;
            e.0.clone()
        })
    })
}

fn remember(k: (u64, u32), t: &gdk::Texture) {
    MEM.with(|m| {
        let mut m = m.borrow_mut();
        let size = (t.width() * t.height() * 4) as usize;
        m.tick += 1;
        let tick = m.tick;
        if let Some(old) = m.map.insert(k, (t.clone(), size, tick)) {
            m.bytes -= old.1;
        }
        m.bytes += size;
        while m.bytes > MEMORY && m.map.len() > 1 {
            let oldest = m.map.iter().min_by_key(|(_, v)| v.2).map(|(k, _)| *k).unwrap();
            if let Some(v) = m.map.remove(&oldest) {
                m.bytes -= v.1;
            }
        }
    });
}

/// Asks for a thumbnail (main thread); [on] runs on the main thread when it's there. Cancelled
/// when [cancel] is set before a loader gets to it.
pub fn request(item: &MediaItem, px: u32, cancel: Arc<AtomicBool>, on: impl FnOnce(Option<gdk::Texture>) + 'static) {
    if let Some(t) = cached(item, px) {
        on(Some(t));
        return;
    }
    if MEM.with(|m| m.borrow().failed.contains(&(item.id, item.mtime))) {
        on(None);
        return;
    }
    let (tx, rx) = async_channel::bounded::<Option<gdk::Texture>>(1);
    let (k, id, mtime) = (key(item, px), item.id, item.mtime);
    submit(item.path.clone(), item.mime, item.mtime, px, cancel.clone(), Box::new(move |t| {
        let _ = tx.send_blocking(t);
    }));
    glib::MainContext::default().spawn_local(async move {
        match rx.recv().await {
            Ok(Some(t)) => {
                remember(k, &t);
                if !cancel.load(Ordering::Relaxed) {
                    on(Some(t));
                }
            }
            Ok(None) if !cancel.load(Ordering::Relaxed) => {
                MEM.with(|m| m.borrow_mut().failed.insert((id, mtime)));
                on(None);
            }
            _ => {}
        }
    });
}

/// Forgets [items]' thumbnails in memory (they were deleted or moved into the vault). Main thread.
pub fn forget(items: &[MediaItem]) {
    MEM.with(|m| {
        let mut m = m.borrow_mut();
        for i in items {
            for px in [128, 256, 512] {
                if let Some(v) = m.map.remove(&key(i, px)) {
                    m.bytes -= v.1;
                }
            }
        }
    });
}

/// Forgets everything in memory (the app locked).
pub fn clear() {
    MEM.with(|m| *m.borrow_mut() = Mem::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_and_png_text() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"file:///home/alex/photos/me.png"), "6a0ebfbd312dbc9cfceb9649843fa039");
        assert_eq!(crc32(b"123456789"), 0xCBF43926);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend([0, 0, 0, 13]);
        png.extend(b"IHDR");
        png.extend([0u8; 17]);
        png.extend([0, 0, 0, 0]);
        png.extend(b"IDAT");
        png.extend([0, 0, 0, 0]);
        let p = with_text(&png, &[("Thumb::MTime", "42".into())]);
        assert_eq!(text_of(&p, "Thumb::MTime").as_deref(), Some("42"));
    }

    /// The sweep removes thumbnails of files that are gone from the library's folders and of
    /// files named like a vault item, and nothing else.
    #[test]
    fn sweep_removes_only_orphans() {
        let tmp = std::env::temp_dir().join(format!("gc-sweep-{}", std::process::id()));
        let (root, other) = (tmp.join("Pictures"), tmp.join("elsewhere"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(root.join("here.jpg"), b"1").unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend([0, 0, 0, 13]);
        png.extend(b"IHDR");
        png.extend([0u8; 17]);
        png.extend([0, 0, 0, 0]);
        png.extend(b"IDAT");
        png.extend([0, 0, 0, 0]);
        let thumb = |dir: &str, file: &Path| {
            let d = store_dir().join(dir);
            std::fs::create_dir_all(&d).unwrap();
            let u = uri(file);
            let p = d.join(format!("{}.png", md5_hex(u.as_bytes())));
            // Padded like a real thumbnail, so the text is read from the start of a larger file.
            let mut data = with_text(&png, &[("Thumb::URI", u), ("Thumb::MTime", "1".into())]);
            data.extend(vec![0u8; 20_000]);
            std::fs::write(&p, data).unwrap();
            p
        };
        let here = thumb("normal", &root.join("here.jpg"));
        let gone = thumb("large", &root.join("gone.jpg"));
        let gone_xx = thumb("xx-large", &root.join("sub/gone too.jpg"));
        let gone_fail = thumb("fail/some-program", &root.join("gone.jpg"));
        let outside = thumb("normal", &other.join("not ours.jpg"));
        let vaulted = thumb("normal", &other.join("secret.jpg"));
        // A folder that isn't there right now (an unplugged card) keeps its thumbnails.
        let unplugged = thumb("normal", &tmp.join("card/DCIM/a.jpg"));
        let names = HashSet::from(["secret.jpg".to_string()]);
        assert_eq!(sweep(&[root.clone(), tmp.join("card")], &names), 4);
        for p in [&gone, &gone_xx, &gone_fail, &vaulted] {
            assert!(!p.exists(), "{p:?}");
        }
        for p in [&here, &outside, &unplugged] {
            assert!(p.exists(), "{p:?}");
            std::fs::remove_file(p).unwrap();
        }
        // One file's thumbnails, every size.
        let a = thumb("normal", &root.join("here.jpg"));
        let b = thumb("fail/some-program", &root.join("here.jpg"));
        forget_file(&root.join("here.jpg"));
        assert!(!a.exists() && !b.exists());
        std::fs::remove_dir_all(&tmp).ok();
    }
}
