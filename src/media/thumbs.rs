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
    let (edge, dir) = class(px);
    let u = uri(path);
    let file = store_dir().join(dir).join(format!("{}.png", md5_hex(u.as_bytes())));
    if let Ok(bytes) = std::fs::read(&file) {
        if text_of(&bytes, "Thumb::MTime").and_then(|m| m.parse::<i64>().ok()) == Some(mtime) {
            if let Ok(t) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)) {
                return Some(t);
            }
        }
    }
    let tex = if mime.starts_with("video/") { video::frame(&video::Src::File(path.to_path_buf()), edge) } else { decode::load(decode::Source::File(path), edge).ok() }?;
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
    Some(tex)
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
pub fn request(item: &MediaItem, px: u32, cancel: Arc<AtomicBool>, on: impl FnOnce(gdk::Texture) + 'static) {
    if let Some(t) = cached(item, px) {
        on(t);
        return;
    }
    if MEM.with(|m| m.borrow().failed.contains(&(item.id, item.mtime))) {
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
                    on(t);
                }
            }
            Ok(None) if !cancel.load(Ordering::Relaxed) => {
                MEM.with(|m| m.borrow_mut().failed.insert((id, mtime)));
            }
            _ => {}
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
}
