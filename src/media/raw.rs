// SPDX-License-Identifier: GPL-3.0-only
//! RAW photos (DNG): the phone's image loaders have no RAW developer, and read a DNG as a plain
//! TIFF: sensor data with 10 or 12 bits in 16 comes out black. GalleryCtrl develops them itself
//! (Android's ImageDecoder does it for the Android app): the sensor's Bayer data → black and white
//! levels → white balance as shot → the camera's colour matrix → sRGB, upright. Uncompressed
//! DNGs (what CameraCtrl and most phone cameras write) are developed; a DNG whose sensor data is
//! compressed shows its embedded preview instead.
//!
//! Everything here is plain arithmetic on bytes of a file that may be hostile: every offset and
//! size is checked, nothing is trusted to fit.

use std::ops::Range;

/// A developed picture: RGB, 8 bits, upright.
pub struct Developed {
    pub rgb: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// What a DNG offers.
pub enum Raw {
    Developed(Developed),
    /// The bytes of an embedded JPEG preview, and the EXIF orientation it must be turned by.
    Preview(Range<usize>, u16),
}

/// The largest sensor GalleryCtrl develops (pixels), and never more pixels than the file has bytes
/// (a pixel takes at least one): keeps a made-up header from asking for gigabytes.
const MAX_PIXELS: u64 = 250_000_000;

struct T<'a> {
    b: &'a [u8],
    le: bool,
}

#[derive(Clone, Copy)]
struct Entry {
    tag: u16,
    ty: u16,
    count: u32,
    field: usize,
}

impl T<'_> {
    fn u16(&self, o: usize) -> Option<u16> {
        let s = self.b.get(o..o.checked_add(2)?)?;
        Some(if self.le { u16::from_le_bytes([s[0], s[1]]) } else { u16::from_be_bytes([s[0], s[1]]) })
    }
    fn u32(&self, o: usize) -> Option<u32> {
        let s = self.b.get(o..o.checked_add(4)?)?;
        let a = [s[0], s[1], s[2], s[3]];
        Some(if self.le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) })
    }
    fn entries(&self, o: usize) -> Vec<Entry> {
        let Some(n) = self.u16(o) else { return vec![] };
        (0..n.min(512) as usize)
            .filter_map(|i| {
                let e = o + 2 + i * 12;
                Some(Entry { tag: self.u16(e)?, ty: self.u16(e + 2)?, count: self.u32(e + 4)?, field: e + 8 })
            })
            .collect()
    }
    fn unit(ty: u16) -> Option<usize> {
        Some(match ty {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => return None,
        })
    }
    /// Up to [max] values of an entry as numbers (rationals divided out).
    fn nums(&self, e: &Entry, max: usize) -> Vec<f64> {
        let Some(unit) = Self::unit(e.ty) else { return vec![] };
        let n = (e.count as usize).min(max);
        let total = unit.saturating_mul(e.count as usize);
        let at = if total <= 4 { e.field } else { self.u32(e.field).unwrap_or(u32::MAX) as usize };
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let Some(o) = at.checked_add(i * unit) else { break };
            let v = match e.ty {
                1 | 7 => self.b.get(o).map(|v| *v as f64),
                6 => self.b.get(o).map(|v| *v as i8 as f64),
                3 => self.u16(o).map(|v| v as f64),
                8 => self.u16(o).map(|v| v as i16 as f64),
                4 | 13 => self.u32(o).map(|v| v as f64),
                9 => self.u32(o).map(|v| v as i32 as f64),
                5 => self.u32(o).zip(self.u32(o + 4)).map(|(n, d)| if d == 0 { 0.0 } else { n as f64 / d as f64 }),
                10 => self.u32(o).zip(self.u32(o + 4)).map(|(n, d)| if d == 0 { 0.0 } else { n as i32 as f64 / d as i32 as f64 }),
                11 => self.u32(o).map(|v| f32::from_bits(v) as f64),
                _ => None,
            };
            match v {
                Some(v) if v.is_finite() => out.push(v),
                _ => break,
            }
        }
        out
    }
    fn num(&self, e: &Entry) -> Option<f64> {
        self.nums(e, 1).first().copied()
    }
}

#[derive(Default, Clone)]
struct Ifd {
    sub_type: u32,
    w: u32,
    h: u32,
    bits: u32,
    compression: u32,
    photometric: u32,
    spp: u32,
    rows_per_strip: u32,
    strips: Vec<(usize, usize)>,
    tile: (u32, u32),
    tiles: Vec<(usize, usize)>,
    cfa_dim: (u32, u32),
    cfa: Vec<u8>,
    black_dim: (u32, u32),
    black: Vec<f64>,
    white: Option<f64>,
    lin: Vec<u16>,
    active: Option<[u32; 4]>,
    jpeg: Option<(usize, usize)>,
    subs: Vec<usize>,
}

fn read_ifd(t: &T, at: usize) -> Ifd {
    let mut d = Ifd { bits: 1, compression: 1, spp: 1, rows_per_strip: u32::MAX, black_dim: (1, 1), ..Default::default() };
    let (mut offs, mut counts, mut toffs, mut tcounts) = (vec![], vec![], vec![], vec![]);
    let (mut jo, mut jl) = (None, None);
    for e in t.entries(at) {
        let n = |d: u32| t.num(&e).map(|v| v.max(0.0) as u32).unwrap_or(d);
        match e.tag {
            0x00FE => d.sub_type = n(0),
            0x0100 => d.w = n(0),
            0x0101 => d.h = n(0),
            0x0102 => d.bits = n(1),
            0x0103 => d.compression = n(1),
            0x0106 => d.photometric = n(0),
            0x0111 => offs = t.nums(&e, 1 << 16),
            0x0115 => d.spp = n(1),
            0x0116 => d.rows_per_strip = n(u32::MAX),
            0x0117 => counts = t.nums(&e, 1 << 16),
            0x0142 => d.tile.0 = n(0),
            0x0143 => d.tile.1 = n(0),
            0x0144 => toffs = t.nums(&e, 1 << 16),
            0x0145 => tcounts = t.nums(&e, 1 << 16),
            0x014A => d.subs = t.nums(&e, 16).into_iter().map(|v| v as usize).collect(),
            0x0201 => jo = t.num(&e),
            0x0202 => jl = t.num(&e),
            0x828D => {
                let v = t.nums(&e, 2);
                if v.len() == 2 {
                    d.cfa_dim = (v[0] as u32, v[1] as u32);
                }
            }
            0x828E => d.cfa = t.nums(&e, 16).into_iter().map(|v| v as u8).collect(),
            0xC618 => d.lin = t.nums(&e, 65536).into_iter().map(|v| v.clamp(0.0, 65535.0) as u16).collect(),
            0xC619 => {
                let v = t.nums(&e, 2);
                if v.len() == 2 {
                    d.black_dim = (v[0] as u32, v[1] as u32);
                }
            }
            0xC61A => d.black = t.nums(&e, 16),
            0xC61D => d.white = t.num(&e),
            0xC68D => {
                let v = t.nums(&e, 4);
                if v.len() == 4 {
                    d.active = Some([v[0] as u32, v[1] as u32, v[2] as u32, v[3] as u32]);
                }
            }
            _ => {}
        }
    }
    let pair = |o: Vec<f64>, c: Vec<f64>| o.into_iter().zip(c).map(|(o, c)| (o as usize, c as usize)).collect::<Vec<_>>();
    d.strips = pair(offs, counts);
    d.tiles = pair(toffs, tcounts);
    if let (Some(o), Some(l)) = (jo, jl) {
        d.jpeg = Some((o as usize, l as usize));
    }
    d
}

/// Whether [b] starts a DNG: a TIFF whose first directory carries DNGVersion.
pub fn is_dng(b: &[u8]) -> bool {
    let le = match b.get(..4) {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => return false,
    };
    let t = T { b, le };
    let Some(ifd0) = t.u32(4) else { return false };
    t.entries(ifd0 as usize).iter().any(|e| e.tag == 0xC612)
}

struct File {
    ifds: Vec<Ifd>,
    orientation: u16,
    matrix: Option<[f64; 9]>,
    neutral: Option<[f64; 3]>,
    baseline_ev: Option<f64>,
}

fn parse(b: &[u8]) -> Option<(T<'_>, File)> {
    let le = match b.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let t = T { b, le };
    let ifd0 = t.u32(4)? as usize;
    let mut f = File { ifds: vec![], orientation: 1, matrix: None, neutral: None, baseline_ev: None };
    let (mut m1, mut m2) = (None, None);
    for e in t.entries(ifd0) {
        match e.tag {
            0x0112 => f.orientation = t.num(&e).unwrap_or(1.0) as u16,
            0xC621 | 0xC622 => {
                let v = t.nums(&e, 9);
                if v.len() == 9 {
                    let mut m = [0.0; 9];
                    m.copy_from_slice(&v);
                    if e.tag == 0xC621 { m1 = Some(m) } else { m2 = Some(m) }
                }
            }
            0xC628 => {
                let v = t.nums(&e, 3);
                if v.len() == 3 && v.iter().all(|x| *x > 0.0) {
                    f.neutral = Some([v[0], v[1], v[2]]);
                }
            }
            0xC62A => f.baseline_ev = t.num(&e),
            _ => {}
        }
    }
    // The second matrix is the daylight one when a camera gives two.
    f.matrix = m2.or(m1);
    let first = read_ifd(&t, ifd0);
    let subs = first.subs.clone();
    f.ifds.push(first);
    for s in subs {
        f.ifds.push(read_ifd(&t, s));
    }
    // Previews may also hang on the chain of directories.
    let mut next = ifd0;
    for _ in 0..4 {
        let Some(n) = t.u16(next) else { break };
        let Some(o) = t.u32(next + 2 + n as usize * 12) else { break };
        if o == 0 {
            break;
        }
        next = o as usize;
        f.ifds.push(read_ifd(&t, next));
    }
    Some((t, f))
}

/// The sensor's values, one u16 per pixel of the whole stored picture; None when GalleryCtrl
/// can't read the layout (compressed data, more than one sample per pixel).
fn samples(t: &T, d: &Ifd) -> Option<Vec<u16>> {
    let (w, h) = (d.w as usize, d.h as usize);
    if d.compression != 1 || d.spp != 1 || !matches!(d.bits, 8 | 10 | 12 | 14 | 16) || w == 0 || h == 0 || (w as u64) * (h as u64) > MAX_PIXELS.min(t.b.len() as u64) {
        return None;
    }
    let mut out = vec![0u16; w * h];
    // One block of rows (a strip, or a tile) into its place.
    let mut block = |data: &[u8], x0: usize, y0: usize, bw: usize, bh: usize| -> Option<()> {
        let row_bytes = (bw * d.bits as usize).div_ceil(8);
        for y in 0..bh {
            if y0 + y >= h {
                break;
            }
            let row = data.get(y * row_bytes..(y + 1) * row_bytes)?;
            let n = bw.min(w.saturating_sub(x0));
            let dst = &mut out[(y0 + y) * w + x0..(y0 + y) * w + x0 + n];
            match d.bits {
                8 => dst.iter_mut().zip(row).for_each(|(o, v)| *o = *v as u16),
                16 => dst.iter_mut().zip(row.chunks_exact(2)).for_each(|(o, v)| *o = if t.le { u16::from_le_bytes([v[0], v[1]]) } else { u16::from_be_bytes([v[0], v[1]]) }),
                bits => {
                    // Packed, most significant bit first (TIFF's FillOrder 1).
                    let (mut acc, mut have, mut i) = (0u32, 0u32, 0usize);
                    for o in dst.iter_mut() {
                        while have < bits {
                            acc = (acc << 8) | *row.get(i)? as u32;
                            i += 1;
                            have += 8;
                        }
                        have -= bits;
                        *o = ((acc >> have) & ((1 << bits) - 1)) as u16;
                    }
                }
            }
        }
        Some(())
    };
    if !d.tiles.is_empty() && d.tile.0 > 0 && d.tile.1 > 0 {
        let (tw, th) = (d.tile.0 as usize, d.tile.1 as usize);
        let across = w.div_ceil(tw);
        for (i, (o, c)) in d.tiles.iter().enumerate() {
            let data = t.b.get(*o..o.checked_add(*c)?)?;
            block(data, (i % across) * tw, (i / across) * th, tw, th)?;
        }
    } else if !d.strips.is_empty() {
        let rps = (d.rows_per_strip as usize).min(h).max(1);
        for (i, (o, c)) in d.strips.iter().enumerate() {
            let data = t.b.get(*o..o.checked_add(*c)?)?;
            block(data, 0, i * rps, w, rps.min(h.saturating_sub(i * rps)))?;
        }
    } else {
        return None;
    }
    Some(out)
}

fn inverse(m: &[f64; 9]) -> Option<[f64; 9]> {
    let det = m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6]) + m[2] * (m[3] * m[7] - m[4] * m[6]);
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let d = 1.0 / det;
    Some([
        (m[4] * m[8] - m[5] * m[7]) * d,
        (m[2] * m[7] - m[1] * m[8]) * d,
        (m[1] * m[5] - m[2] * m[4]) * d,
        (m[5] * m[6] - m[3] * m[8]) * d,
        (m[0] * m[8] - m[2] * m[6]) * d,
        (m[2] * m[3] - m[0] * m[5]) * d,
        (m[3] * m[7] - m[4] * m[6]) * d,
        (m[1] * m[6] - m[0] * m[7]) * d,
        (m[0] * m[4] - m[1] * m[3]) * d,
    ])
}

/// White-balanced camera RGB → linear sRGB, from the DNG's XYZ → camera matrix: sRGB → camera,
/// each row scaled so white stays white, inverted.
fn camera_to_srgb(cm: Option<[f64; 9]>) -> [f32; 9] {
    const ID: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    const SRGB_TO_XYZ: [f64; 9] = [0.4124, 0.3576, 0.1805, 0.2126, 0.7152, 0.0722, 0.0193, 0.1192, 0.9505];
    let Some(cm) = cm else { return ID };
    let mut m = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            m[r * 3 + c] = (0..3).map(|k| cm[r * 3 + k] * SRGB_TO_XYZ[k * 3 + c]).sum();
        }
        let sum: f64 = m[r * 3..r * 3 + 3].iter().sum();
        if sum.abs() < 1e-9 {
            return ID;
        }
        m[r * 3..r * 3 + 3].iter_mut().for_each(|v| *v /= sum);
    }
    match inverse(&m) {
        Some(i) if i.iter().all(|v| v.is_finite() && v.abs() < 16.0) => i.map(|v| v as f32),
        _ => ID,
    }
}

fn gamma_table() -> Vec<u8> {
    (0..4096)
        .map(|i| {
            let v = i as f32 / 4095.0;
            let s = if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8
        })
        .collect()
}

/// Turns RGB pixels upright for EXIF [orientation] (1 to 8).
pub fn upright(rgb: Vec<u8>, w: u32, h: u32, orientation: u16) -> Developed {
    if !(2..=8).contains(&orientation) {
        return Developed { rgb, width: w, height: h };
    }
    let (w, h) = (w as usize, h as usize);
    let turned = orientation >= 5;
    let (ow, oh) = if turned { (h, w) } else { (w, h) };
    let mut out = vec![0u8; ow * oh * 3];
    for oy in 0..oh {
        for ox in 0..ow {
            let (sx, sy) = match orientation {
                2 => (w - 1 - ox, oy),
                3 => (w - 1 - ox, h - 1 - oy),
                4 => (ox, h - 1 - oy),
                5 => (oy, ox),
                6 => (oy, h - 1 - ox),
                7 => (w - 1 - oy, h - 1 - ox),
                _ => (w - 1 - oy, ox),
            };
            let (s, o) = ((sy * w + sx) * 3, (oy * ow + ox) * 3);
            out[o..o + 3].copy_from_slice(&rgb[s..s + 3]);
        }
    }
    Developed { rgb: out, width: ow as u32, height: oh as u32 }
}

/// The stored size and EXIF orientation of the sensor picture in a DNG (for the Info sheet).
pub fn size(b: &[u8]) -> Option<(u32, u32)> {
    let (_, f) = parse(b)?;
    let d = f.ifds.iter().filter(|d| d.photometric == 32803 || d.photometric == 34892).max_by_key(|d| d.w as u64 * d.h as u64)?;
    let (w, h) = match d.active {
        Some([t, l, b, r]) if b > t && r > l && b <= d.h && r <= d.w => (r - l, b - t),
        _ => (d.w, d.h),
    };
    (w > 0 && h > 0).then_some((w, h))
}

/// Develops the DNG in [b] to at most [max_edge] pixels on its longer side (0: full size), or says
/// where its preview is. None: not a DNG GalleryCtrl can show.
pub fn develop(b: &[u8], max_edge: u32) -> Option<Raw> {
    let (t, f) = parse(b)?;
    let raw = f.ifds.iter().filter(|d| d.photometric == 32803 && d.cfa_dim == (2, 2) && d.cfa.len() >= 4 && d.cfa.iter().take(4).all(|c| *c < 3)).max_by_key(|d| d.w as u64 * d.h as u64);
    if let Some(d) = raw {
        if let Some(px) = samples(&t, d) {
            return Some(Raw::Developed(render(&f, d, px, max_edge)));
        }
    }
    // The largest embedded JPEG (a preview directory, or an old-style thumbnail).
    let mut best: Option<(u64, Range<usize>)> = None;
    for d in &f.ifds {
        let range = match (d.compression, d.strips.as_slice(), d.jpeg) {
            (7, [(o, c)], _) if d.photometric == 6 => Some(*o..o.checked_add(*c)?),
            (_, _, Some((o, l))) => Some(o..o.checked_add(l)?),
            _ => None,
        };
        if let Some(r) = range {
            if b.get(r.clone()).is_some_and(|j| j.starts_with(&[0xFF, 0xD8])) {
                let area = (d.w as u64 * d.h as u64).max(r.len() as u64 / 4);
                if best.as_ref().is_none_or(|(a, _)| area > *a) {
                    best = Some((area, r));
                }
            }
        }
    }
    best.map(|(_, r)| Raw::Preview(r, f.orientation))
}

fn render(f: &File, d: &Ifd, px: Vec<u16>, max_edge: u32) -> Developed {
    let (fw, fh) = (d.w as usize, d.h as usize);
    // The part of the sensor that holds the picture.
    let (oy, ox, h, w) = match d.active {
        Some([t, l, b, r]) if b > t && r > l && b as usize <= fh && r as usize <= fw => (t as usize, l as usize, (b - t) as usize, (r - l) as usize),
        _ => (0, 0, fh, fw),
    };
    let top = (1u32 << d.bits.min(16)) - 1;
    let lin = |v: u16| -> f64 { if d.lin.is_empty() { v as f64 } else { d.lin[(v as usize).min(d.lin.len() - 1)] as f64 } };
    let white = d.white.filter(|w| *w > 0.0).unwrap_or(if d.lin.is_empty() { top as f64 } else { 65535.0 });
    // The black level of each place in the 2×2 pattern.
    let black = |pos: usize| -> f64 {
        let (by, bx) = (d.black_dim.0.max(1) as usize, d.black_dim.1.max(1) as usize);
        if d.black.is_empty() {
            0.0
        } else if d.black.len() >= by * bx {
            d.black[((pos >> 1) % by) * bx + (pos & 1) % bx]
        } else {
            d.black[0]
        }
    };
    let neutral = f.neutral.unwrap_or([1.0, 1.0, 1.0]);
    let wb = [neutral[1] / neutral[0], 1.0, neutral[1] / neutral[2]];
    let cfa = [d.cfa[0] as usize, d.cfa[1] as usize, d.cfa[2] as usize, d.cfa[3] as usize];
    // Sensor value → white-balanced linear light (0 to 1 and beyond), per place in the pattern.
    let n = top as usize + 1;
    let mut lut = vec![0f32; 4 * n];
    for pos in 0..4 {
        let (bl, g) = (black(pos), wb[cfa[pos]]);
        let range = (white - bl).max(1.0);
        for v in 0..n {
            lut[pos * n + v] = (((lin(v as u16) - bl) / range).max(0.0) * g) as f32;
        }
    }
    let at = |x: usize, y: usize| -> f32 {
        let pos = ((y & 1) << 1) | (x & 1);
        lut[pos * n + (px[(oy + y) * fw + ox + x] as usize).min(n - 1)]
    };
    // Linear camera RGB, either one pixel per k×k block (fast, for thumbnails and fitting the
    // screen) or every pixel with its missing colours from its neighbours (full size).
    let long = w.max(h);
    let full = max_edge == 0 || long / 2 < max_edge as usize;
    let (ow, oh, cam): (usize, usize, Vec<f32>) = if full && w >= 3 && h >= 3 {
        let mut out = vec![0f32; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let (mut sum, mut cnt) = ([0f32; 3], [0f32; 3]);
                for yy in y.saturating_sub(1)..(y + 2).min(h) {
                    for xx in x.saturating_sub(1)..(x + 2).min(w) {
                        let c = cfa[((yy & 1) << 1) | (xx & 1)];
                        sum[c] += at(xx, yy);
                        cnt[c] += 1.0;
                    }
                }
                let own = cfa[((y & 1) << 1) | (x & 1)];
                let o = (y * w + x) * 3;
                for c in 0..3 {
                    out[o + c] = if c == own { at(x, y) } else if cnt[c] > 0.0 { sum[c] / cnt[c] } else { 0.0 };
                }
            }
        }
        (w, h, out)
    } else {
        let k = if max_edge == 0 { 2 } else { (long.div_ceil(max_edge as usize).div_ceil(2) * 2).max(2) };
        let (ow, oh) = ((w / k).max(1), (h / k).max(1));
        let mut out = vec![0f32; ow * oh * 3];
        for y in 0..oh {
            for x in 0..ow {
                let (mut sum, mut cnt) = ([0f32; 3], [0f32; 3]);
                for yy in y * k..((y + 1) * k).min(h) {
                    for xx in x * k..((x + 1) * k).min(w) {
                        let c = cfa[((yy & 1) << 1) | (xx & 1)];
                        sum[c] += at(xx, yy);
                        cnt[c] += 1.0;
                    }
                }
                let o = (y * ow + x) * 3;
                for c in 0..3 {
                    out[o + c] = if cnt[c] > 0.0 { sum[c] / cnt[c] } else { 0.0 };
                }
            }
        }
        (ow, oh, out)
    };
    // Exposure: the file's own correction when it has one; otherwise a dark frame is lifted so its
    // brightest parts reach white (a RAW file holds what the sensor saw, before the camera's own
    // brightening), never more than two stops and never darker.
    let gain = match f.baseline_ev {
        Some(ev) => 2f32.powf(ev.clamp(-4.0, 4.0) as f32),
        None => {
            let mut hist = [0u32; 1024];
            let step = (cam.len() / 3 / 200_000).max(1);
            let mut count = 0u32;
            for p in cam.chunks_exact(3).step_by(step) {
                let v = p[0].max(p[1]).max(p[2]);
                hist[((v.clamp(0.0, 1.0)) * 1023.0) as usize] += 1;
                count += 1;
            }
            let mut acc = 0u32;
            let mut p99 = 1.0f32;
            for (i, c) in hist.iter().enumerate() {
                acc += c;
                if acc as f64 >= count as f64 * 0.995 {
                    p99 = (i as f32 + 1.0) / 1024.0;
                    break;
                }
            }
            (0.95 / p99.max(1e-3)).clamp(1.0, 4.0)
        }
    };
    let m = camera_to_srgb(f.matrix);
    let gamma = gamma_table();
    let mut rgb = vec![0u8; ow * oh * 3];
    for (o, p) in rgb.chunks_exact_mut(3).zip(cam.chunks_exact(3)) {
        // A blown-out sensor has no colour: every channel stops at the same white.
        let c = [(p[0] * gain).min(1.0), (p[1] * gain).min(1.0), (p[2] * gain).min(1.0)];
        for r in 0..3 {
            let v = m[r * 3] * c[0] + m[r * 3 + 1] * c[1] + m[r * 3 + 2] * c[2];
            o[r] = gamma[(v.clamp(0.0, 1.0) * 4095.0 + 0.5) as usize];
        }
    }
    upright(rgb, ow as u32, oh as u32, f.orientation)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn entry(out: &mut Vec<u8>, extra: &mut Vec<u8>, base: usize, tag: u16, ty: u16, vals: &[u32]) {
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&ty.to_le_bytes());
        let unit = T::unit(ty).unwrap();
        let count = if ty == 5 || ty == 10 { vals.len() / 2 } else { vals.len() };
        out.extend_from_slice(&(count as u32).to_le_bytes());
        let mut data = vec![];
        for v in vals {
            match unit {
                1 => data.push(*v as u8),
                2 => data.extend_from_slice(&(*v as u16).to_le_bytes()),
                _ => data.extend_from_slice(&v.to_le_bytes()),
            }
        }
        if data.len() <= 4 {
            data.resize(4, 0);
            out.extend_from_slice(&data);
        } else {
            out.extend_from_slice(&((base + extra.len()) as u32).to_le_bytes());
            extra.extend_from_slice(&data);
        }
    }

    /// A DNG as CameraCtrl writes it: one directory, 16-bit little-endian samples of a [bits]-bit
    /// sensor in one strip, black level 64 (of 1023), pattern [cfa], neutral [n] (×10000).
    pub fn dng(w: u32, h: u32, bits: u32, cfa: [u8; 4], orientation: u16, n: [u32; 3], px: &[u16]) -> Vec<u8> {
        let white = (1u32 << bits) - 1;
        let tags: Vec<(u16, u16, Vec<u32>)> = vec![
            (0x00FE, 4, vec![0]),
            (0x0100, 4, vec![w]),
            (0x0101, 4, vec![h]),
            (0x0102, 3, vec![16]),
            (0x0103, 3, vec![1]),
            (0x0106, 3, vec![32803]),
            (0x0111, 4, vec![0]),
            (0x0112, 3, vec![orientation as u32]),
            (0x0115, 3, vec![1]),
            (0x0116, 4, vec![h]),
            (0x0117, 4, vec![w * h * 2]),
            (0x828D, 3, vec![2, 2]),
            (0x828E, 1, cfa.iter().map(|c| *c as u32).collect()),
            (0xC612, 1, vec![1, 4, 0, 0]),
            (0xC61A, 5, vec![64 * (white + 1) / 1024 * 10000, 10000]),
            (0xC61D, 4, vec![white]),
            (0xC628, 5, vec![n[0], 10000, n[1], 10000, n[2], 10000]),
        ];
        let dir = 2 + tags.len() * 12 + 4;
        let base = 8 + dir;
        let (mut out, mut extra) = (vec![], vec![]);
        // Sizes of the out-of-line values first, to know where the strip starts.
        let mut probe = (vec![], vec![]);
        for (tag, ty, v) in &tags {
            entry(&mut probe.0, &mut probe.1, base, *tag, *ty, v);
        }
        let strip = base + probe.1.len();
        for (tag, ty, v) in &tags {
            let v = if *tag == 0x0111 { vec![strip as u32] } else { v.clone() };
            entry(&mut out, &mut extra, base, *tag, *ty, &v);
        }
        let mut f = b"II*\0".to_vec();
        f.extend_from_slice(&8u32.to_le_bytes());
        f.extend_from_slice(&(tags.len() as u16).to_le_bytes());
        f.extend_from_slice(&out);
        f.extend_from_slice(&0u32.to_le_bytes());
        f.extend_from_slice(&extra);
        for v in px {
            f.extend_from_slice(&v.to_le_bytes());
        }
        f
    }

    fn dev(b: &[u8], edge: u32) -> Developed {
        match develop(b, edge) {
            Some(Raw::Developed(d)) => d,
            _ => panic!("not developed"),
        }
    }

    /// The regression this module exists for: a 10-bit sensor's mid grey and white must not come
    /// out black (read as 16-bit TIFF grey they are 1 % of full scale).
    #[test]
    fn ten_bits_are_not_black() {
        let (w, h) = (8u32, 6u32);
        // Uniform light: 64 is black, 1023 white; 543 is half way.
        let grey: Vec<u16> = vec![543; (w * h) as usize];
        let d = dev(&dng(w, h, 10, [1, 0, 2, 1], 1, [10000, 10000, 10000], &grey), 0);
        assert_eq!((d.width, d.height), (8, 6));
        // The frame is lifted to white (its brightest value becomes ~0.95): bright, neutral.
        assert!(d.rgb.iter().all(|v| *v > 240), "{:?}", &d.rgb[..6]);
        let white: Vec<u16> = vec![1023; (w * h) as usize];
        assert!(dev(&dng(w, h, 10, [1, 0, 2, 1], 1, [10000, 10000, 10000], &white), 0).rgb.iter().all(|v| *v == 255));
        let black: Vec<u16> = vec![64; (w * h) as usize];
        assert!(dev(&dng(w, h, 10, [1, 0, 2, 1], 1, [10000, 10000, 10000], &black), 0).rgb.iter().all(|v| *v == 0));
    }

    #[test]
    fn colours_white_balance_and_sizes() {
        let (w, h) = (16u32, 8u32);
        // GRBG (CameraCtrl's main sensor): a red-lit left half, blue-lit right half, with a white
        // patch in the last block so the exposure is left alone.
        let cfa = [1u8, 0, 2, 1];
        let mut px = vec![64u16; (w * h) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let c = cfa[((y & 1) << 1) | (x & 1)];
                let left = x < 8;
                px[y * w as usize + x] = if (c == 0 && left) || (c == 2 && !left) { 1023 } else { 64 };
            }
        }
        let d = dev(&dng(w, h, 10, cfa, 1, [10000, 10000, 10000], &px), 4);
        // Fitted to 4: blocks of 4×4 sensor pixels.
        assert_eq!((d.width, d.height), (4, 2));
        assert_eq!(&d.rgb[..3], &[255, 0, 0]);
        assert_eq!(&d.rgb[9..12], &[0, 0, 255]);
        // Full size keeps every pixel, and the colours.
        let d = dev(&dng(w, h, 10, cfa, 1, [10000, 10000, 10000], &px), 0);
        assert_eq!((d.width, d.height), (16, 8));
        assert_eq!(&d.rgb[3 * 2..3 * 2 + 3], &[255, 0, 0]);
        // Neutral (0.5, 1, 0.5): red and blue count double, so a sensor grey with half the red
        // and blue is white.
        let mut grey = vec![0u16; (w * h) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let c = cfa[((y & 1) << 1) | (x & 1)];
                grey[y * w as usize + x] = if c == 1 { 1023 } else { 64 + (1023 - 64) / 2 };
            }
        }
        let d = dev(&dng(w, h, 10, cfa, 1, [5000, 10000, 5000], &grey), 0);
        assert!(d.rgb.iter().all(|v| *v >= 254), "{:?}", &d.rgb[..6]);
    }

    #[test]
    fn upright_and_hostile() {
        // Orientation 6 (turn right): a 4×2 sensor becomes 2 wide, 4 high; its top-left pixel
        // block ends up top-right.
        let (w, h) = (4u32, 2u32);
        let mut px = vec![64u16; 8];
        px[0] = 1023;
        px[1] = 1023;
        px[4] = 1023;
        px[5] = 1023;
        let d = dev(&dng(w, h, 10, [0, 1, 1, 2], 6, [10000, 10000, 10000], &px), 2);
        assert_eq!((d.width, d.height), (1, 2));
        assert!(d.rgb[0] > 200 && d.rgb[3] == 0, "{:?}", d.rgb);
        let r = upright(vec![1, 1, 1, 2, 2, 2], 2, 1, 6);
        assert_eq!((r.width, r.height, r.rgb), (1, 2, vec![1, 1, 1, 2, 2, 2]));
        let r = upright(vec![1, 1, 1, 2, 2, 2], 2, 1, 8);
        assert_eq!(r.rgb, vec![2, 2, 2, 1, 1, 1]);
        let r = upright(vec![1, 1, 1, 2, 2, 2], 2, 1, 3);
        assert_eq!(r.rgb, vec![2, 2, 2, 1, 1, 1]);
        // Cut short, or lying about its size: no picture, no panic.
        let good = dng(8, 6, 10, [1, 0, 2, 1], 1, [10000, 10000, 10000], &vec![500; 48]);
        assert!(is_dng(&good));
        assert_eq!(size(&good), Some((8, 6)));
        for cut in [0, 3, 9, 40, 200, good.len() - 1] {
            let _ = develop(&good[..cut], 0);
            let _ = size(&good[..cut]);
            let _ = is_dng(&good[..cut]);
        }
        assert!(develop(&good[..good.len() - 1], 0).is_none());
        let mut seed = 12345u32;
        for _ in 0..3000 {
            let mut b = good.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let i = (seed >> 8) as usize % 260;
                b[i] = (seed >> 24) as u8;
            }
            let _ = develop(&b, 0);
            let _ = develop(&b, 2);
            let _ = size(&b);
        }
        assert!(!is_dng(b"II*\0\x08\0\0\0\0\0"));
    }

    #[test]
    fn packed_twelve_bits_big_endian() {
        // MM file, 12 bits packed, 2×2 RGGB, one strip: values 4095, 0, 0, 4095.
        let mut f = b"MM\0*".to_vec();
        f.extend_from_slice(&8u32.to_be_bytes());
        let tags: Vec<(u16, u16, u32, [u8; 4])> = vec![
            (0x0100, 3, 1, [0, 2, 0, 0]),
            (0x0101, 3, 1, [0, 2, 0, 0]),
            (0x0102, 3, 1, [0, 12, 0, 0]),
            (0x0103, 3, 1, [0, 1, 0, 0]),
            (0x0106, 3, 1, [0x80, 0x23, 0, 0]),
            (0x0111, 4, 1, [0, 0, 0, 146]),
            (0x0116, 3, 1, [0, 2, 0, 0]),
            (0x0117, 4, 1, [0, 0, 0, 6]),
            (0x828D, 3, 2, [0, 2, 0, 2]),
            (0x828E, 1, 4, [0, 1, 1, 2]),
            (0xC612, 1, 4, [1, 4, 0, 0]),
        ];
        f.extend_from_slice(&(tags.len() as u16).to_be_bytes());
        for (tag, ty, n, v) in &tags {
            f.extend_from_slice(&tag.to_be_bytes());
            f.extend_from_slice(&ty.to_be_bytes());
            f.extend_from_slice(&n.to_be_bytes());
            f.extend_from_slice(v);
        }
        f.extend_from_slice(&0u32.to_be_bytes());
        assert_eq!(f.len(), 8 + 2 + 11 * 12 + 4);
        f.extend_from_slice(&[0xFF, 0xF0, 0x00, 0x00, 0x0F, 0xFF]);
        let d = dev(&f, 1);
        assert_eq!((d.width, d.height), (1, 1));
        // Red and blue at full, green at nothing: magenta.
        assert_eq!(d.rgb, vec![255, 0, 255]);
    }
}
