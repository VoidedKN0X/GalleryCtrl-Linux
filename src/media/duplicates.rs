// SPDX-License-Identifier: GPL-3.0-only
//! The duplicate finder (Duplicates.kt, DuplicateGroups.kt): a 64-bit difference hash (dHash) and a
//! 3×3 grid of average colours of each photo's thumbnail; photos whose hashes differ in at most 4
//! bits and whose colours differ by at most 18 are one group, best (largest) first. Everything is
//! worked out on the phone, kept in memory only and forgotten when the app locks.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use gtk::prelude::*;

use crate::media::library::MediaItem;

pub const COLORS: usize = 27;
const MAX_DISTANCE: u32 = 4;
const MAX_COLOR: i32 = 18;

#[derive(Clone)]
struct Hashed {
    stamp: i64,
    hash: u64,
    colors: [u8; COLORS],
}

static KNOWN: Mutex<Option<HashMap<u64, Hashed>>> = Mutex::new(None);

fn stamp(i: &MediaItem) -> i64 {
    ((i.date.wrapping_mul(31).wrapping_add(i.size as i64)).wrapping_mul(31).wrapping_add(i.width as i64)).wrapping_mul(31).wrapping_add(i.height as i64)
}

pub fn clear() {
    *KNOWN.lock().unwrap() = None;
}

/// Area average of RGBA pixels into a gw×gh grid of RGB values.
fn grid(px: &[u8], w: usize, h: usize, stride: usize, gw: usize, gh: usize) -> Vec<[u32; 3]> {
    let mut out = vec![[0u32; 3]; gw * gh];
    for gy in 0..gh {
        let (y0, y1) = (gy * h / gh, ((gy + 1) * h / gh).max(gy * h / gh + 1).min(h));
        for gx in 0..gw {
            let (x0, x1) = (gx * w / gw, ((gx + 1) * w / gw).max(gx * w / gw + 1).min(w));
            let (mut acc, mut n) = ([0u64; 3], 0u64);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = y * stride + x * 4;
                    for c in 0..3 {
                        acc[c] += px[p + c] as u64;
                    }
                    n += 1;
                }
            }
            out[gy * gw + gx] = [(acc[0] / n.max(1)) as u32, (acc[1] / n.max(1)) as u32, (acc[2] / n.max(1)) as u32];
        }
    }
    out
}

fn luma(c: [u32; 3]) -> u32 {
    c[0] * 299 + c[1] * 587 + c[2] * 114
}

/// dHash and the colour grid of RGBA pixels.
pub fn hash_pixels(px: &[u8], w: usize, h: usize, stride: usize) -> (u64, [u8; COLORS]) {
    let g = grid(px, w, h, stride, 9, 8);
    let mut hash = 0u64;
    let mut bit = 0;
    for y in 0..8 {
        for x in 0..8 {
            if luma(g[y * 9 + x]) > luma(g[y * 9 + x + 1]) {
                hash |= 1 << bit;
            }
            bit += 1;
        }
    }
    let c = grid(px, w, h, stride, 3, 3);
    let mut colors = [0u8; COLORS];
    for i in 0..9 {
        for k in 0..3 {
            colors[i * 3 + k] = c[i][k] as u8;
        }
    }
    (hash, colors)
}

fn hash_texture(t: &gtk::gdk::Texture) -> (u64, [u8; COLORS]) {
    let (w, h) = (t.width() as usize, t.height() as usize);
    let mut d = gtk::gdk::TextureDownloader::new(t);
    d.set_format(gtk::gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = d.download_bytes();
    hash_pixels(&bytes, w, h, stride)
}

pub fn color_distance(colors: &[[u8; COLORS]], a: usize, b: usize) -> i32 {
    (0..COLORS).map(|k| (colors[a][k] as i32 - colors[b][k] as i32).abs()).max().unwrap_or(0)
}

/// Groups of 2 or more similar photos as indexes, in the order found; within a group the first
/// photo first, then the others in rising order. Uses the slicing trick (two hashes that differ in
/// at most d bits are equal in one of d + 1 slices) and gives exactly what comparing every pair gives.
pub fn group(hashes: &[u64], colors: &[[u8; COLORS]], max_distance: u32, max_color: i32) -> Vec<Vec<usize>> {
    let n = hashes.len();
    let slices = max_distance as usize + 1;
    if max_distance < 1 || slices > 8 || n < 2 {
        return group_all_pairs(hashes, colors, max_distance, max_color);
    }
    let from: Vec<usize> = (0..=slices).map(|s| s * 64 / slices).collect();
    let slice = |h: u64, s: usize| (h >> from[s]) & ((1u64 << (from[s + 1] - from[s])) - 1);
    let sorted: Vec<Vec<(u64, usize)>> = (0..slices).map(|s| {
        let mut v: Vec<(u64, usize)> = (0..n).map(|i| (slice(hashes[i], s), i)).collect();
        v.sort();
        v
    }).collect();
    let mut used = vec![false; n];
    let mut out = vec![];
    for i in 0..n {
        if used[i] {
            continue;
        }
        let mut cands = vec![];
        for (s, keys) in sorted.iter().enumerate() {
            let v = slice(hashes[i], s);
            let mut p = keys.partition_point(|k| *k < (v, i + 1));
            while p < n && keys[p].0 == v {
                cands.push(keys[p].1);
                p += 1;
            }
        }
        cands.sort();
        cands.dedup();
        let mut members = vec![];
        for j in cands {
            if !used[j] && (hashes[i] ^ hashes[j]).count_ones() <= max_distance && color_distance(colors, i, j) <= max_color {
                members.push(j);
                used[j] = true;
            }
        }
        if !members.is_empty() {
            let mut g = vec![i];
            g.extend(members);
            out.push(g);
        }
    }
    out
}

pub fn group_all_pairs(hashes: &[u64], colors: &[[u8; COLORS]], max_distance: u32, max_color: i32) -> Vec<Vec<usize>> {
    let n = hashes.len();
    let mut used = vec![false; n];
    let mut out = vec![];
    for i in 0..n {
        if used[i] {
            continue;
        }
        let mut g = vec![i];
        for j in i + 1..n {
            if !used[j] && (hashes[i] ^ hashes[j]).count_ones() <= max_distance && color_distance(colors, i, j) <= max_color {
                g.push(j);
                used[j] = true;
            }
        }
        if g.len() > 1 {
            out.push(g);
        }
    }
    out
}

/// Groups of 2+ similar photos, best (largest) first in each, biggest groups first. [progress] gets
/// 0..1. Call off the main thread.
pub fn find(items: &[MediaItem], progress: &(dyn Fn(f32) + Sync)) -> Vec<Vec<MediaItem>> {
    let photos: Vec<&MediaItem> = items.iter().filter(|i| !i.is_video()).collect();
    let slots: Vec<Mutex<Option<Hashed>>> = photos.iter().map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let known = KNOWN.lock().unwrap().clone().unwrap_or_default();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(item) = photos.get(i) else { break };
                let st = stamp(item);
                let h = known.get(&item.id).filter(|h| h.stamp == st).cloned().or_else(|| {
                    let t = crate::media::thumbs::load_blocking(&item.path, item.mime, item.mtime, 128)?;
                    let (hash, colors) = hash_texture(&t);
                    Some(Hashed { stamp: st, hash, colors })
                });
                *slots[i].lock().unwrap() = h;
                let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                if n % 20 == 1 {
                    progress((n - 1) as f32 / photos.len() as f32);
                }
            });
        }
    });
    progress(1.0);
    let mut kept = vec![];
    let mut hashes = vec![];
    let mut colors = vec![];
    let mut keep = HashMap::new();
    for (i, slot) in slots.into_iter().enumerate() {
        if let Some(h) = slot.into_inner().unwrap() {
            kept.push(photos[i]);
            hashes.push(h.hash);
            colors.push(h.colors);
            keep.insert(photos[i].id, h);
        }
    }
    *KNOWN.lock().unwrap() = Some(keep);
    let mut groups: Vec<Vec<MediaItem>> = group(&hashes, &colors, MAX_DISTANCE, MAX_COLOR)
        .into_iter()
        .map(|g| {
            let mut v: Vec<MediaItem> = g.into_iter().map(|i| kept[i].clone()).collect();
            v.sort_by(|a, b| (b.width as u64 * b.height as u64).cmp(&(a.width as u64 * a.height as u64)));
            v
        })
        .collect();
    groups.sort_by(|a, b| b.len().cmp(&a.len()));
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouping_matches_all_pairs() {
        let mut seed = 7u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut hashes = vec![];
        let mut colors = vec![];
        for _ in 0..400 {
            let base = if rnd() % 3 == 0 && !hashes.is_empty() { hashes[(rnd() % hashes.len() as u64) as usize] ^ (1 << (rnd() % 64)) } else { rnd() };
            hashes.push(base);
            let c = (rnd() % 4) as u8 * 10;
            colors.push([c; COLORS]);
        }
        assert_eq!(group(&hashes, &colors, 4, 18), group_all_pairs(&hashes, &colors, 4, 18));
        let px = vec![200u8; 16 * 16 * 4];
        let (h, c) = hash_pixels(&px, 16, 16, 64);
        assert_eq!(h, 0);
        assert_eq!(c[0], 200);
    }
}
