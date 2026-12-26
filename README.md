# GalleryCtrl for Linux phones

[![Tests](https://github.com/VoidedKN0X/GalleryCtrl-Linux/actions/workflows/ci.yml/badge.svg?branch=main&event=push)](https://github.com/VoidedKN0X/GalleryCtrl-Linux/actions/workflows/ci.yml) [![Latest release](https://img.shields.io/github/v/release/VoidedKN0X/GalleryCtrl-Linux?label=release)](https://github.com/VoidedKN0X/GalleryCtrl-Linux/releases/latest) [![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue)](LICENSE)

**A private, offline gallery for your photos and videos, with an encrypted vault, for postmarketOS / Phosh.**

The Linux port of [GalleryCtrl](https://github.com/VoidedKN0X/GalleryCtrl) for Android: the same app,
written natively in Rust with GTK 4 and libadwaita (no emulation, no web view). It shows the photos and
videos on your phone where they already are. There's no cloud, no account and no AI service, and nothing
is uploaded or scanned elsewhere. Private photos go in an encrypted vault, and what you delete is gone for
good.

Part of the Ctrl series by VKNXWorks.

## Screenshots

<p>
  <img src="data/screenshots/1-photos.png" width="200" alt="Photos by day">
  <img src="data/screenshots/2-albums.png" width="200" alt="Albums, favourites, the vault and folders">
  <img src="data/screenshots/3-storage.png" width="200" alt="What takes up space">
</p>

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
  thumbnail. The originals are removed from your library after you confirm, and with them their
  thumbnails in the shared thumbnail store (every size, also the file manager's), so nothing of a
  vault item stays readable outside the vault. The vault can ask for your app PIN every time you
  open it
- **A copy of the vault:** the vault key never leaves this phone, so a lost or reset phone would take
  the vault with it. *Vault > ⋮ > Export the vault to a file* writes everything in it to one file,
  encrypted with a password you choose (PBKDF2-SHA256 with 600,000 rounds, AES-256-GCM in 64 KB pieces;
  names, dates and thumbnails are encrypted too), and *Bring in a vault export* adds such a file to the
  vault on this or another phone. Nothing is uploaded: you decide where the file goes. The format is
  described at the top of [`src/media/vaultexport.rs`](src/media/vaultexport.rs)
- **Delete means deleted:** there's no trash bin, so deleted photos don't linger in a hidden folder,
  and their thumbnails go too (also thumbnails left behind when another app deleted a photo: they
  are cleared when GalleryCtrl starts). GalleryCtrl asks you to confirm each delete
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
- **Short vibrations** when you switch tabs, flip a switch or type your PIN; a firmer one when you
  hold a photo or an album and after a wrong PIN. They follow the phone's own feedback setting
  (feedbackd): on silent nothing vibrates. The app has no switch of its own for them.
- A hidden easter egg

## Install

**With apk (recommended).** Add the [Ctrl apk repository](https://github.com/VoidedKN0X/ctrl-apk) to the phone once (three commands, in its README), then:

```sh
sudo apk add galleryctrl
```

It installs in `/usr` with everything it needs, and updates with the rest of the system (`sudo apk upgrade`, or GNOME Software's updates).

**Or by hand, from a release:**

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

## Built by GitHub

**Built by GitHub, not on a personal computer.** Releases are built by [GitHub Actions](.github/workflows/ci.yml)
from the code in this repository, natively on aarch64 in Alpine edge, after the tests pass; the job that
builds has no secrets and the job that publishes runs none of the app's code.

**Check a download.** Compare `sha256sum GalleryCtrl-Linux-<version>-aarch64-alpine.tar.gz` with the SHA-256 in
the release notes, and check where it was built with the [GitHub CLI](https://cli.github.com/):
`gh attestation verify GalleryCtrl-Linux-<version>-aarch64-alpine.tar.gz -R VoidedKN0X/GalleryCtrl-Linux --signer-workflow VoidedKN0X/ctrl-apk/.github/workflows/app-release.yml`
(the release workflow is shared by all Ctrl apps and lives in the Ctrl apk repository).

## Privacy

GalleryCtrl has no server of its own and no analytics. It only talks to the servers and services you set up or that the app is for, and sends your data, sign-ins and keys nowhere else.

## Security

Found a security problem? Please don't open a public issue: [report it privately](https://github.com/VoidedKN0X/GalleryCtrl-Linux/security/advisories/new). [SECURITY.md](SECURITY.md) says what counts, which versions get fixes and how releases are built and protected.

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

## Development

Building from source and testing: [DEVELOPMENT.md](DEVELOPMENT.md).

## Support the project

GalleryCtrl is free and open source. If it's useful to you, you can support development on [GitHub Sponsors](https://github.com/sponsors/VoidedKN0X). Bugs and ideas are welcome in the [issue tracker](https://github.com/VoidedKN0X/GalleryCtrl-Linux/issues). Starring the repo helps too.

## The Ctrl series

Native apps for self-hosted services and everyday tools, all with the same design. Most of them exist for Android and for Linux phones (postmarketOS / Phosh). The Android apps install from their Releases page or the [CtrlF-Droid](https://github.com/VoidedKN0X/CtrlF-Droid) F-Droid repo, the Linux apps with apk from the [Ctrl apk repository](https://github.com/VoidedKN0X/ctrl-apk).

| App | What it's for | Android | Linux |
| --- | --- | --- | --- |
| AdCtrl | Control your AdGuard Home DNS server | [AdCtrl](https://github.com/VoidedKN0X/AdCtrl) | [AdCtrl-Linux](https://github.com/VoidedKN0X/AdCtrl-Linux) |
| ArrCtrl | Radarr, Sonarr, Prowlarr, Bazarr, qBittorrent, autobrr and Cleanuparr in one app | [ArrCtrl](https://github.com/VoidedKN0X/ArrCtrl) | [ArrCtrl-Linux](https://github.com/VoidedKN0X/ArrCtrl-Linux) |
| AskCtrl | Chat with Claude, OpenAI and your own AI servers, with your own keys | [AskCtrl](https://github.com/VoidedKN0X/AskCtrl) | [AskCtrl-Linux](https://github.com/VoidedKN0X/AskCtrl-Linux) |
| AuthCtrl | Offline two-factor authenticator with an encrypted vault | [AuthCtrl](https://github.com/VoidedKN0X/AuthCtrl) | [AuthCtrl-Linux](https://github.com/VoidedKN0X/AuthCtrl-Linux) |
| BeamCtrl | TV remote for phones with an IR blaster | [BeamCtrl](https://github.com/VoidedKN0X/BeamCtrl) | – |
| BinCtrl | Waste collection calendar for Belgium, with reminders | [BinCtrl](https://github.com/VoidedKN0X/BinCtrl) | [BinCtrl-Linux](https://github.com/VoidedKN0X/BinCtrl-Linux) |
| CallCtrl | Phone app: dialer, call history and in-call screen | [CallCtrl](https://github.com/VoidedKN0X/CallCtrl) | – |
| CameraCtrl | Private camera with RAW (DNG) on every lens | [CameraCtrl](https://github.com/VoidedKN0X/CameraCtrl) | [CameraCtrl-Linux](https://github.com/VoidedKN0X/CameraCtrl-Linux) |
| ChatCtrl | Matrix chat client for matrix.org and self-hosted Synapse | [ChatCtrl](https://github.com/VoidedKN0X/ChatCtrl) | [ChatCtrl-Linux](https://github.com/VoidedKN0X/ChatCtrl-Linux) |
| ClockCtrl | Alarms, timers, stopwatch and world clock | [ClockCtrl](https://github.com/VoidedKN0X/ClockCtrl) | [ClockCtrl-Linux](https://github.com/VoidedKN0X/ClockCtrl-Linux) |
| ContactCtrl | Contacts: browse, edit, import and export | [ContactCtrl](https://github.com/VoidedKN0X/ContactCtrl) | – |
| CordCtrl | Unofficial, native Discord client | [CordCtrl](https://github.com/VoidedKN0X/CordCtrl) | [CordCtrl-Linux](https://github.com/VoidedKN0X/CordCtrl-Linux) |
| CraftyCtrl | Manage Minecraft servers on Crafty Controller | [CraftyCtrl](https://github.com/VoidedKN0X/CraftyCtrl) | [CraftyCtrl-Linux](https://github.com/VoidedKN0X/CraftyCtrl-Linux) |
| DateCtrl | Calendar for the calendars on your phone and your accounts | [DateCtrl](https://github.com/VoidedKN0X/DateCtrl) | [DateCtrl-Linux](https://github.com/VoidedKN0X/DateCtrl-Linux) |
| DiagCtrl | Offline phone tests and reports | [DiagCtrl](https://github.com/VoidedKN0X/DiagCtrl) | – |
| DocCtrl | Private, offline viewer for PDFs, e-books and comics | [DocCtrl](https://github.com/VoidedKN0X/DocCtrl) | [DocCtrl-Linux](https://github.com/VoidedKN0X/DocCtrl-Linux) |
| FilesCtrl | File manager with NFS, SMB, SFTP, FTP and WebDAV | [FilesCtrl](https://github.com/VoidedKN0X/FilesCtrl) | [FilesCtrl-Linux](https://github.com/VoidedKN0X/FilesCtrl-Linux) |
| FluxCtrl | Native Fluxer chat client with voice and video calls | [FluxCtrl](https://github.com/VoidedKN0X/FluxCtrl) | [FluxCtrl-Linux](https://github.com/VoidedKN0X/FluxCtrl-Linux) |
| FrigateCtrl | Watch and review your Frigate NVR cameras | [FrigateCtrl](https://github.com/VoidedKN0X/FrigateCtrl) | [FrigateCtrl-Linux](https://github.com/VoidedKN0X/FrigateCtrl-Linux) |
| **GalleryCtrl** (this app) | Private, offline gallery with an encrypted vault | [GalleryCtrl](https://github.com/VoidedKN0X/GalleryCtrl) | [GalleryCtrl-Linux](https://github.com/VoidedKN0X/GalleryCtrl-Linux) |
| HomeCtrl | Native app for your Home Assistant | [HomeCtrl](https://github.com/VoidedKN0X/HomeCtrl) | [HomeCtrl-Linux](https://github.com/VoidedKN0X/HomeCtrl-Linux) |
| ImmichCtrl | Photos and backup for your Immich server | [ImmichCtrl](https://github.com/VoidedKN0X/ImmichCtrl) | [ImmichCtrl-Linux](https://github.com/VoidedKN0X/ImmichCtrl-Linux) |
| JellyCtrl | Movies, shows, music and Live TV from Jellyfin | [JellyCtrl](https://github.com/VoidedKN0X/JellyCtrl) | [JellyCtrl-Linux](https://github.com/VoidedKN0X/JellyCtrl-Linux) |
| LijnCtrl | Live De Lijn bus and tram departures | [LijnCtrl](https://github.com/VoidedKN0X/LijnCtrl) | [LijnCtrl-Linux](https://github.com/VoidedKN0X/LijnCtrl-Linux) |
| LinkCtrl | Connect your phone and computer (KDE Connect) | [LinkCtrl](https://github.com/VoidedKN0X/LinkCtrl) | [LinkCtrl-Linux](https://github.com/VoidedKN0X/LinkCtrl-Linux) |
| LumenCtrl | Private, offline photo and video editor | [LumenCtrl](https://github.com/VoidedKN0X/LumenCtrl) | [LumenCtrl-Linux](https://github.com/VoidedKN0X/LumenCtrl-Linux) |
| MailCtrl | Email for Gmail and Proton Mail | [MailCtrl](https://github.com/VoidedKN0X/MailCtrl) | [MailCtrl-Linux](https://github.com/VoidedKN0X/MailCtrl-Linux) |
| MapsCtrl | Private, offline maps and navigation | [MapsCtrl](https://github.com/VoidedKN0X/MapsCtrl) | [MapsCtrl-Linux](https://github.com/VoidedKN0X/MapsCtrl-Linux) |
| MemoCtrl | Notes on your Memos server | [MemoCtrl](https://github.com/VoidedKN0X/MemoCtrl) | [MemoCtrl-Linux](https://github.com/VoidedKN0X/MemoCtrl-Linux) |
| NaviCtrl | Music player for Navidrome servers | [NaviCtrl](https://github.com/VoidedKN0X/NaviCtrl) | [NaviCtrl-Linux](https://github.com/VoidedKN0X/NaviCtrl-Linux) |
| NtfyCtrl | Shared ntfy push service for the Ctrl apps, with topics and history | – | [NtfyCtrl-Linux](https://github.com/VoidedKN0X/NtfyCtrl-Linux) |
| PaperCtrl | Scan and browse documents on Paperless-ngx | [PaperCtrl](https://github.com/VoidedKN0X/PaperCtrl) | [PaperCtrl-Linux](https://github.com/VoidedKN0X/PaperCtrl-Linux) |
| PrintCtrl | Bambu Lab printers through Bambuddy, and Spoolman spools | [PrintCtrl](https://github.com/VoidedKN0X/PrintCtrl) | [PrintCtrl-Linux](https://github.com/VoidedKN0X/PrintCtrl-Linux) |
| ProxCtrl | Manage your Proxmox VE server | [ProxCtrl](https://github.com/VoidedKN0X/ProxCtrl) | [ProxCtrl-Linux](https://github.com/VoidedKN0X/ProxCtrl-Linux) |
| RecorderCtrl | Private, offline voice recorder | [RecorderCtrl](https://github.com/VoidedKN0X/RecorderCtrl) | [RecorderCtrl-Linux](https://github.com/VoidedKN0X/RecorderCtrl-Linux) |
| ReelCtrl | Video and music player for the files on your phone and network streams | [ReelCtrl](https://github.com/VoidedKN0X/ReelCtrl) | [ReelCtrl-Linux](https://github.com/VoidedKN0X/ReelCtrl-Linux) |
| RideCtrl | Offline maintenance, fuel and mod log for your vehicles | [RideCtrl](https://github.com/VoidedKN0X/RideCtrl) | [RideCtrl-Linux](https://github.com/VoidedKN0X/RideCtrl-Linux) |
| SeerrCtrl | Request movies and shows on Seerr / Jellyseerr | [SeerrCtrl](https://github.com/VoidedKN0X/SeerrCtrl) | [SeerrCtrl-Linux](https://github.com/VoidedKN0X/SeerrCtrl-Linux) |
| SendCtrl | Send files and text to nearby devices with LocalSend | [SendCtrl](https://github.com/VoidedKN0X/SendCtrl) | [SendCtrl-Linux](https://github.com/VoidedKN0X/SendCtrl-Linux) |
| ShutterCtrl | Remote control and photo transfer for Canon cameras | [ShutterCtrl](https://github.com/VoidedKN0X/ShutterCtrl) | – |
| SkyCtrl | Weather, air quality, pollen and warnings for your places | [SkyCtrl](https://github.com/VoidedKN0X/SkyCtrl) | [SkyCtrl-Linux](https://github.com/VoidedKN0X/SkyCtrl-Linux) |
| SoundCtrl | JBL headphones and speakers, without the account | [SoundCtrl](https://github.com/VoidedKN0X/SoundCtrl) | – |
| SumCtrl | Offline calculator, unit converter and work tools | [SumCtrl](https://github.com/VoidedKN0X/SumCtrl) | [SumCtrl-Linux](https://github.com/VoidedKN0X/SumCtrl-Linux) |
| SynapseCtrl | Administer your Matrix Synapse server | [SynapseCtrl](https://github.com/VoidedKN0X/SynapseCtrl) | [SynapseCtrl-Linux](https://github.com/VoidedKN0X/SynapseCtrl-Linux) |
| TalkCtrl | Cardo intercom settings, radio and updates | [TalkCtrl](https://github.com/VoidedKN0X/TalkCtrl) | – |
| TapoCtrl | Tapo plugs, bulbs and cameras on your home network | [TapoCtrl](https://github.com/VoidedKN0X/TapoCtrl) | [TapoCtrl-Linux](https://github.com/VoidedKN0X/TapoCtrl-Linux) |
| TextCtrl | Private SMS and MMS messaging | [TextCtrl](https://github.com/VoidedKN0X/TextCtrl) | – |
| TrueCtrl | Monitor and manage your TrueNAS server | [TrueCtrl](https://github.com/VoidedKN0X/TrueCtrl) | [TrueCtrl-Linux](https://github.com/VoidedKN0X/TrueCtrl-Linux) |
| TubeCtrl | YouTube without ads, with SponsorBlock, Return YouTube Dislike and DeArrow | [TubeCtrl](https://github.com/VoidedKN0X/TubeCtrl) | [TubeCtrl-Linux](https://github.com/VoidedKN0X/TubeCtrl-Linux) |
| VaultCtrl | Bitwarden and Vaultwarden password manager | [VaultCtrl](https://github.com/VoidedKN0X/VaultCtrl) | [VaultCtrl-Linux](https://github.com/VoidedKN0X/VaultCtrl-Linux) |
| WakeCtrl | Keep the screen awake, per app or while charging | [WakeCtrl](https://github.com/VoidedKN0X/WakeCtrl) | – |
| WrtCtrl | Manage your OpenWrt router | [WrtCtrl](https://github.com/VoidedKN0X/WrtCtrl) | [WrtCtrl-Linux](https://github.com/VoidedKN0X/WrtCtrl-Linux) |

## License

GPL-3.0, like GalleryCtrl.
