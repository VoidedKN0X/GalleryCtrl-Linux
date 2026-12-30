// SPDX-License-Identifier: GPL-3.0-only
//! What can be done with photos and videos from a grid's selection or the viewer (Actions.kt,
//! Organize.kt): share, favourite, delete for good, move to the vault, move, copy, rename, set as
//! wallpaper and edit.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::data::favourites;
use crate::i18n::{f, plural, t};
use crate::media::library::{self, MediaItem};
use crate::media::{edits, vault};
use crate::rt;
use crate::ui::widgets::*;
use crate::ui::window::Window;

/// Hands files to another app, exactly as they are (Android's share sheet): one file opens the
/// "Open with" chooser; several show their folder, to send from the file manager.
pub fn share(win: &Window, items: &[MediaItem]) {
    let Some(first) = items.first() else { return };
    crate::data::lock::expect_return();
    let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&first.path)));
    let w = win.clone();
    let cb = move |r: Result<(), glib::Error>| {
        if let Err(e) = r {
            if !e.matches(gtk::DialogError::Dismissed) && !e.matches(gtk::DialogError::Cancelled) {
                w.toast(t("No app on this phone could open this."));
            }
        }
    };
    if items.len() == 1 {
        launcher.set_always_ask(true);
        launcher.launch(Some(win.widget()), gio::Cancellable::NONE, cb);
    } else {
        launcher.open_containing_folder(Some(win.widget()), gio::Cancellable::NONE, cb);
    }
}

pub fn toggle_favourite(items: &[MediaItem]) {
    let on = !items.iter().all(|i| i.favorite);
    favourites::set(&items.iter().map(|i| i.path.clone()).collect::<Vec<_>>(), on);
    library::refresh_favourites();
}

/// Deletes for good, after asking (there's no trash bin).
pub fn delete(win: &Window, items: Vec<MediaItem>, done: Rc<dyn Fn()>) {
    let n = items.len() as i64;
    let w = win.clone();
    confirm(win.widget(), &plural(n, "Delete {n} item?", "Delete {n} items?", &[]), t("There's no trash bin: deleted photos and videos can't be recovered."), t("Delete"), true, move || {
        let items = items.clone();
        let (w, done) = (w.clone(), done.clone());
        rt::spawn_local(async move {
            let all = items.clone();
            let gone = rt::thread(move || items.iter().filter(|i| edits::delete(&i.path).is_ok()).count()).await;
            forget_recent(&all.into_iter().filter(|i| !i.path.exists()).collect::<Vec<_>>());
            library::reload();
            if (gone as i64) < n {
                w.toast(&f("{done} of {of} done; the others couldn't be changed there", &[("done", &gone), ("of", &n)]));
            }
            done();
        });
    });
}

/// Takes files that are gone (deleted, or moved into the vault) off the desktop's list of recently
/// used files, where another app or a file chooser may have put them: their names don't stay there.
fn forget_recent(items: &[MediaItem]) {
    let recent = gtk::RecentManager::default();
    for i in items {
        let _ = recent.remove_item(&crate::media::video::uri(&i.path));
    }
}

/// Encrypts into the vault (on a thread of its own, so it always finishes), then asks to delete
/// the originals from the library (Android's own delete confirmation).
pub fn move_to_vault(win: &Window, items: Vec<MediaItem>) {
    if items.is_empty() {
        return;
    }
    let w = win.clone();
    w.toast(t("Moving to the vault…"));
    rt::spawn_local(async move {
        let wanted = items.len();
        let stored = rt::thread(move || vault::add(&items)).await;
        let failed = wanted - stored.len();
        if failed > 0 && vault::shut() {
            w.toast(t("The vault can't be opened now, so nothing was moved. Everything is still in your library."));
        } else if failed > 0 {
            w.toast(&plural(failed as i64, "{n} item couldn't be moved to the vault. It's still in your library.", "{n} items couldn't be moved to the vault. They're still in your library.", &[]));
        }
        if stored.is_empty() {
            return;
        }
        // GalleryCtrl may have locked meanwhile: asked once it's open again.
        let w2 = w.clone();
        w.open(crate::ui::window::Pending::Do(Rc::new(move || ask_originals(&w2, stored.clone()))));
    });
}

/// Asks to delete the originals of [stored], as far as they are (still) in the vault.
fn ask_originals(w: &Window, stored: Vec<MediaItem>) {
    let kept = vault::entries();
    let stored: Vec<MediaItem> = stored.into_iter().filter(|i| kept.iter().any(|e| e.name == i.name && e.size == i.size && e.date == i.date)).collect();
    if stored.is_empty() {
        return;
    }
    let n = stored.len() as i64;
    let w2 = w.clone();
    confirm(w.widget(), &plural(n, "Remove {n} original from your library?", "Remove {n} originals from your library?", &[]), t("They're encrypted in the vault now. The originals in your library are deleted for good."), t("Delete"), true, move || {
        let stored = stored.clone();
        let w3 = w2.clone();
        rt::spawn_local(async move {
            let gone = stored.clone();
            rt::thread(move || stored.iter().for_each(|i| edits::wipe_or_delete(&i.path))).await;
            crate::media::thumbs::forget(&gone);
            forget_recent(&gone);
            library::reload();
            let _ = w3;
        });
    });
}

/// A bottom sheet with a title and rows (CtrlBottomSheet + GroupRow).
pub fn sheet(win: &Window, title: Option<&str>) -> (adw::Dialog, gtk::ListBox) {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).margin_start(12).margin_end(12).margin_bottom(16).build();
    let d = adw::Dialog::builder().content_width(crate::ui::widgets::sheet_width(win.widget(), 480)).build();
    if let Some(t) = title {
        d.set_title(t);
    }
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(560).child(&list).build();
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
    let l2 = list.clone();
    glib::idle_add_local_once(move || fit(&l2));
    (d, list)
}

/// Makes a sheet as tall as its rows (up to a limit), after rows were added.
pub fn fit(list: &gtk::ListBox) {
    let (_, nat, _, _) = list.measure(gtk::Orientation::Vertical, 456);
    if let Some(sc) = list.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() {
        // (Not higher than the window, a phone on its side: the last rows were out of reach.)
        let room = list.root().map_or(0, |r| r.height());
        sc.set_min_content_height((nat + 16).min(if room > 0 { (room - 100).clamp(120, 560) } else { 560 }));
    }
}

pub fn sheet_row(d: &adw::Dialog, list: &gtk::ListBox, title: &str, sub: Option<&str>, icon_name: &str, on: impl Fn() + 'static) -> adw::ActionRow {
    let d = d.clone();
    let r = action_row(title, sub, Some(icon_name), move || {
        d.close();
        on();
    });
    list.append(&r);
    r
}

/// Selection > More: move, copy, rename.
pub fn more_sheet(win: &Window, items: Vec<MediaItem>, done: Rc<dyn Fn()>) {
    let (d, list) = sheet(win, None);
    let (w, i, dn) = (win.clone(), items.clone(), done.clone());
    sheet_row(&d, &list, t("Move to…"), None, "document-send-symbolic", move || pick_folder(&w, true, i.clone(), dn.clone()));
    let (w, i, dn) = (win.clone(), items.clone(), done.clone());
    sheet_row(&d, &list, t("Copy to…"), None, "edit-copy-symbolic", move || pick_folder(&w, false, i.clone(), dn.clone()));
    if items.len() == 1 {
        let (w, i, dn) = (win.clone(), items[0].clone(), done.clone());
        sheet_row(&d, &list, t("Rename"), None, "text-editor-symbolic", move || rename(&w, i.clone(), dn.clone()));
    }
}

/// The folder sheet for moving or copying, with "New folder" first.
pub fn pick_folder(win: &Window, moving: bool, items: Vec<MediaItem>, done: Rc<dyn Fn()>) {
    let (d, list) = sheet(win, Some(if moving { t("Move to folder") } else { t("Copy to folder") }));
    let parent = edits::new_folder_parent();
    let parent_name = parent.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let (w, i, dn) = (win.clone(), items.clone(), done.clone());
    sheet_row(&d, &list, t("New folder"), Some(&f("Made in {x}", &[("x", &parent_name)])), "folder-new-symbolic", move || new_folder(&w, moving, i.clone(), dn.clone()));
    for (path, name, count) in library::folders() {
        let (w, i, dn) = (win.clone(), items.clone(), done.clone());
        let p2 = path.clone();
        let r = sheet_row(&d, &list, if name.is_empty() { "—" } else { &name }, Some(library::relative(&path).trim_end_matches('/')), "folder-symbolic", move || run(&w, moving, i.clone(), p2.clone(), dn.clone()));
        r.add_suffix(&gtk::Label::builder().label(count.to_string()).css_classes(["mono", "dim-label"]).build());
    }
}

/// A one-line text dialog (folder name, new file name); [valid] enables the confirm button.
pub fn text_dialog(win: &Window, title: &str, initial: &str, label: &str, confirm_label: &str, valid: impl Fn(&str) -> bool + 'static, on: impl Fn(String) + 'static) {
    let d = adw::AlertDialog::new(Some(title), None);
    let e = adw::EntryRow::builder().title(label).text(initial).activates_default(true).build();
    crate::ui::hint::fits(&e);
    let lb = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    lb.append(&e);
    d.set_extra_child(Some(&lb));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", confirm_label)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_response_enabled("ok", valid(initial));
    let valid = Rc::new(valid);
    let (d2, v2) = (d.clone(), valid.clone());
    e.connect_changed(move |e| {
        let t = e.text().chars().take(120).collect::<String>();
        d2.set_response_enabled("ok", v2(&t));
    });
    let e2 = e.clone();
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            let t: String = e2.text().chars().take(120).collect();
            if valid(&t) {
                on(t);
            }
        }
    });
    d.present(Some(win.widget()));
    e.grab_focus();
}

fn new_folder(win: &Window, moving: bool, items: Vec<MediaItem>, done: Rc<dyn Fn()>) {
    let w = win.clone();
    text_dialog(win, t("New folder"), "", t("Folder name"), if moving { t("Move") } else { t("Copy") }, |s| edits::new_folder_path(s).is_some(), move |name| {
        if let Some(p) = edits::new_folder_path(&name) {
            run(&w, moving, items.clone(), p, done.clone());
        }
    });
}

fn run(win: &Window, moving: bool, items: Vec<MediaItem>, dir: PathBuf, done: Rc<dyn Fn()>) {
    let w = win.clone();
    let n = items.len();
    // Copying shows its progress.
    let progress = (!moving).then(|| {
        let d = adw::AlertDialog::new(Some(&plural(n as i64, "Copying {n} item…", "Copying {n} items…", &[])), None);
        let bar = gtk::ProgressBar::new();
        d.set_extra_child(Some(&bar));
        d.set_can_close(false);
        d.present(Some(w.widget()));
        (d, bar)
    });
    let (tx, rx) = async_channel::unbounded::<usize>();
    if let Some((_, bar)) = &progress {
        let bar = bar.clone();
        rt::spawn_local(async move {
            while let Ok(k) = rx.recv().await {
                bar.set_fraction(k as f64 / n.max(1) as f64);
            }
        });
    }
    rt::spawn_local(async move {
        let ok = rt::thread(move || {
            let mut ok = 0;
            for (k, i) in items.iter().enumerate() {
                let r = if moving { edits::move_to(&i.path, &dir).map(|_| ()) } else { edits::copy_to(&i.path, &dir).map(|_| ()) };
                if r.is_ok() {
                    ok += 1;
                }
                let _ = tx.send_blocking(k + 1);
            }
            ok
        })
        .await;
        if let Some((d, _)) = progress {
            d.set_can_close(true);
            d.force_close();
        }
        library::reload();
        let text = if ok == n {
            if moving { plural(ok as i64, "{n} item moved", "{n} items moved", &[]) } else { plural(ok as i64, "{n} item copied", "{n} items copied", &[]) }
        } else {
            f("{done} of {of} done; the others couldn't be changed there", &[("done", &ok), ("of", &n)])
        };
        w.toast(&text);
        done();
    });
}

pub fn rename(win: &Window, item: MediaItem, done: Rc<dyn Fn()>) {
    let label = match edits::extension(&item.name) {
        Some(e) => f("Name (the .{x} ending stays)", &[("x", &e)]),
        None => t("File name").to_string(),
    };
    let (w, old) = (win.clone(), item.name.clone());
    let old2 = old.clone();
    text_dialog(win, t("Rename"), edits::base_name(&item.name), &label, t("Rename"), move |s| edits::with_extension(s, &old2).is_some(), move |base| {
        let Some(new) = edits::with_extension(&base, &old) else { return };
        if new == old {
            return;
        }
        let r = edits::rename(&item.path, &new);
        library::reload();
        w.toast(match &r {
            Ok(_) => t("Renamed"),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => t("Couldn't rename it. Is there already a file with that name?"),
            Err(_) => t("Couldn't rename it: it can't be changed there."),
        });
        if r.is_ok() {
            done();
        }
    });
}

/// Set as wallpaper: a copy goes to ~/.local/share/backgrounds (as GNOME Settings does), so the
/// wallpaper stays when the photo is moved or deleted, and the desktop's background points to it.
pub fn set_wallpaper(win: &Window, item: &MediaItem) {
    let src = item.path.clone();
    let w = win.clone();
    rt::spawn_local(async move {
        let copied = rt::thread(move || -> Option<PathBuf> {
            let dir = glib::user_data_dir().join("backgrounds");
            std::fs::create_dir_all(&dir).ok()?;
            let name = format!("galleryctrl-{}", src.file_name()?.to_string_lossy());
            let to = dir.join(name);
            std::fs::copy(&src, &to).ok()?;
            Some(to)
        })
        .await;
        let ok = copied.is_some_and(|p| {
            let Some(schema) = gio::SettingsSchemaSource::default().and_then(|s| s.lookup("org.gnome.desktop.background", true)) else { return false };
            let s = gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None);
            let uri = crate::media::video::uri(&p);
            let mut ok = s.set_string("picture-uri", &uri).is_ok();
            if schema.has_key("picture-uri-dark") {
                ok &= s.set_string("picture-uri-dark", &uri).is_ok();
            }
            if schema.has_key("picture-options") {
                let _ = s.set_string("picture-options", "zoom");
            }
            gio::Settings::sync();
            ok
        });
        w.toast(if ok { t("Wallpaper set") } else { t("Couldn't set the wallpaper") });
    });
}

/// Edit in LumenCtrl if it's installed, otherwise in any app you choose.
pub fn edit(win: &Window, path: &Path) {
    crate::data::lock::expect_return();
    let file = gio::File::for_path(path);
    if let Some(lumen) = crate::data::defaults::app("com.vknxworks.LumenCtrl.desktop") {
        if lumen.launch(&[file.clone()], gio::AppLaunchContext::NONE).is_ok() {
            return;
        }
    }
    let launcher = gtk::FileLauncher::new(Some(&file));
    launcher.set_always_ask(true);
    let w = win.clone();
    launcher.launch(Some(win.widget()), gio::Cancellable::NONE, move |r| {
        if let Err(e) = r {
            if !e.matches(gtk::DialogError::Dismissed) && !e.matches(gtk::DialogError::Cancelled) {
                w.toast(t("No app on this phone could open this."));
            }
        }
    });
}
