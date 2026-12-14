// SPDX-License-Identifier: GPL-3.0-only
//! GalleryCtrl as the phone's photo and video app: the same defaults GNOME Settings' Default Apps
//! reads and sets (the user's mimeapps.list): Photos is the default for image/jpeg, Video for
//! video/x-ogm+ogg, and choosing an app sets it for every photo or video type it opens.

use gtk::gio;
use gtk::prelude::*;

use crate::media::mime::{IMAGE_TYPES, VIDEO_TYPES};

/// An installed app by its desktop entry id.
pub fn app(id: &str) -> Option<gio::AppInfo> {
    gio::AppInfo::all().into_iter().find(|a| a.id().is_some_and(|x| x == id))
}

fn me() -> Option<gio::AppInfo> {
    app(&format!("{}.desktop", crate::APP_ID))
}

fn probe_type(videos: bool) -> &'static str {
    if videos { "video/x-ogm+ogg" } else { "image/jpeg" }
}

/// Whether GalleryCtrl opens photos (or videos) by default now.
pub fn is_default(videos: bool) -> bool {
    let id = format!("{}.desktop", crate::APP_ID);
    let ty = probe_type(videos);
    gio::AppInfo::default_for_type(ty, false).and_then(|a| a.id()).is_some_and(|x| x == id)
        || (videos && gio::AppInfo::default_for_type("video/mp4", false).and_then(|a| a.id()).is_some_and(|x| x == id))
}

/// Makes GalleryCtrl the default for every photo (or video) type. False when its .desktop entry
/// isn't installed.
pub fn make_default(videos: bool) -> bool {
    let Some(app) = me() else { return false };
    let types: Vec<&str> = if videos { VIDEO_TYPES.iter().copied().chain(["video/x-ogm+ogg"]).collect() } else { IMAGE_TYPES.to_vec() };
    let mut ok = true;
    for t in types {
        ok &= app.set_as_default_for_type(t).is_ok();
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the desktop entry in a test data folder, GalleryCtrl becomes the default in a test
    /// config folder (GALLERYCTRL_TEST_LIB runs, which keep their environment to themselves).
    #[test]
    fn becomes_default() {
        if crate::test_env("GALLERYCTRL_TEST_LIB").is_err() {
            return;
        }
        let d = std::env::temp_dir().join(format!("gc-mime-{}", std::process::id()));
        let apps = d.join("data/applications");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(d.join("config")).unwrap();
        let entry = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/data/com.vknxworks.GalleryCtrl.desktop")).unwrap().replace("Exec=galleryctrl", "Exec=/bin/true");
        std::fs::write(apps.join("com.vknxworks.GalleryCtrl.desktop"), entry).unwrap();
        unsafe {
            std::env::set_var("XDG_DATA_HOME", d.join("data"));
            std::env::set_var("XDG_CONFIG_HOME", d.join("config"));
        }
        assert!(!is_default(false));
        assert!(make_default(false));
        assert!(is_default(false));
        assert!(make_default(true));
        assert!(is_default(true));
        let list = std::fs::read_to_string(d.join("config/mimeapps.list")).unwrap();
        assert!(list.contains("image/webp=com.vknxworks.GalleryCtrl.desktop"));
        std::fs::remove_dir_all(&d).ok();
    }
}
