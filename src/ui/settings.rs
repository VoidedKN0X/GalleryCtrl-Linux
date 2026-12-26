// SPDX-License-Identifier: GPL-3.0-only
//! Settings (SettingsScreen.kt, BackupGroup.kt): the library, the vault, appearance, privacy and
//! security with the app lock, and backing up and restoring the settings.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::data::backup::{self, BackupError};
use crate::data::settings::{self, LOCK_TIMEOUTS, SLIDES};
use crate::data::{defaults, lock};
use crate::events::{self, Event};
use crate::i18n::{f, t};
use crate::media::library;
use crate::rt;
use crate::ui::widgets::*;
use crate::ui::window::Window;

pub fn sub_page(title: &str, tag: &str, child: &impl IsA<gtk::Widget>) -> adw::NavigationPage {
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&BackBar::new(title, None).hb);
    tv.set_content(Some(child));
    adw::NavigationPage::builder().title(title).tag(tag).child(&tv).build()
}

pub fn page(win: &Window) -> adw::NavigationPage {
    let col = column();
    build(win, &col);
    let page = sub_page(t("Settings"), "settings", &scrolled(&col));
    let (w, c) = (win.clone(), col.clone());
    page.connect_showing(move |_| {
        clear(&c);
        build(&w, &c);
    });
    for e in [Event::Settings, Event::Library] {
        let (w, c) = (win.clone(), col.clone());
        events::on(e, &col, move || {
            let scroll = c.ancestor(gtk::ScrolledWindow::static_type()).and_then(|s| s.downcast::<gtk::ScrolledWindow>().ok()).map(|s| s.vadjustment().value());
            clear(&c);
            build(&w, &c);
            if let Some(v) = scroll {
                let c2 = c.clone();
                glib::idle_add_local_once(move || {
                    if let Some(s) = c2.ancestor(gtk::ScrolledWindow::static_type()).and_then(|s| s.downcast::<gtk::ScrolledWindow>().ok()) {
                        s.vadjustment().set_value(v);
                    }
                });
            }
        });
    }
    page
}

/// A row that shows its current choice and picks another in a bottom sheet (GroupChoice).
fn choice<T: Clone + PartialEq + 'static>(win: &Window, title: &str, icon_name: &str, options: Vec<(T, String)>, selected: T, on: impl Fn(T) + 'static) -> adw::ActionRow {
    let current = options.iter().find(|(v, _)| *v == selected).map(|(_, n)| n.clone()).unwrap_or_default();
    let (w, title2) = (win.clone(), title.to_string());
    let on = Rc::new(on);
    nav_row(title, Some(&current), Some(icon_name), move || {
        let on = on.clone();
        choice_sheet(w.widget(), &title2, options.clone(), Some(selected.clone()), move |v| on(v));
    })
}

fn set(f: impl FnOnce(&mut settings::Settings)) {
    settings::update(f);
    events::emit(Event::Settings);
}

pub fn theme_name(k: &str) -> &'static str {
    match k {
        "light" => t("Light"),
        "dark" => t("Dark"),
        "black" => t("Pure black"),
        _ => t("Follow system"),
    }
}

pub fn lock_timeout_label(s: i64) -> &'static str {
    match s {
        0 => t("As soon as you leave the app"),
        60 => t("After 1 minute away"),
        300 => t("After 5 minutes away"),
        900 => t("After 15 minutes away"),
        3600 => t("After 1 hour away"),
        _ => t("Only when the app restarts"),
    }
}

fn slide_label(s: u32) -> &'static str {
    match s {
        2 => t("2 seconds"),
        8 => t("8 seconds"),
        _ => t("4 seconds"),
    }
}

fn build(win: &Window, col: &gtk::Box) {
    let s = settings::load();
    let g = group(Some(t("Library")), None);
    g.add(&choice(win, t("Grid size"), "view-grid-symbolic", (2..=6).map(|n| (n, n.to_string())).collect(), s.columns, |v| set(|s| s.columns = v)));
    g.add(&switch_row(t("On this day"), Some(t("Photos and videos from this date in earlier years, at the top of Photos")), Some("document-open-recent-symbolic"), s.on_this_day, |on| set(|s| s.on_this_day = on)));
    g.add(&choice(win, t("Slideshow speed"), "x-office-presentation-symbolic", SLIDES.iter().map(|x| (*x, slide_label(*x).to_string())).collect(), s.slide_seconds, |v| set(|s| s.slide_seconds = v)));
    let w = win.clone();
    let hidden = row(t("Hidden folders"), Some(t("Folders left out of the grids; tap to show one again")), Some("view-conceal-symbolic"));
    hidden.set_activatable(true);
    hidden.connect_activated(move |_| hidden_sheet(&w));
    hidden.add_suffix(&gtk::Label::builder().label(s.hidden_albums.len().to_string()).css_classes(["mono", "dim-label"]).build());
    hidden.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    g.add(&hidden);
    let w = win.clone();
    g.add(&nav_row(t("Library folders"), Some(t("Where GalleryCtrl finds your photos and videos: Pictures, Videos and any folder you add")), Some("folder-pictures-symbolic"), move || folders_sheet(&w)));
    for videos in [false, true] {
        let is = defaults::is_default(videos);
        let r = row(
            if videos { t("Use as default for videos") } else { t("Use as default for photos") },
            Some(match (videos, is) {
                (false, true) => t("GalleryCtrl opens photos you tap in other apps"),
                (true, true) => t("GalleryCtrl opens videos you tap in other apps"),
                (false, false) => t("Another app opens photos now. Tap to use GalleryCtrl"),
                (true, false) => t("Another app opens videos now. Tap to use GalleryCtrl"),
            }),
            Some(if videos { "camera-video-symbolic" } else { "image-x-generic-symbolic" }),
        );
        if is {
            r.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
        } else {
            r.set_activatable(true);
            let w = win.clone();
            r.connect_activated(move |_| {
                if !defaults::make_default(videos) {
                    w.toast(t("Couldn't change the default app"));
                }
                events::emit(Event::Settings);
            });
        }
        g.add(&r);
    }
    col.append(&g);

    let g = group(Some(t("Vault")), Some(t("The vault is encrypted with AES-256 and a key held in this phone's keyring. It isn't included in backups.")));
    g.add(&switch_row(t("Ask for the PIN for the vault"), Some(t("Asked every time you open the vault, with the app lock's PIN or fingerprint")), Some("system-lock-screen-symbolic"), s.lock_vault, |on| set(|s| s.lock_vault = on)));
    col.append(&g);

    let g = group(Some(t("Appearance")), None);
    g.add(&choice(win, t("Theme"), "weather-clear-night-symbolic", crate::theme::CHOICES.iter().map(|(k, _)| (k.to_string(), theme_name(k).to_string())).collect(), s.theme.clone(), |c| {
        set(|s| s.theme = c.clone());
        crate::theme::apply(&c);
    }));
    // As on Android, the look's two switches have no icons.
    g.add(&switch_row(t("Colour from wallpaper"), Some(t("Use your wallpaper's colour as the accent instead of this app's own")), None, s.wallpaper_colour, |on| {
        let s = settings::update(|s| s.wallpaper_colour = on);
        crate::theme::set_options(s.wallpaper_colour, s.reduce_transparency);
    }));
    g.add(&switch_row(t("Reduce transparency"), Some(t("Solid panels instead of glass, nothing blurred")), None, s.reduce_transparency, |on| {
        let s = settings::update(|s| s.reduce_transparency = on);
        crate::theme::set_options(s.wallpaper_colour, s.reduce_transparency);
    }));
    col.append(&g);

    privacy_group(win, col, &s);
    backup_group(win, col);
}

/// Settings > Library > Hidden folders: tap one to show it again.
fn hidden_sheet(win: &Window) {
    let (d, list) = crate::ui::actions::sheet(win, Some(t("Hidden folders")));
    let hidden = settings::load().hidden_albums;
    if hidden.is_empty() {
        let l = label(t("No folders are hidden. Long-press a folder in Albums to hide it."), &["dim-label"]);
        l.set_margin_start(12);
        l.set_margin_end(12);
        l.set_margin_top(12);
        l.set_margin_bottom(12);
        list.append(&l);
    }
    let all = library::items();
    let mut rows: Vec<(i64, Option<String>)> = hidden.iter().map(|id| (*id, all.iter().find(|i| i.album_id == *id).map(|i| i.album.clone()))).collect();
    rows.sort_by_key(|(_, n)| n.as_ref().map(|x| x.to_lowercase()).unwrap_or_else(|| "\u{FFFF}".into()));
    for (id, name) in rows {
        let present = name.is_some();
        let title = name.map(|n| if n.is_empty() { "—".to_string() } else { n }).unwrap_or_else(|| t("Folder no longer on the phone").to_string());
        crate::ui::actions::sheet_row(&d, &list, &title, Some(if present { t("Tap to show it again") } else { t("Tap to forget it") }), if present { "view-reveal-symbolic" } else { "folder-symbolic" }, move || {
            set(|s| s.hidden_albums.retain(|x| *x != id));
            library::refresh_favourites();
        });
    }
    let foot = label(t("Hiding only tidies up GalleryCtrl: the files stay where they are, other apps still see them and hidden folders are not locked. Use the vault for private photos."), &["dim-label", "caption"]);
    foot.set_margin_top(12);
    foot.set_margin_start(12);
    foot.set_margin_end(12);
    foot.set_margin_bottom(12);
    list.append(&foot);
}

/// The folders the library is read from (Android's "allow all or only some photos").
fn folders_sheet(win: &Window) {
    let (d, list) = crate::ui::actions::sheet(win, Some(t("Library folders")));
    let s = settings::load();
    let xdg = switch_row(t("Pictures and Videos"), Some(t("Your Pictures and Videos folders and everything in them")), Some("folder-pictures-symbolic"), s.use_xdg_folders, |on| {
        set(|s| s.use_xdg_folders = on);
        library::reload();
    });
    list.append(&xdg);
    for p in s.extra_folders.clone() {
        let r = row(&p, None, Some("folder-symbolic"));
        let p2 = p.clone();
        let rm = gtk::Button::builder().icon_name("list-remove-symbolic").css_classes(["flat"]).tooltip_text(t("Remove")).valign(gtk::Align::Center).build();
        let d2 = d.clone();
        rm.connect_clicked(move |_| {
            set(|s| s.extra_folders.retain(|x| *x != p2));
            library::reload();
            d2.close();
        });
        r.add_suffix(&rm);
        list.append(&r);
    }
    let w = win.clone();
    crate::ui::actions::sheet_row(&d, &list, t("Add a folder"), Some(t("Its photos and videos show in GalleryCtrl too")), "list-add-symbolic", move || {
        lock::expect_return();
        let fd = gtk::FileDialog::builder().modal(true).title(t("Add a folder")).build();
        fd.select_folder(Some(w.widget()), gio::Cancellable::NONE, move |r| {
            if let Some(p) = r.ok().and_then(|f| f.path()) {
                let p = p.to_string_lossy().to_string();
                set(|s| {
                    if !s.extra_folders.contains(&p) {
                        s.extra_folders.push(p);
                    }
                });
                library::reload();
            }
        });
    });
}

fn backup_group(win: &Window, col: &gtk::Box) {
    let g = group(Some(t("Back up and restore")), Some(t("Only GalleryCtrl's settings go in the file: no PIN, no keys, no vault and no photos.")));
    let w = win.clone();
    g.add(&action_row(t("Save settings to a file"), Some(t("Grid, On this day, slideshow, privacy options, hidden and pinned folders")), Some("galleryctrl-download-symbolic"), move || {
        lock::expect_return();
        let d = gtk::FileDialog::builder().initial_name(format!("galleryctrl-settings-{}.json", crate::ui::util::today_iso())).modal(true).build();
        let w2 = w.clone();
        d.save(Some(w.widget()), gio::Cancellable::NONE, move |res| {
            let Ok(file) = res else { return };
            let now = glib::DateTime::now_local().ok().and_then(|d| d.format_iso8601().ok()).map(|s| s.to_string()).unwrap_or_default();
            let items = library::items();
            let text = backup::export(&settings::load(), &|id| items.iter().find(|i| i.album_id == id).map(|i| i.album.clone()), &now);
            let ok = file.path().is_some_and(|p| std::fs::write(p, text).is_ok());
            w2.toast(if ok { t("Settings saved") } else { t("Couldn't save the file") });
        });
    }));
    let w = win.clone();
    g.add(&action_row(t("Restore settings from a file"), Some(t("Shows what will be replaced first")), Some("galleryctrl-upload-symbolic"), move || {
        lock::expect_return();
        let d = gtk::FileDialog::builder().modal(true).build();
        let w2 = w.clone();
        d.open(Some(w.widget()), gio::Cancellable::NONE, move |res| {
            let Ok(file) = res else { return };
            let Some(p) = file.path() else { return };
            let bytes = match std::fs::metadata(&p) {
                Ok(m) if m.len() as usize > backup::MAX_BYTES => {
                    w2.toast(t("This isn't a GalleryCtrl settings file"));
                    return;
                }
                Ok(_) => std::fs::read(&p).ok(),
                Err(_) => None,
            };
            let Some(bytes) = bytes else {
                w2.toast(t("Couldn't read the file"));
                return;
            };
            match backup::parse(&String::from_utf8_lossy(&bytes)) {
                Err(BackupError::TooNew) => w2.toast(t("This file is from a newer GalleryCtrl. Update the app first.")),
                Err(BackupError::NotValid) => w2.toast(t("This isn't a GalleryCtrl settings file")),
                Ok(b) => restore_question(&w2, b),
            }
        });
    }));
    col.append(&g);
}

fn restore_question(win: &Window, b: backup::Backup) {
    let items = library::items();
    let names = |l: &Option<Vec<backup::BackupFolder>>| -> String {
        match l {
            Some(v) if !v.is_empty() => v.iter().map(|x| if !x.name.is_empty() { x.name.clone() } else { items.iter().find(|i| i.album_id == x.id).map(|i| i.album.clone()).unwrap_or_else(|| format!("#{}", x.id)) }).collect::<Vec<_>>().join(", "),
            _ => t("none").to_string(),
        }
    };
    let when: String = b.created_at.clone().unwrap_or_else(|| "?".into()).chars().take(10).collect();
    let body = f("Saved on {date}.\n\nThis replaces your grid size, On this day and slideshow speed, your hidden folders ({hidden}) and pinned folders ({pinned}).\n\nPrivacy settings can only get stricter: the file can turn on Hide in screenshots, Hide in recent apps and the vault PIN, or make Lock again sooner, but never the other way round. The app lock and your PIN don't change.", &[("date", &when), ("hidden", &names(&b.hidden_folders)), ("pinned", &names(&b.pinned_folders))]);
    let w = win.clone();
    confirm(win.widget(), t("Restore these settings?"), &body, t("Restore"), false, move || {
        let ok = settings::change(|s| *s = backup::apply(&b, s)).1;
        events::emit(Event::Settings);
        library::refresh_favourites();
        if ok {
            w.toast(t("Settings restored"));
        }
    });
}

fn privacy_group(win: &Window, col: &gtk::Box, s: &settings::Settings) {
    let g = group(Some(t("Privacy and security")), Some(t("GalleryCtrl works fully offline: it has no internet permission, analytics, cloud or AI service. Your photos stay where they are on this phone.")));
    let w = win.clone();
    g.add(&switch_row(t("App lock"), Some(t("Ask for an app PIN (and optionally your fingerprint) when opening GalleryCtrl. The vault can ask for it on its own too.")), Some("system-lock-screen-symbolic"), lock::enabled(), move |on| {
        if on {
            crate::ui::lock::enable(&w);
        } else {
            crate::ui::lock::disable(&w);
        }
    }));
    if lock::enabled() {
        let w = win.clone();
        g.add(&nav_row(t("Change app PIN"), Some(&f("At least {n} digits, separate from your phone's PIN", &[("n", &lock::PIN_MIN)])), Some("dialog-password-symbolic"), move || crate::ui::lock::change(&w)));
        let fp_on = lock::fingerprint_enabled();
        let fp = switch_row(t("Unlock with fingerprint"), Some(t("Your fingerprint, checked by the phone itself. The PIN is still needed after a restart and every 72 hours.")), Some("auth-fingerprint-symbolic"), fp_on, {
            let w = win.clone();
            move |on| {
                if !on {
                    rt::spawn_local(async { rt::run(lock::disable_fingerprint()).await });
                    return;
                }
                // (Left without the PIN: this page is built again, with the row off.)
                let (w2, at) = (w.clone(), lock::locks());
                crate::ui::lock::before_fingerprint(&w, std::rc::Rc::new(move || {
                    if lock::locks() != at {
                        return;
                    }
                    // Confirm your fingerprint once before it can unlock.
                    let w = w2.clone();
                    w.toast(t("Touch the fingerprint sensor"));
                    rt::spawn_local(async move {
                        let ok = lock::verify_fingerprint_since(at).await && rt::run(lock::enable_fingerprint()).await;
                        if lock::locks() != at {
                            return;
                        }
                        if !ok {
                            w.toast(t("Couldn't set up fingerprint unlock"));
                        }
                        events::emit(Event::Settings);
                    });
                }));
            }
        });
        if !fp_on {
            let fp2 = fp.clone();
            fp.set_sensitive(false);
            rt::spawn_local(async move {
                let have = lock::fingerprint_available().await;
                fp2.set_sensitive(have);
                if !have {
                    fp2.set_subtitle(t("Set up a fingerprint on this phone first"));
                }
            });
        }
        g.add(&fp);
        g.add(&choice(win, t("Lock again"), "alarm-symbolic", LOCK_TIMEOUTS.iter().map(|s| (*s, lock_timeout_label(*s).to_string())).collect(), s.lock_timeout, |v| set(|s| s.lock_timeout = v)));
    }
    col.append(&g);
}
