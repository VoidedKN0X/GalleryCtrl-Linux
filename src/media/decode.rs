// SPDX-License-Identifier: GPL-3.0-only
//! Photo decoding through glycin (the phone's own image loaders, the ones GTK and the file manager
//! use, each running sandboxed): JPEG, PNG, WebP, GIF, HEIC/HEIF, AVIF, TIFF, BMP and ICO (never JPEG XL or a
//! drawing: see picsize.rs), upright (EXIF orientation applied), scaled while decoding when asked, and animations frame by
//! frame (Android's ImageDecoder and AnimatedImageDrawable).

use std::ffi::c_void;
use std::path::Path;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib};

use crate::picsize;
use glib::translate::*;

#[link(name = "glycin-2")]
unsafe extern "C" {
    fn gly_loader_new(file: *mut gio::ffi::GFile) -> *mut c_void;
    fn gly_loader_new_for_bytes(bytes: *mut glib::ffi::GBytes) -> *mut c_void;
    fn gly_loader_set_accepted_memory_formats(loader: *mut c_void, selection: u32);
    fn gly_loader_load(loader: *mut c_void, error: *mut *mut glib::ffi::GError) -> *mut c_void;
    fn gly_frame_request_new() -> *mut c_void;
    fn gly_frame_request_set_scale(request: *mut c_void, width: u32, height: u32);
    fn gly_image_get_specific_frame(image: *mut c_void, request: *mut c_void, error: *mut *mut glib::ffi::GError) -> *mut c_void;
    fn gly_image_next_frame(image: *mut c_void, error: *mut *mut glib::ffi::GError) -> *mut c_void;
    fn gly_image_get_width(image: *mut c_void) -> u32;
    fn gly_image_get_height(image: *mut c_void) -> u32;
    fn gly_frame_get_delay(frame: *mut c_void) -> i64;
    fn gly_frame_get_width(frame: *mut c_void) -> u32;
    fn gly_frame_get_height(frame: *mut c_void) -> u32;
    fn gly_frame_get_stride(frame: *mut c_void) -> u32;
    fn gly_frame_get_buf_bytes(frame: *mut c_void) -> *mut glib::ffi::GBytes;
    fn gly_frame_get_memory_format(frame: *mut c_void) -> i32;
}

const SEL_R8G8B8A8_PREMULTIPLIED: u32 = 1 << 2;
const SEL_R8G8B8A8: u32 = 1 << 5;
const SEL_R8G8B8: u32 = 1 << 7;

/// A GObject owned here, released when dropped.
struct Obj(*mut c_void);
impl Drop for Obj {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { glib::gobject_ffi::g_object_unref(self.0 as *mut _) };
        }
    }
}
// glycin's objects are thread-safe GObjects; each is used by one thread at a time here.
unsafe impl Send for Obj {}

fn check(p: *mut c_void, err: *mut glib::ffi::GError) -> Result<Obj, String> {
    if p.is_null() {
        let msg = if err.is_null() { "can't decode".to_string() } else { unsafe { glib::Error::from_glib_full(err) }.message().to_string() };
        return Err(msg);
    }
    if !err.is_null() {
        unsafe { glib::ffi::g_error_free(err) };
    }
    Ok(Obj(p))
}

/// An opened picture: its size and its frames.
pub struct Image {
    img: Obj,
    _loader: Obj,
}

pub enum Source<'a> {
    File(&'a Path),
    Bytes(glib::Bytes),
}

pub fn open(src: Source) -> Result<Image, String> {
    // (Told by its first bytes, never by its name: some kinds keep the phone's reader busy for ever.)
    if !match &src {
        Source::File(p) => picsize::file_opens(p, picsize::OWN),
        Source::Bytes(b) => picsize::opens(b, picsize::OWN),
    } {
        return Err("too large, or not a kind that opens here".into());
    }
    let loader = unsafe {
        match src {
            Source::File(p) => gly_loader_new(gio::File::for_path(p).to_glib_none().0),
            Source::Bytes(b) => gly_loader_new_for_bytes(b.to_glib_none().0),
        }
    };
    let loader = check(loader, std::ptr::null_mut())?;
    unsafe { gly_loader_set_accepted_memory_formats(loader.0, SEL_R8G8B8A8 | SEL_R8G8B8 | SEL_R8G8B8A8_PREMULTIPLIED) };
    let mut err = std::ptr::null_mut();
    let img = unsafe { gly_loader_load(loader.0, &mut err) };
    Ok(Image { img: check(img, err)?, _loader: loader })
}

/// One decoded frame: the picture and how long it shows (0 for a still picture).
pub struct Frame {
    pub texture: gdk::Texture,
    pub delay_us: i64,
}

fn to_frame(f: &Obj) -> Result<Frame, String> {
    unsafe {
        let (w, h, stride) = (gly_frame_get_width(f.0), gly_frame_get_height(f.0), gly_frame_get_stride(f.0));
        let bytes: glib::Bytes = from_glib_none(gly_frame_get_buf_bytes(f.0));
        let format = match gly_frame_get_memory_format(f.0) {
            2 => gdk::MemoryFormat::R8g8b8a8Premultiplied,
            5 => gdk::MemoryFormat::R8g8b8a8,
            7 => gdk::MemoryFormat::R8g8b8,
            x => return Err(format!("memory format {x}")),
        };
        let texture = gdk::MemoryTexture::new(w as i32, h as i32, format, &bytes, stride as usize).upcast();
        Ok(Frame { texture, delay_us: gly_frame_get_delay(f.0) })
    }
}

use gtk::prelude::*;

/// The pixels being decoded at this moment. A decoder takes about 14 bytes for each: two photos of 50 megapixels go
/// at once, a larger one alone, and any number of small ones. In the order they came, so a large one gets its turn too.
struct Work {
    pixels: u64,
    /// The number the next one gets, and the number that may start now.
    last: u64,
    now: u64,
    /// When one last started, ended or gave up.
    moved: Option<Instant>,
}
struct Share(Mutex<Work>, Condvar);
static AT_WORK: Share = Share::new();
const TOGETHER: u64 = 110_000_000;
/// So long may nothing move before the first in line gives up: a decoder can hang, on a file whose server went away in
/// the middle of it, and keeps its part then.
const PATIENCE: Duration = Duration::from_secs(20);

/// A part of the share, given back when this goes.
struct Room<'a>(&'a Share, u64);

impl Share {
    const fn new() -> Share {
        Share(Mutex::new(Work { pixels: 0, last: 0, now: 0, moved: None }), Condvar::new())
    }
    fn take(&self, w: u32, h: u32, patience: Duration) -> Option<Room<'_>> {
        let px = w as u64 * h as u64;
        let came = Instant::now();
        let mut at = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mine = at.last;
        at.last += 1;
        loop {
            let first = at.now == mine;
            let fits = at.pixels == 0 || at.pixels + px <= TOGETHER;
            let still = at.moved.map_or(came, |m| m.max(came)).elapsed();
            if first && (fits || still >= patience) {
                at.now += 1;
                at.moved = Some(Instant::now());
                if fits {
                    at.pixels += px;
                }
                self.1.notify_all();
                return fits.then(|| Room(self, px));
            }
            let wait = patience.saturating_sub(still).max(Duration::from_millis(20));
            at = self.1.wait_timeout(at, wait).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}
impl Drop for Room<'_> {
    fn drop(&mut self) {
        let mut at = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        at.pixels -= self.1;
        at.moved = Some(Instant::now());
        self.0.1.notify_all();
    }
}

impl Image {
    /// Upright size.
    pub fn size(&self) -> (u32, u32) {
        unsafe { (gly_image_get_width(self.img.0), gly_image_get_height(self.img.0)) }
    }
    /// The first frame, at most [max_edge] pixels on its longer side (0: full size).
    pub fn frame(&self, max_edge: u32) -> Result<Frame, String> {
        let (w, h) = self.size();
        // A small file can say it is 60000 by 60000: decoding that took more memory than the phone has, and what was
        // open was ended with the app.
        if !picsize::fits(w, h, picsize::OWN) {
            return Err(format!("{w} by {h} pixels is too large"));
        }
        let _room = AT_WORK.take(w, h, PATIENCE).ok_or("another picture takes too long")?;
        let req = Obj(unsafe { gly_frame_request_new() });
        if max_edge > 0 && w.max(h) > max_edge {
            let s = max_edge as f64 / w.max(h) as f64;
            unsafe { gly_frame_request_set_scale(req.0, ((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1)) };
        }
        let mut err = std::ptr::null_mut();
        let f = check(unsafe { gly_image_get_specific_frame(self.img.0, req.0, &mut err) }, err)?;
        let mut f = to_frame(&f)?;
        // The size asked for is only a wish to the loaders: the JPEG one hands back the whole
        // picture. A thumbnail must be a thumbnail (a 13 MP texture for every tile of the grid
        // fills the phone's memory, and was stored as a full-size PNG in the thumbnail store).
        if max_edge > 0 {
            f.texture = shrink(f.texture, max_edge);
        }
        Ok(f)
    }
    /// The next frame of an animation (loops at the end).
    pub fn next(&self) -> Result<Frame, String> {
        let (w, h) = self.size();
        // (Frames are kept at full size, a few at a time.)
        if !picsize::fits(w, h, picsize::SENT) {
            return Err(format!("{w} by {h} pixels is too large"));
        }
        let _room = AT_WORK.take(w, h, PATIENCE).ok_or("another picture takes too long")?;
        let mut err = std::ptr::null_mut();
        let f = check(unsafe { gly_image_next_frame(self.img.0, &mut err) }, err)?;
        to_frame(&f)
    }
}

/// A picture scaled so its longer side is at most [max_edge] (0: full size). RAW photos (DNG) are
/// developed here (raw.rs): the phone's loaders show their sensor data as a black picture.
pub fn load(src: Source, max_edge: u32) -> Result<gdk::Texture, String> {
    let bytes = match &src {
        Source::File(p) if dng_file(p) => std::fs::read(p).ok().map(glib::Bytes::from_owned),
        Source::Bytes(b) if super::raw::is_dng(b) => Some(b.clone()),
        _ => None,
    };
    if let Some(b) = bytes {
        match super::raw::develop(&b, max_edge) {
            Some(super::raw::Raw::Developed(d)) => return Ok(rgb_texture(d)),
            Some(super::raw::Raw::Preview(range, orientation)) => {
                let jpeg = glib::Bytes::from_bytes(&b, range);
                if let Ok(f) = open(Source::Bytes(jpeg)).and_then(|i| i.frame(max_edge)) {
                    return Ok(turned(f.texture, orientation));
                }
            }
            None => {}
        }
        return open(Source::Bytes(b))?.frame(max_edge).map(|f| f.texture);
    }
    open(src)?.frame(max_edge).map(|f| f.texture)
}

/// [t] made smaller so its longer side is [max_edge] (each new pixel the average of the pixels
/// it covers); as it is when it already fits.
pub fn shrink(t: gdk::Texture, max_edge: u32) -> gdk::Texture {
    let (w, h) = (t.width() as usize, t.height() as usize);
    if max_edge == 0 || w.max(h) <= max_edge as usize || w == 0 || h == 0 {
        return t;
    }
    let mut d = gdk::TextureDownloader::new(&t);
    d.set_format(gdk::MemoryFormat::R8g8b8a8Premultiplied);
    let (bytes, stride) = d.download_bytes();
    let (out, ow, oh) = shrink_rgba(&bytes, w, h, stride, max_edge as usize);
    gdk::MemoryTexture::new(ow as i32, oh as i32, gdk::MemoryFormat::R8g8b8a8Premultiplied, &glib::Bytes::from_owned(out), ow * 4).upcast()
}

/// Area average of 4-byte pixels to at most [max_edge] on the longer side: (pixels, width, height).
pub fn shrink_rgba(src: &[u8], w: usize, h: usize, stride: usize, max_edge: usize) -> (Vec<u8>, usize, usize) {
    let long = w.max(h);
    let (ow, oh) = ((w * max_edge / long).max(1), (h * max_edge / long).max(1));
    let mut out = vec![0u8; ow * oh * 4];
    let xs: Vec<(usize, usize)> = (0..ow).map(|x| (x * w / ow, ((x + 1) * w / ow).max(x * w / ow + 1).min(w))).collect();
    for y in 0..oh {
        let (y0, y1) = (y * h / oh, ((y + 1) * h / oh).max(y * h / oh + 1).min(h));
        for (x, (x0, x1)) in xs.iter().enumerate() {
            let mut sum = [0u32; 4];
            for yy in y0..y1 {
                let row = &src[yy * stride + x0 * 4..yy * stride + x1 * 4];
                for p in row.chunks_exact(4) {
                    for c in 0..4 {
                        sum[c] += p[c] as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (y * ow + x) * 4;
            for c in 0..4 {
                out[o + c] = ((sum[c] + n / 2) / n) as u8;
            }
        }
    }
    (out, ow, oh)
}

/// A DNG by its name and its first bytes.
fn dng_file(p: &Path) -> bool {
    use std::io::Read;
    if !p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("dng") || e.eq_ignore_ascii_case("tif") || e.eq_ignore_ascii_case("tiff")) {
        return false;
    }
    let mut head = vec![0u8; 4096];
    let n = std::fs::File::open(p).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    super::raw::is_dng(&head[..n])
}

fn rgb_texture(d: super::raw::Developed) -> gdk::Texture {
    gdk::MemoryTexture::new(d.width as i32, d.height as i32, gdk::MemoryFormat::R8g8b8, &glib::Bytes::from_owned(d.rgb), d.width as usize * 3).upcast()
}

/// [t] turned upright for an EXIF orientation (a DNG's preview is stored as the sensor sees it).
fn turned(t: gdk::Texture, orientation: u16) -> gdk::Texture {
    if !(2..=8).contains(&orientation) {
        return t;
    }
    let (w, h) = (t.width() as usize, t.height() as usize);
    let mut d = gdk::TextureDownloader::new(&t);
    d.set_format(gdk::MemoryFormat::R8g8b8);
    let (bytes, stride) = d.download_bytes();
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        rgb.extend_from_slice(&bytes[y * stride..y * stride + w * 3]);
    }
    rgb_texture(super::raw::upright(rgb, w as u32, h as u32, orientation))
}

/// Plays an animation: frames are decoded on a thread of their own, two ahead, and arrive on the
/// main thread. Ends when the receiver is dropped. Nothing arrives for a still picture.
pub fn animate(src_path: Option<std::path::PathBuf>, bytes: Option<glib::Bytes>) -> async_channel::Receiver<Frame> {
    let (tx, rx) = async_channel::bounded::<Frame>(2);
    std::thread::spawn(move || {
        let img = match (&src_path, bytes) {
            (Some(p), _) => open(Source::File(p)),
            (None, Some(b)) => open(Source::Bytes(b)),
            _ => return,
        };
        let Ok(img) = img else { return };
        let Ok(first) = img.next() else { return };
        if first.delay_us <= 0 {
            return;
        }
        if tx.send_blocking(first).is_err() {
            return;
        }
        // Long animations are decoded as they play, never all at once.
        while let Ok(f) = img.next() {
            if tx.send_blocking(f).is_err() {
                return;
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_to_the_edge_asked() {
        // 8x4, left half red, right half blue, with a stride wider than the row.
        let (w, h, stride) = (8usize, 4usize, 40usize);
        let mut src = vec![0u8; stride * h];
        for y in 0..h {
            for x in 0..w {
                let o = y * stride + x * 4;
                src[o + if x < 4 { 0 } else { 2 }] = 255;
                src[o + 3] = 255;
            }
        }
        let (out, ow, oh) = shrink_rgba(&src, w, h, stride, 4);
        assert_eq!((ow, oh), (4, 2));
        assert_eq!(&out[..4], &[255, 0, 0, 255]);
        assert_eq!(&out[12..16], &[0, 0, 255, 255]);
        // An odd size: every pixel of the result is an average of real pixels (no black edge).
        let (out, ow, oh) = shrink_rgba(&vec![200u8; 7 * 4 * 5], 7, 5, 28, 3);
        assert_eq!((ow, oh), (3, 2));
        assert!(out.iter().all(|v| *v == 200));
        // A camera photo's size down to a grid tile.
        let (_, ow, oh) = shrink_rgba(&vec![9u8; 4200 * 4 * 3120], 4200, 3120, 16800, 256);
        assert_eq!((ow, oh), (256, 190));
    }
}

#[cfg(test)]
mod room_test {
    use super::*;

    /// Never more than fits at once, everyone gets a turn, and all of it comes back, also from a decoder that fell over.
    #[test]
    fn room_is_shared() {
        use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
        static NOW: AtomicU64 = AtomicU64::new(0);
        static MOST: AtomicU64 = AtomicU64::new(0);
        static ALL: Share = Share::new();
        let long = Duration::from_secs(60);
        let all: Vec<_> = (0..60u32)
            .map(|i| {
                std::thread::spawn(move || {
                    let h = [12_000, 50_000, 100_000, 1_000][i as usize % 4];
                    let _room = ALL.take(1000, h, long).unwrap();
                    let n = NOW.fetch_add(h as u64 * 1000, SeqCst) + h as u64 * 1000;
                    MOST.fetch_max(n, SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(3));
                    NOW.fetch_sub(h as u64 * 1000, SeqCst);
                    if i == 7 {
                        panic!("a decoder that falls over");
                    }
                })
            })
            .collect();
        assert_eq!(all.into_iter().filter_map(|t| t.join().err()).count(), 1);
        assert!(MOST.load(SeqCst) <= TOGETHER);
        // One larger than all of it still goes, alone.
        drop(ALL.take(20_000, 20_000, long).unwrap());
    }

    /// One that hangs keeps its part; a large one behind it gives up after a while, and those behind that go on.
    #[test]
    fn one_that_hangs_holds_up_nobody_for_long() {
        static ALL: Share = Share::new();
        let long = Duration::from_millis(400);
        let hangs = ALL.take(10_000, 5_000, long).unwrap();
        let start = Instant::now();
        let large = std::thread::spawn(move || ALL.take(10_000, 9_000, long).is_none());
        std::thread::sleep(Duration::from_millis(50));
        let small = std::thread::spawn(move || ALL.take(4_000, 3_000, long).is_some());
        assert!(large.join().unwrap());
        assert!(small.join().unwrap());
        assert!(start.elapsed() >= long && start.elapsed() < Duration::from_secs(5));
        // Once it does come back, a large one goes at once.
        drop(hangs);
        assert!(ALL.take(10_000, 9_000, long).is_some());
        assert_eq!(ALL.0.lock().unwrap().pixels, 0);
    }
}
