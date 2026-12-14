// SPDX-License-Identifier: GPL-3.0-only
//! Space taken by the library (StorageStats.kt), worked out from the sizes the library already
//! has, and the phone's free space.

use std::collections::HashMap;

use crate::media::library::MediaItem;

pub const LARGEST: usize = 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Share {
    pub name: String,
    pub count: usize,
    pub bytes: u64,
}

#[derive(Clone, Debug)]
pub struct Stats {
    pub total_count: usize,
    pub total_bytes: u64,
    pub photo_count: usize,
    pub photo_bytes: u64,
    pub video_count: usize,
    pub video_bytes: u64,
    pub folders: Vec<Share>,
    pub types: Vec<Share>,
    pub largest: Vec<MediaItem>,
}

/// "JPEG", "HEIC", "MP4": the part of the MIME type after the slash, or the extension when vague.
pub fn type_name(i: &MediaItem) -> String {
    let sub = i.mime.split_once('/').map(|x| x.1).unwrap_or("").to_lowercase();
    let n = match sub.as_str() {
        "" | "*" | "octet-stream" => i.name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default(),
        "jpeg" | "jpg" => "jpeg".into(),
        "quicktime" => "mov".into(),
        "x-matroska" => "mkv".into(),
        "3gpp" => "3gp".into(),
        s => s.trim_start_matches("x-").to_string(),
    };
    let n = n.to_uppercase();
    if n.trim().is_empty() { "?".into() } else { n }
}

fn sorted(m: HashMap<String, (usize, u64)>) -> Vec<Share> {
    let mut v: Vec<Share> = m.into_iter().map(|(name, (count, bytes))| Share { name, count, bytes }).collect();
    v.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.cmp(&b.name)));
    v
}

pub fn of(items: &[MediaItem]) -> Stats {
    let (mut pc, mut pb, mut vc, mut vb) = (0, 0u64, 0, 0u64);
    let mut folders: HashMap<i64, (String, usize, u64)> = HashMap::new();
    let mut types: HashMap<String, (usize, u64)> = HashMap::new();
    for i in items {
        if i.is_video() {
            vc += 1;
            vb += i.size;
        } else {
            pc += 1;
            pb += i.size;
        }
        let f = folders.entry(i.album_id).or_insert((i.album.clone(), 0, 0));
        f.1 += 1;
        f.2 += i.size;
        let t = types.entry(type_name(i)).or_insert((0, 0));
        t.0 += 1;
        t.1 += i.size;
    }
    let mut largest: Vec<MediaItem> = items.to_vec();
    largest.sort_by(|a, b| b.size.cmp(&a.size).then(a.id.cmp(&b.id)));
    largest.truncate(LARGEST);
    let mut fv: Vec<Share> = folders.into_values().map(|(name, count, bytes)| Share { name, count, bytes }).collect();
    fv.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.cmp(&b.name)));
    Stats { total_count: items.len(), total_bytes: pb + vb, photo_count: pc, photo_bytes: pb, video_count: vc, video_bytes: vb, folders: fv, types: sorted(types), largest }
}

/// Free and total bytes of the disk holding [path].
pub fn space(path: &std::path::Path) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let f = s.f_frsize as u64;
    Some((s.f_bavail as u64 * f, s.f_blocks as u64 * f))
}
