// SPDX-License-Identifier: GPL-3.0-only
//! The photos and videos on the phone (Media.kt, MediaStore on Android): every picture and video
//! in your Pictures and Videos folders (and any folder you add), read in place and followed with
//! GIO file monitors. GalleryCtrl keeps no copy or index of its own: the library is read into
//! memory at start, and again (only what changed) when files change.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gtk::prelude::*;
use gtk::{gio, glib};

use crate::data::settings;
use crate::media::{meta, mime, video};

#[derive(Clone, Debug, PartialEq)]
pub struct MediaItem {
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    pub mime: &'static str,
    /// The folder's name, and its id (the same for the same folder path).
    pub album: String,
    pub album_id: i64,
    /// The folder, from your home folder: "Pictures/Holiday/".
    pub relative_path: String,
    /// Date taken (or the file's time), ms since 1970.
    pub date: i64,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub duration_ms: i64,
    pub favorite: bool,
    /// The file's modification time (seconds), for the thumbnail cache.
    pub mtime: i64,
}

impl MediaItem {
    pub fn is_video(&self) -> bool {
        self.mime.starts_with("video/")
    }
}

#[derive(Clone, Debug)]
pub struct Album {
    pub id: i64,
    pub name: String,
    pub cover: MediaItem,
    pub count: usize,
}

/// Java's String.hashCode of the lowercased folder path, as Android's BUCKET_ID.
pub fn folder_id(dir: &Path) -> i64 {
    let s = dir.to_string_lossy().to_lowercase();
    let mut h: i32 = 0;
    for c in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(c as i32);
    }
    h as i64
}

pub fn item_id(path: &Path) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in path.as_os_str().as_encoded_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// The folders the library is read from: Pictures and Videos (XDG user folders), and added ones.
/// GALLERYCTRL_LIBRARY (folders separated by ':') replaces them, for tests.
pub fn roots() -> Vec<PathBuf> {
    if let Ok(v) = crate::test_env("GALLERYCTRL_LIBRARY") {
        return v.split(':').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    }
    let s = settings::load();
    let mut out: Vec<PathBuf> = vec![];
    if s.use_xdg_folders {
        for d in [glib::UserDirectory::Pictures, glib::UserDirectory::Videos] {
            if let Some(p) = glib::user_special_dir(d) {
                if p != glib::home_dir() {
                    out.push(p);
                }
            }
        }
    }
    out.extend(s.extra_folders.iter().map(PathBuf::from));
    // A folder inside another one is read once.
    let mut kept: Vec<PathBuf> = vec![];
    for p in out {
        if !kept.iter().any(|k| p.starts_with(k)) {
            kept.retain(|k| !k.starts_with(&p));
            kept.push(p);
        }
    }
    kept
}

pub fn relative(dir: &Path) -> String {
    let home = glib::home_dir();
    let r = dir.strip_prefix(&home).map(|p| p.to_path_buf()).unwrap_or_else(|_| dir.to_path_buf());
    let s = r.to_string_lossy().trim_matches('/').to_string();
    if s.is_empty() { String::new() } else { format!("{s}/") }
}

/// The local time of an EXIF "2024:06:01 12:30:00", with its offset when the photo has one.
fn exif_ms(dt: &str, offset: Option<&str>) -> Option<i64> {
    let t = dt.trim();
    if t.len() < 19 || t.starts_with("0000") {
        return None;
    }
    let n = |a: usize, b: usize| t.get(a..b)?.parse::<i32>().ok();
    let (y, mo, d, h, mi, s) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let tz = offset.and_then(|o| glib::TimeZone::from_identifier(Some(o.trim()))).unwrap_or_else(glib::TimeZone::local);
    let g = glib::DateTime::new(&tz, y, mo, d, h, mi, s as f64).ok()?;
    Some(g.to_unix() * 1000)
}

/// What's read from one file, kept in memory between rescans (by path, size and time).
#[derive(Clone)]
struct Known {
    size: u64,
    mtime: i64,
    date: i64,
    width: u32,
    height: u32,
    duration_ms: i64,
    probed: bool,
}

fn read_item(path: &Path, md: &std::fs::Metadata, known: &mut HashMap<PathBuf, Known>) -> Option<MediaItem> {
    let name = path.file_name()?.to_string_lossy().to_string();
    let mime = mime::of_name(&name)?;
    let dir = path.parent()?;
    let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
    let size = md.len();
    let k = match known.get(path).filter(|k| k.size == size && k.mtime == mtime) {
        Some(k) => k.clone(),
        None => {
            let mut k = Known { size, mtime, date: mtime * 1000, width: 0, height: 0, duration_ms: 0, probed: false };
            if !mime.starts_with("video/") {
                let ex = meta::read_exif(path);
                if let Some((w, h)) = meta::stored_size(path) {
                    let turned = ex.as_ref().is_some_and(|e| (5..=8).contains(&e.orientation));
                    (k.width, k.height) = if turned { (h, w) } else { (w, h) };
                }
                if let Some(ms) = ex.as_ref().and_then(|e| exif_ms(e.date_time_original.as_deref()?, e.offset_time.as_deref())) {
                    k.date = ms;
                }
                k.probed = true;
            }
            known.insert(path.to_path_buf(), k.clone());
            k
        }
    };
    Some(MediaItem {
        id: item_id(path),
        path: path.to_path_buf(),
        name,
        mime,
        album: dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        album_id: folder_id(dir),
        relative_path: relative(dir),
        date: k.date,
        size,
        width: k.width,
        height: k.height,
        duration_ms: k.duration_ms,
        favorite: false,
        mtime,
    })
}

fn walk(dir: &Path, out: &mut Vec<MediaItem>, dirs: &mut Vec<PathBuf>, known: &mut HashMap<PathBuf, Known>, depth: u32) {
    if depth > 24 || dir.join(".nomedia").exists() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    dirs.push(dir.to_path_buf());
    let mut subdirs = vec![];
    for e in rd.flatten() {
        let name = e.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        if ft.is_dir() {
            subdirs.push(p);
        } else if ft.is_file() || ft.is_symlink() {
            if let Ok(md) = std::fs::metadata(&p) {
                if md.is_file() {
                    if let Some(i) = read_item(&p, &md, known) {
                        out.push(i);
                    }
                }
            }
        }
    }
    for s in subdirs {
        walk(&s, out, dirs, known, depth + 1);
    }
}

/// The library as it is now.
pub struct State {
    pub items: Arc<Vec<MediaItem>>,
    pub loading: bool,
    /// Bumped on every change.
    pub version: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static KNOWN: Mutex<Option<HashMap<PathBuf, Known>>> = Mutex::new(None);
static SCANNING: Mutex<()> = Mutex::new(());

pub fn items() -> Arc<Vec<MediaItem>> {
    STATE.lock().unwrap().as_ref().map(|s| s.items.clone()).unwrap_or_default()
}
pub fn loading() -> bool {
    STATE.lock().unwrap().as_ref().map(|s| s.loading).unwrap_or(true)
}
pub fn version() -> u64 {
    STATE.lock().unwrap().as_ref().map(|s| s.version).unwrap_or(0)
}

fn publish(mut list: Vec<MediaItem>, loading: bool) {
    let favs = crate::data::favourites::all();
    for i in list.iter_mut() {
        i.favorite = favs.contains(&i.path.to_string_lossy().to_string());
    }
    list.sort_by(|a, b| b.date.cmp(&a.date).then(b.name.cmp(&a.name)));
    let mut st = STATE.lock().unwrap();
    let version = st.as_ref().map(|s| s.version).unwrap_or(0) + 1;
    *st = Some(State { items: Arc::new(list), loading, version });
    drop(st);
    crate::events::send(crate::events::Event::Library);
}

/// The library without the hidden folders: what Photos, Albums, search, On this day and the
/// duplicate finder show.
pub fn visible() -> Arc<Vec<MediaItem>> {
    let all = items();
    let hidden = settings::load().hidden_albums;
    if hidden.is_empty() {
        return all;
    }
    let h: HashSet<i64> = hidden.into_iter().collect();
    Arc::new(all.iter().filter(|i| !h.contains(&i.album_id)).cloned().collect())
}

/// Reads the library again (on a worker thread); [on_dirs] gets every folder read, to watch.
fn scan() -> Vec<PathBuf> {
    let _one = SCANNING.lock().unwrap_or_else(|e| e.into_inner());
    let mut known = KNOWN.lock().unwrap().take().unwrap_or_default();
    let mut out = vec![];
    let mut dirs = vec![];
    for r in roots() {
        walk(&r, &mut out, &mut dirs, &mut known, 0);
    }
    // Forget files that are gone.
    let present: HashSet<&PathBuf> = out.iter().map(|i| &i.path).collect();
    known.retain(|p, _| present.contains(p));
    // Videos read before keep their length and date.
    for i in out.iter_mut() {
        if let Some(k) = known.get(&i.path).filter(|k| k.probed) {
            i.duration_ms = k.duration_ms;
            i.width = k.width;
            i.height = k.height;
            i.date = k.date;
        }
    }
    let todo: Vec<PathBuf> = out.iter().filter(|i| i.is_video() && !known.get(&i.path).is_some_and(|k| k.probed)).map(|i| i.path.clone()).collect();
    *KNOWN.lock().unwrap() = Some(known);
    publish(out.clone(), false);
    // Then the videos' length, size and recording date (GstDiscoverer), a few at a time.
    if !todo.is_empty() {
        let found: Mutex<Vec<(PathBuf, video::Info)>> = Mutex::new(vec![]);
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| loop {
                    let n = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(p) = todo.get(n) else { break };
                    if let Some(i) = video::info(p) {
                        found.lock().unwrap().push((p.clone(), i));
                    }
                });
            }
        });
        let mut kn = KNOWN.lock().unwrap();
        let known = kn.get_or_insert_with(HashMap::new);
        let found = found.into_inner().unwrap();
        let by: HashMap<&PathBuf, &video::Info> = found.iter().map(|(p, i)| (p, i)).collect();
        for p in &todo {
            if let Some(k) = known.get_mut(p) {
                k.probed = true;
                if let Some(i) = by.get(p) {
                    k.duration_ms = i.duration_ms;
                    k.width = i.width;
                    k.height = i.height;
                    if let Some(d) = i.date_ms.filter(|d| *d > 0) {
                        k.date = d;
                    }
                }
            }
        }
        for i in out.iter_mut() {
            if let Some(k) = known.get(&i.path) {
                i.duration_ms = k.duration_ms;
                i.width = k.width;
                i.height = k.height;
                i.date = k.date;
            }
        }
        drop(kn);
        publish(out, false);
    }
    dirs
}

// ---------- Watching (main thread) ----------

thread_local! {
    static MONITORS: std::cell::RefCell<Vec<gio::FileMonitor>> = const { std::cell::RefCell::new(vec![]) };
    static PENDING: std::cell::Cell<Option<glib::SourceId>> = const { std::cell::Cell::new(None) };
    static IN_BACKGROUND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static DIRTY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STARTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Reads the library the first time and starts watching it (main thread). Later calls do nothing.
pub fn start() {
    if STARTED.with(|s| s.replace(true)) {
        return;
    }
    if STATE.lock().unwrap().is_none() {
        *STATE.lock().unwrap() = Some(State { items: Arc::new(vec![]), loading: true, version: 0 });
    }
    reload();
}

/// Reads the library again now (after a change GalleryCtrl made, or the folders changed).
pub fn reload() {
    crate::rt::spawn_local(async move {
        let dirs = crate::rt::thread(scan).await;
        watch(dirs);
    });
}

fn watch(dirs: Vec<PathBuf>) {
    MONITORS.with(|m| {
        let mut m = m.borrow_mut();
        for old in m.drain(..) {
            old.cancel();
        }
        for d in dirs {
            if let Ok(mon) = gio::File::for_path(&d).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
                mon.connect_changed(|_, f, to, ev| {
                    if matches!(ev, gio::FileMonitorEvent::ChangesDoneHint | gio::FileMonitorEvent::Created | gio::FileMonitorEvent::Deleted | gio::FileMonitorEvent::MovedIn | gio::FileMonitorEvent::MovedOut | gio::FileMonitorEvent::Renamed) {
                        // Our own thumbnails and temporary files don't count.
                        // (A download often ends as a hidden name that gets its real one: `to`.)
                        let hidden = |f: &gio::File| f.basename().is_some_and(|n| n.to_string_lossy().starts_with('.'));
                        if hidden(f) && to.is_none_or(hidden) {
                            return;
                        }
                        changed();
                    }
                });
                m.push(mon);
            }
        }
    });
}

/// Something changed in a watched folder: read again after it settles (400 ms); in the
/// background only noted, and read once when GalleryCtrl is back.
fn changed() {
    if IN_BACKGROUND.with(|b| b.get()) {
        DIRTY.with(|d| d.set(true));
        return;
    }
    if let Some(id) = PENDING.with(|p| p.take()) {
        id.remove();
    }
    let id = glib::timeout_add_local_once(std::time::Duration::from_millis(400), || {
        PENDING.with(|p| p.set(None));
        reload();
    });
    PENDING.with(|p| p.set(Some(id)));
}

pub fn on_background() {
    IN_BACKGROUND.with(|b| b.set(true));
}

pub fn on_foreground() {
    IN_BACKGROUND.with(|b| b.set(false));
    if DIRTY.with(|d| d.replace(false)) && STARTED.with(|s| s.get()) {
        reload();
    }
}

// ---------- Albums ----------

/// Folders: "Camera" first, then by size.
pub fn albums(list: &[MediaItem]) -> Vec<Album> {
    let mut by: HashMap<i64, Album> = HashMap::new();
    let mut order = vec![];
    for i in list {
        by.entry(i.album_id)
            .and_modify(|a| a.count += 1)
            .or_insert_with(|| {
                order.push(i.album_id);
                Album { id: i.album_id, name: i.album.clone(), cover: i.clone(), count: 1 }
            });
    }
    let mut v: Vec<Album> = order.into_iter().filter_map(|id| by.remove(&id)).collect();
    v.sort_by(|a, b| (b.name.eq_ignore_ascii_case("camera")).cmp(&a.name.eq_ignore_ascii_case("camera")).then(b.count.cmp(&a.count)));
    v
}

/// Pinned folders first, in the order they were pinned; then the rest in the usual order.
pub fn pinned_first(albums: Vec<Album>, pinned: &[i64]) -> Vec<Album> {
    if pinned.is_empty() {
        return albums;
    }
    let mut first: Vec<Album> = pinned.iter().filter_map(|id| albums.iter().find(|a| a.id == *id).cloned()).collect();
    let ids: HashSet<i64> = first.iter().map(|a| a.id).collect();
    first.extend(albums.into_iter().filter(|a| !ids.contains(&a.id)));
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_exif_dates() {
        // Java: "/storage/emulated/0/dcim/camera".hashCode()
        assert_eq!(folder_id(Path::new("/storage/emulated/0/DCIM/Camera")), -1739773001);
        assert_eq!(exif_ms("2024:01:01 00:00:00", Some("+00:00")), Some(1_704_067_200_000));
        assert_eq!(exif_ms("0000:00:00 00:00:00", None), None);
    }
}

/// Favourites changed: the same library with the new hearts (no re-read).
pub fn refresh_favourites() {
    let list = items().to_vec();
    let loading = loading();
    publish(list, loading);
}

/// Folders photos can be moved or copied to: every folder in the library, by name.
pub fn folders() -> Vec<(PathBuf, String, usize)> {
    let mut m: HashMap<PathBuf, (String, usize)> = HashMap::new();
    for i in items().iter() {
        if let Some(d) = i.path.parent() {
            let e = m.entry(d.to_path_buf()).or_insert((i.album.clone(), 0));
            e.1 += 1;
        }
    }
    let mut v: Vec<(PathBuf, String, usize)> = m.into_iter().map(|(p, (n, c))| (p, n, c)).collect();
    v.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then(a.0.cmp(&b.0)));
    v
}

/// The photos and videos in one folder (not its subfolders), newest first: a file opened from
/// another app is shown with its folder to swipe through.
pub fn folder_items(dir: &Path) -> Vec<MediaItem> {
    let mut known = KNOWN.lock().unwrap().take().unwrap_or_default();
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let p = e.path();
            if let Ok(md) = std::fs::metadata(&p) {
                if md.is_file() {
                    if let Some(i) = read_item(&p, &md, &mut known) {
                        out.push(i);
                    }
                }
            }
        }
    }
    *KNOWN.lock().unwrap() = Some(known);
    let favs = crate::data::favourites::all();
    for i in out.iter_mut() {
        i.favorite = favs.contains(&i.path.to_string_lossy().to_string());
        if i.is_video() && i.duration_ms == 0 {
            if let Some(v) = video::info(&i.path) {
                i.duration_ms = v.duration_ms;
                i.width = v.width;
                i.height = v.height;
            }
        }
    }
    out.sort_by(|a, b| b.date.cmp(&a.date).then(b.name.cmp(&a.name)));
    out
}

#[cfg(test)]
mod lib_tests {
    use super::*;

    /// Reads a synthetic library (GALLERYCTRL_TEST_LIB) end to end: scan, EXIF dates, thumbnails,
    /// animation frames and video frames. Skipped without one.
    #[test]
    fn synthetic_library() {
        let Ok(dir) = crate::test_env("GALLERYCTRL_TEST_LIB") else { return };
        let cache = std::env::temp_dir().join(format!("gc-thumbs-{}", std::process::id()));
        unsafe { std::env::set_var("XDG_CACHE_HOME", &cache) };
        let mut known = HashMap::new();
        let (mut out, mut dirs) = (vec![], vec![]);
        walk(Path::new(&dir), &mut out, &mut dirs, &mut known, 0);
        assert!(out.len() > 50, "{}", out.len());
        let cam = out.iter().find(|i| i.name == "IMG_0000.jpg").unwrap();
        assert_eq!((cam.width, cam.height), (1600, 1200));
        assert_eq!(super::super::meta::read_exif(&cam.path).unwrap().lat_lon.map(|(a, _)| a.round()), Some(51.0));
        for name in ["IMG_0001.jpg", "view_0.png", "spin.gif", "spin.webp", "clip.mp4", "ball.webm"] {
            let i = out.iter().find(|i| i.name == name).unwrap();
            let t = crate::media::thumbs::load_blocking(&i.path, i.mime, i.mtime, 128);
            assert!(t.is_some(), "thumbnail of {name}");
            // From the store the second time.
            assert!(crate::media::thumbs::load_blocking(&i.path, i.mime, i.mtime, 128).is_some());
        }
        let gif = out.iter().find(|i| i.name == "spin.gif").unwrap();
        let rx = crate::media::decode::animate(Some(gif.path.clone()), None);
        let f1 = rx.recv_blocking().expect("first frame");
        assert!(f1.delay_us > 0);
        rx.recv_blocking().expect("second frame");
        let still = out.iter().find(|i| i.name == "still.webp").unwrap();
        assert!(crate::media::decode::animate(Some(still.path.clone()), None).recv_blocking().is_err());
        let v = video::info(&out.iter().find(|i| i.name == "clip.mp4").unwrap().path).unwrap();
        assert_eq!((v.width, v.height, v.duration_ms / 1000), (640, 360, 5));
        // The burst of three near-identical shots is one group, the largest first.
        let groups = crate::media::duplicates::find(&out, &|_| {});
        let burst = groups.iter().find(|g| g.iter().any(|i| i.name.starts_with("burst"))).expect("burst group");
        assert_eq!(burst.len(), 3);
        assert_eq!(burst[0].name, "burst_0.jpg");
        assert_eq!(groups.len(), 2, "the burst, and the GIF and WebP of the same animation");
        // On this day: the 2023 and 2020 photos of today's date.
        let m = crate::media::onthisday::select(&out, crate::media::onthisday::today());
        assert_eq!(m.len(), 5);
        assert_eq!(m[0].1.0, 2023);
        std::fs::remove_dir_all(cache).ok();
    }
}
