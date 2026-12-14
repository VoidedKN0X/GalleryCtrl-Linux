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
