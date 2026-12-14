# GalleryCtrl for Linux phones

**A private, offline gallery for your photos and videos, with an encrypted vault, for postmarketOS / Phosh.**

The Linux port of [GalleryCtrl](https://github.com/VoidedKN0X/GalleryCtrl) for Android: the same app,
written natively in Rust with GTK 4 and libadwaita (no emulation, no web view). It shows the photos and
videos on your phone where they already are. There's no cloud, no account and no AI service, and nothing
is uploaded or scanned elsewhere. Private photos go in an encrypted vault, and what you delete is gone for
good.

Part of the Ctrl series by VKNXWorks.

## Features

- **Works fully offline.** GalleryCtrl has no network code at all and never goes online
- **Your library where it is:** every photo and video in your Pictures and Videos folders (the XDG user
  folders), and any folder you add in Settings > Library > Library folders. Read in place, followed
  with file monitors, so new photos show up by themselves; nothing is copied or indexed on disk
- **Photos tab:** everything newest first, grouped by day, with 2 to 6 columns
- **On this day:** photos and videos from this date in earlier years, as a row at the top of Photos and as
  a page of their own (Albums > On this day), grouped by year. A photo counts on the day it was taken where
  it was taken, using the camera's own clock (EXIF), so holiday photos from another time zone land on the
  right day; photos from 29 February show on 28 February in other years
- **Albums tab:** every folder, plus Favourites, Videos, the Vault, Duplicates, On this day and Storage
- **Pin and hide folders:** long-press a folder to pin it to the top of Albums, or hide it from Photos,
  Albums, search, On this day and duplicates (Settings > Library > Hidden folders shows it again; hiding
  doesn't move or lock anything)
- **Fast scroll:** drag the handle on the right edge of a long grid to jump through the years, with a
  month-and-year bubble
- **Storage page:** how much space photos, videos, the vault, each folder and each file type take, the
  largest files, and the free space left on the phone
- **Viewer:** swipe between photos, pinch or double-tap to zoom (very large photos load sharper as you
  zoom), tap to hide the bars
- **Video playback** with player controls (play, pause, seek), playback speed (0.25× to 2×, pitch kept)
  and one-frame steps back and forward, through GStreamer
- **Animated pictures:** GIFs and animated WebP (and AVIF/HEIF sequences the phone's loaders read) play in
  the viewer
- **Move, copy and rename** photos and videos into any folder or a new one; copies keep the photo's date
  and are never left half-written
- **Info:** date, size and resolution, folder, camera, lens, exposure and the photo's location (read from
  the file only when you open Info, never kept or sent anywhere)
- **Search** by file name, folder or date ("june 2024", "12 november")
- **Select several** with a long-press, and slide to select a whole range (the grid scrolls along at the
  edges): share, favourite, delete, move to the vault, move, copy or rename
- **Open with GalleryCtrl:** set GalleryCtrl as your default photo and video app (Settings > Library >
  Use as default for photos / videos, the same setting GNOME Settings' Default Apps changes), and a photo
  or video you open from the file manager or another app shows in the viewer with the rest of its folder
  to swipe through
- **Photo picker for other apps and scripts:** `galleryctrl --pick [--multiple] [--type image/*]` shows
  your library (hidden folders left out, never the vault) filtered to what was asked for, with a folder
  choice; the files you pick are printed as URIs, one per line
- **Share** photos and videos with any app ("Open with" chooser; several at once open their folder);
  they're handed over exactly as they are
- **Edit** in [LumenCtrl](https://github.com/VoidedKN0X/LumenCtrl-Linux) if it's installed, otherwise in
  any app you choose
- **Set as wallpaper** (a copy goes to `~/.local/share/backgrounds`, as GNOME Settings does, so it stays
  when the photo moves), and **slideshows** of any album (2, 4 or 8 seconds per photo, paused while
  GalleryCtrl isn't on screen)
- **Duplicate finder:** near-identical photos (bursts, re-saved copies) found on the phone by comparing
  structure (a 64-bit difference hash) and colour; keep the best and delete the rest
- **Encrypted vault:** move photos and videos into GalleryCtrl's own storage, encrypted with AES-256-GCM:
  every file gets its own random key, wrapped by the vault key kept in the keyring (gnome-keyring), and is
  encrypted in 64 KB pieces, each checked on its own (the same file format as the Android app). Videos of
  any size play and seek straight from the encrypted file (nothing decrypted is written anywhere), photos
  are decrypted in memory only, restoring copies piece by piece, and each item has a small encrypted
  thumbnail. The originals are removed from your library after you confirm. The vault can ask for your
  app PIN every time you open it
- **Delete means deleted:** there's no trash bin, so deleted photos don't linger in a hidden folder.
  GalleryCtrl asks you to confirm each delete
- **Thumbnails** come from (and go to) the shared freedesktop thumbnail store in `~/.cache/thumbnails`,
  the same one the file manager uses; photos are decoded by the phone's own sandboxed image loaders
  (glycin), videos by GStreamer
- **Back up and restore settings** to a file you pick, in the same format as the Android app's (no PIN,
  keys, vault or photos in it; a restore never weakens privacy settings)
- **App lock** with its own PIN (at least 6 digits, PBKDF2 with 600,000 rounds, wrong-PIN waits that
  survive restarts) and optional fingerprint unlock through fprintd; lock again as soon as you leave, after
  1, 5 or 15 minutes or 1 hour away, or only when the app restarts. "Forgot PIN?" deletes the vault (and
  its key), resets GalleryCtrl's settings and turns the lock off; your photo library isn't touched
- **English, Dutch, French and German**, following the phone's language
- **Ctrl Tonal look**, shared by every Ctrl app (Android 0.13): every screen is built from deep tones of
  one colour family (soft light ones in light mode), with cards and settings groups as solid rounded
  blocks one tone above the background. With "Colour from wallpaper" (on by default) the tones come from
  the phone's accent colour, otherwise from GalleryCtrl's own orange. Dark or light follows Phosh's
  dark-style setting or is chosen (System, Light, Dark, Black, which keeps a true-black background). The
  floating pill tab bar is see-through over a blur of what scrolls under it (solid with Reduce transparency), the selected tab a soft accent
  pill with its name; row icons sit in small tiles, switches are one solid accent with a white knob and
  tick when flipped, pushed screens have a square back button, and the tabs move to the header on wide
  screens. Text uses the phone's own fonts (its monospace font for labels and numbers)
- A hidden easter egg

## Install

On the phone (postmarketOS / Alpine edge, aarch64), the packages it uses (most come with Phosh):

```sh
sudo apk add gtk4.0 libadwaita gnome-keyring glycin-loaders-all \
  gst-plugins-base gst-plugins-good gst-plugins-rs-gtk4 gst-libav
```

Then download `GalleryCtrl-Linux-<version>-aarch64-alpine.tar.gz` from the releases, and:

```sh
tar -xzf GalleryCtrl-Linux-*-aarch64-alpine.tar.gz
cd GalleryCtrl-Linux-*-aarch64-alpine
sh install.sh
```

It installs into `~/.local` (no root). Open GalleryCtrl from the app grid (long-press its icon for
**Albums**). To make it your photo and video app, use Settings > Library > Use as default for photos /
videos. Fingerprint unlock needs fprintd with an enrolled finger.

## Build

On a PC, cross-compiled for the phone (nothing is built on the phone):

```sh
scripts/make-sysroot.sh                          # once: the phone's libraries (Alpine aarch64)
scripts/build-phone.sh --release                 # cross-build for the phone
scripts/make-release.sh                          # the release tarball
PHONE=user@172.16.42.1 scripts/install-phone.sh  # build and install into the phone's ~/.local
cargo test                                       # the unit tests (vault format, duplicates, dates, …)
python3 -I scripts/make-test-library.py /tmp/gc-lib   # a synthetic library (no real photos)
GALLERYCTRL_TEST_LIB=/tmp/gc-lib cargo test -- --test-threads=1  # also end to end on it
python3 -I scripts/i18n.py table . <android-res> # the translation tables from the Android app's strings
sh scripts/gresource.sh                          # the resource list after adding an icon
```

For checking on a device: `GALLERYCTRL_DATA=<dir>` keeps the vault, favourites, settings and lock state
in a test folder, `GALLERYCTRL_LIBRARY=<dir>[:<dir>…]` reads the library from those folders instead of
Pictures and Videos, `GALLERYCTRL_TEST_KEYS=1` keeps keyring items apart from the real ones, `GALLERYCTRL_TEST=1` does that
too and runs as its own app (`com.vknxworks.GalleryCtrl.Test`) next to a GalleryCtrl that's already open,
`GALLERYCTRL_TAB=albums` and `GALLERYCTRL_PAGE=you|settings|vault|duplicates|storage|onthisday|search|
favourites|videos|lockon|lockoff|view:<n>|view:<n>:info` open a screen directly. Point `XDG_CACHE_HOME`
somewhere else to keep test thumbnails out of the real thumbnail store. `GALLERYCTRL_TEST_FRAMES=12` scrolls the visible
grid for 4 s after 12 s and prints the frame times (`CTRL_BLUR=0` turns the blur behind the tab bar off,
`CTRL_BLUR_RADIUS=<px>` changes its radius).

## Licence

GPL-3.0, like GalleryCtrl.

## What can't exist on Phosh

**Hide in screenshots** and **Hide in recent apps**: Wayland compositors give apps no way to keep their
window out of screenshots or the app switcher, so those switches are left out (a settings file from Android
that has them on is still restored, and saved back unchanged). **Being the system photo picker**: Linux
apps ask for files through the desktop portal's FileChooser, whose backend is part of the desktop
(xdg-desktop-portal-gtk/gnome), not something an app can register as, so GalleryCtrl can't appear in other
apps' "Open file" dialogs; it offers `galleryctrl --pick` instead, and the Open-with/default-app handler for
viewing. **Android's permission screen and "limited access"** (only some photos) map to choosing the
library's folders. **"Set as" contact photo**: there's no contacts API to hand a photo to, so "Set as" sets
the wallpaper. **Ultra HDR**: Phosh has no HDR output, so gain maps aren't shown in HDR. **The phone's
screen lock for "Forgot PIN?"**: there is no API for apps to ask for it, so the reset is confirmed in the
app. **Android's Keystore** maps to the keyring (gnome-keyring). **Android's delete and modify
confirmations** (MediaStore requests) map to GalleryCtrl's own confirmation dialogs, and favourites,
which Android keeps in its media library, are kept in `~/.local/share/galleryctrl/favourites.json`. **The
one-time conversion of vaults from GalleryCtrl 0.6.0 and older** doesn't apply: there were never old-format
vaults on Linux. **Per-app language** is an Android setting; GalleryCtrl follows the phone's language.
**Wallpaper colours (Material You)**: Phosh offers one accent colour rather than a scheme taken from the
wallpaper, so "Colour from wallpaper" works the tones out from that accent. **Themed
(monochrome) launcher icons** don't exist in Phosh; the app icon is the Android launcher icon on its tile.
