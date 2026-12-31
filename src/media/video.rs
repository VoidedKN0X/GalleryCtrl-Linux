// SPDX-License-Identifier: GPL-3.0-only
//! GStreamer for videos: what the library needs to know about a video (MediaStore's DURATION,
//! WIDTH, HEIGHT and DATE_TAKEN), a still frame for thumbnails, and the vault's encrypted videos
//! streamed to the player piece by piece (Android's proxy file descriptor): appsrc in random-access
//! mode reads from the encrypted file, so seeking works and nothing decrypted is written anywhere.

use std::path::Path;
use std::sync::{Arc, Mutex};

use gst::prelude::*;
use gst_pbutils::prelude::*;
use gtk::gdk;

use crate::media::vaultformat::ChunkedReader;

pub fn init() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| gst::init().is_ok())
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Info {
    pub duration_ms: i64,
    pub width: u32,
    pub height: u32,
    /// When it was recorded (the file's creation time tag), ms since 1970.
    pub date_ms: Option<i64>,
    pub fps: Option<f64>,
}

pub fn uri(path: &Path) -> String {
    gtk::glib::filename_to_uri(path, None).map(|s| s.to_string()).unwrap_or_default()
}

/// Reads a video's length, size and date (GstDiscoverer).
pub fn info(path: &Path) -> Option<Info> {
    if !init() {
        return None;
    }
    let d = gst_pbutils::Discoverer::new(gst::ClockTime::from_seconds(8)).ok()?;
    let i = d.discover_uri(&uri(path)).ok()?;
    let mut out = Info { duration_ms: i.duration().map(|d| d.mseconds() as i64).unwrap_or(0), ..Default::default() };
    if let Some(v) = i.video_streams().first() {
        out.width = v.width();
        out.height = v.height();
        let (n, dn) = (v.framerate().numer(), v.framerate().denom());
        if n > 0 && dn > 0 {
            out.fps = Some(n as f64 / dn as f64);
        }
        // Rotated phone videos: swap to the upright size.
        if let Some(tags) = v.tags() {
            if let Some(o) = tags.get::<gst::tags::ImageOrientation>() {
                if matches!(o.get(), "rotate-90" | "rotate-270" | "flip-rotate-90" | "flip-rotate-270") {
                    std::mem::swap(&mut out.width, &mut out.height);
                }
            }
        }
    }
    if let Some(tags) = i.stream_info().and_then(|s| s.tags()) {
        if let Some(dt) = tags.get::<gst::tags::DateTime>() {
            out.date_ms = dt.get().to_g_date_time().ok().map(|g| g.to_unix() * 1000);
        }
    }
    Some(out)
}

/// Feeds an encrypted vault file to an appsrc, piece by piece, with seeking.
pub fn feed_appsrc(src: &gst_app::AppSrc, reader: Arc<Mutex<ChunkedReader>>) {
    let size = reader.lock().unwrap().size;
    src.set_stream_type(gst_app::AppStreamType::RandomAccess);
    src.set_size(size as i64);
    src.set_format(gst::Format::Bytes);
    let pos = Arc::new(Mutex::new(0u64));
    let (r1, p1, p2) = (reader.clone(), pos.clone(), pos.clone());
    src.set_callbacks(
        gst_app::AppSrcCallbacks::builder()
            .need_data(move |src, len| {
                let mut at = p1.lock().unwrap();
                let mut buf = vec![0u8; (len as usize).clamp(4096, 256 * 1024)];
                let n = r1.lock().unwrap().read_at(*at, &mut buf);
                match n {
                    Ok(0) => {
                        let _ = src.end_of_stream();
                    }
                    Ok(n) => {
                        buf.truncate(n);
                        let mut b = gst::Buffer::from_mut_slice(buf);
                        if let Some(bm) = b.get_mut() {
                            bm.set_offset(*at);
                        }
                        *at += n as u64;
                        let _ = src.push_buffer(b);
                    }
                    Err(_) => {
                        let _ = src.end_of_stream();
                    }
                }
            })
            .seek_data(move |_, offset| {
                *p2.lock().unwrap() = offset;
                true
            })
            .build(),
    );
}

pub enum Src {
    File(std::path::PathBuf),
    Vault(Arc<Mutex<ChunkedReader>>),
}

/// A playbin for [src] ("appsrc://" fed from the vault file for vault videos). [software]: without the phone's video
/// decoder.
pub fn playbin(src: &Src, software: bool) -> Option<gst::Element> {
    if !init() {
        return None;
    }
    let pb = gst::ElementFactory::make("playbin").build().ok()?;
    crate::media::hwseek::watch(&pb, software);
    match src {
        Src::File(p) => pb.set_property("uri", uri(p)),
        Src::Vault(r) => {
            pb.set_property("uri", "appsrc://");
            let r = r.clone();
            pb.connect("source-setup", false, move |v| {
                if let Some(src) = v[1].get::<gst::Element>().ok().and_then(|e| e.downcast::<gst_app::AppSrc>().ok()) {
                    feed_appsrc(&src, r.clone());
                }
                None
            });
        }
    }
    Some(pb)
}

/// A still frame from a video, at most [max_edge] pixels on its longer side, upright.
pub fn frame(src: &Src, max_edge: u32) -> Option<gdk::Texture> {
    // (One small picture: the chip hangs on some films at the jump, and has room for a few at a time only.)
    let pb = playbin(src, true)?;
    let sink = gst_app::AppSink::builder().caps(&gst::Caps::builder("video/x-raw").field("format", "RGBA").build()).sync(false).build();
    pb.set_property("video-sink", &sink);
    if let Ok(flip) = gst::ElementFactory::make("videoflip").property_from_str("video-direction", "auto").build() {
        pb.set_property("video-filter", &flip);
    }
    // Video only.
    pb.set_property_from_str("flags", "video");
    let done = |pb: &gst::Element| {
        let _ = pb.set_state(gst::State::Null);
    };
    if pb.set_state(gst::State::Paused).is_err() {
        done(&pb);
        return None;
    }
    let (r, _, _) = pb.state(gst::ClockTime::from_seconds(10));
    if r.is_err() {
        done(&pb);
        return None;
    }
    if let Some(d) = pb.query_duration::<gst::ClockTime>() {
        let at = gst::ClockTime::from_mseconds((d.mseconds() / 3).min(1000));
        if at.mseconds() > 0 && pb.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, at).is_ok() {
            let _ = pb.state(gst::ClockTime::from_seconds(10));
        }
    }
    let sample = sink.pull_preroll().ok();
    done(&pb);
    let sample = sample?;
    let caps = sample.caps()?;
    let vi = gst_video::VideoInfo::from_caps(caps).ok()?;
    let buf = sample.buffer()?.map_readable().ok()?;
    let (w, h, stride) = (vi.width() as usize, vi.height() as usize, vi.stride()[0] as usize);
    Some(scale_rgba(buf.as_slice(), w, h, stride, max_edge))
}

/// Box-filtered downscale of RGBA pixels to at most [max_edge] on the longer side.
pub fn scale_rgba(px: &[u8], w: usize, h: usize, stride: usize, max_edge: u32) -> gdk::Texture {
    let s = if max_edge > 0 && w.max(h) > max_edge as usize { max_edge as f64 / w.max(h) as f64 } else { 1.0 };
    let (tw, th) = (((w as f64 * s).round() as usize).max(1), ((h as f64 * s).round() as usize).max(1));
    let mut out = vec![0u8; tw * th * 4];
    for y in 0..th {
        let (y0, y1) = (y * h / th, ((y + 1) * h / th).max(y * h / th + 1).min(h));
        for x in 0..tw {
            let (x0, x1) = (x * w / tw, ((x + 1) * w / tw).max(x * w / tw + 1).min(w));
            let mut acc = [0u32; 4];
            let mut n = 0;
            for yy in y0..y1 {
                let row = &px[yy * stride..];
                for xx in x0..x1 {
                    for c in 0..4 {
                        acc[c] += row[xx * 4 + c] as u32;
                    }
                    n += 1;
                }
            }
            for c in 0..4 {
                out[(y * tw + x) * 4 + c] = (acc[c] / n.max(1)) as u8;
            }
        }
    }
    gdk::MemoryTexture::new(tw as i32, th as i32, gdk::MemoryFormat::R8g8b8a8, &gtk::glib::Bytes::from_owned(out), tw * 4).upcast()
}
