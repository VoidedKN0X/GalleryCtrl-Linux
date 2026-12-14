// SPDX-License-Identifier: GPL-3.0-only
//! File types: which files are photos and videos (MediaStore's MEDIA_TYPE, from the name as Android
//! does), and which ones another app asked for (Picking.kt MimeFilter).

/// The MIME type of a photo or video file by its extension; None for anything else.
pub fn of_name(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "heif" | "hif" => "image/heif",
        "avif" => "image/avif",
        "jxl" => "image/jxl",
        "tif" | "tiff" => "image/tiff",
        "bmp" => "image/bmp",
        "dng" => "image/x-adobe-dng",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "3gp" | "3gpp" => "video/3gpp",
        "avi" => "video/x-msvideo",
        "ogv" => "video/ogg",
        "ts" | "mts" | "m2ts" => "video/mp2t",
        _ => return None,
    })
}

/// The types the .desktop entry declares and "Use as default" sets.
pub const IMAGE_TYPES: [&str; 11] = ["image/jpeg", "image/png", "image/gif", "image/webp", "image/heic", "image/heif", "image/avif", "image/jxl", "image/tiff", "image/bmp", "image/x-adobe-dng"];
pub const VIDEO_TYPES: [&str; 9] = ["video/mp4", "video/quicktime", "video/webm", "video/x-matroska", "video/3gpp", "video/x-msvideo", "video/ogg", "video/mp2t", "video/x-m4v"];

/// Types that can hold an animation (GIF, WebP, AVIF and HEIF image sequences).
pub fn might_animate(mime: &str) -> bool {
    matches!(mime, "image/gif" | "image/webp" | "image/avif" | "image/heif" | "image/heic" | "image/png")
}

/// Which photos and videos another app asked for (pure, unit-tested).
#[derive(Clone, Debug)]
pub struct MimeFilter {
    patterns: Vec<String>,
}

fn normalise(t: &str) -> String {
    let t = t.trim().to_lowercase();
    let t = t.split(';').next().unwrap_or("").trim().to_string();
    match t.as_str() {
        "vnd.android.cursor.dir/image" => "image/*".into(),
        "vnd.android.cursor.dir/video" => "video/*".into(),
        _ => t,
    }
}

impl MimeFilter {
    pub fn new(patterns: &[String]) -> Self {
        let mut p: Vec<String> = patterns.iter().map(|x| normalise(x)).filter(|x| !x.is_empty()).collect();
        if p.is_empty() {
            p = vec!["image/*".into(), "video/*".into()];
        }
        MimeFilter { patterns: p }
    }
    pub fn accepts(&self, mime: &str) -> bool {
        let m = mime.to_lowercase();
        self.patterns.iter().any(|p| p == "*/*" || p == "*" || (p.ends_with("/*") && m.starts_with(&p[..p.len() - 1])) || *p == m)
    }
    pub fn photos(&self) -> bool {
        self.patterns.iter().any(|p| p == "*/*" || p == "*" || p.starts_with("image/"))
    }
    pub fn videos(&self) -> bool {
        self.patterns.iter().any(|p| p == "*/*" || p == "*" || p.starts_with("video/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter() {
        let f = MimeFilter::new(&["image/*".into()]);
        assert!(f.accepts("image/jpeg") && !f.accepts("video/mp4") && f.photos() && !f.videos());
        let f = MimeFilter::new(&[]);
        assert!(f.accepts("video/mp4") && f.accepts("image/png"));
        let f = MimeFilter::new(&["vnd.android.cursor.dir/video".into()]);
        assert!(f.accepts("video/webm") && !f.accepts("image/png"));
        let f = MimeFilter::new(&["IMAGE/JPEG; q=1".into()]);
        assert!(f.accepts("image/jpeg") && !f.accepts("image/png"));
        assert_eq!(of_name("a.JPG"), Some("image/jpeg"));
        assert_eq!(of_name("a.txt"), None);
    }
}
