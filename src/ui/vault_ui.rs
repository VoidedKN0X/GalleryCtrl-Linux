// SPDX-License-Identifier: GPL-3.0-only
//! The vault (VaultGate, VaultScreen, VaultViewer): behind its own PIN screen when the app lock and
//! "Ask for the PIN for the vault" are on, asked every time the vault is opened. Leaving the vault
//! closes it again and forgets its thumbnails.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use adw::prelude::*;
use gtk::glib;

use crate::data::{lock, settings};
use crate::events::{self, Event};
use crate::i18n::t;
use crate::media::vault::{self, VaultEntry};
use crate::media::{mime, video};
use crate::rt;
use crate::ui::player::Player;
use crate::ui::widgets::*;
use crate::ui::window::Window;
use crate::ui::zoom::ZoomView;

thread_local! {
    /// The vault has been unlocked and is open right now (VaultLock.open).
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

pub fn close() {
    OPEN.with(|o| o.set(false));
}

pub fn open(win: &Window) {
    if lock::enabled() && settings::load().lock_vault && !OPEN.with(|o| o.get()) {
        let w = win.clone();
        crate::ui::lock::vault_pin(win, Rc::new(move || {
            OPEN.with(|o| o.set(true));
            w.push(&page(&w));
        }));
    } else {
        OPEN.with(|o| o.set(true));
        win.push(&page(win));
    }
}

fn page(win: &Window) -> adw::NavigationPage {
    let col = vbox(6);
    let hint = label(t("Encrypted with a key in this phone's keyring. Tap an item to view, restore or delete it."), &["dim-label", "caption"]);
    hint.set_margin_start(16);
    hint.set_margin_end(16);
    let grid = gtk::Grid::builder().column_homogeneous(true).column_spacing(2).row_spacing(2).build();
    let stack = gtk::Stack::new();
    stack.set_vexpand(true);
    let inner = vbox(6);
    // What isn't as it was: a list that was gone, files that don't open.
    let wrong = label("", &["caption", "warning"]);
    for l in [&hint, &wrong] {
        l.set_wrap(true);
    }
    wrong.set_xalign(0.0);
    wrong.set_margin_start(16);
    wrong.set_margin_end(16);
    col.append(&wrong);
    inner.append(&hint);
    inner.append(&grid);
    stack.add_named(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&inner).build(), Some("grid"));
    stack.add_named(&scrolls(&message_view("system-lock-screen-symbolic", t("The vault is empty"), Some(t("Select photos or videos and tap the lock to move them here. They're encrypted inside GalleryCtrl and removed from your library, so other apps can't see them.")), None)), Some("empty"));
    stack.add_named(&scrolls(&message_view("system-lock-screen-symbolic", t("The vault can't be opened now"), Some(t("This phone's keyring doesn't give its key, or it can't be read from the storage. Nothing was deleted or changed. Close GalleryCtrl and open it again; restarting the phone can help too.")), None)), Some("shut"));
    // (A long text: it scrolls at a large text size.)
    let gone = message_view("system-lock-screen-symbolic", t("The vault's key isn't there"), Some(t("This phone's keyring answered, but it didn't have the key of this vault. That can be for a while only. Nothing was deleted.\n\nClose GalleryCtrl, restart the phone and look here again. If the vault opens then, export it at once.\n\nIf the key stays away, nobody can open this vault any more. To start again with an empty one, turn the app lock on and use \"Forgot PIN?\" on its page: that deletes this vault for good.")), None);
    stack.add_named(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&gone).build(), Some("lost"));
    stack.add_named(&adw::Spinner::builder().width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).build(), Some("loading"));
    col.append(&stack);
    let thumbs: Rc<RefCell<std::collections::HashMap<String, gtk::gdk::Texture>>> = Rc::new(RefCell::new(Default::default()));
    let build = {
        let (grid, stack, w, thumbs, wrong) = (grid.clone(), stack.clone(), win.clone(), thumbs.clone(), wrong.clone());
        Rc::new(move || {
            while let Some(c) = grid.first_child() {
                grid.remove(&c);
            }
            let entries = vault::entries();
            let mut said: Vec<String> = vec![];
            if vault::names_lost() {
                said.push(t("The vault's list was gone. Your photos and videos are still here, but without their names.").into());
            }
            if vault::damaged_files() > 0 {
                said.push(crate::i18n::plural(vault::damaged_files() as i64, "{n} file in the vault can't be opened. It is kept.", "{n} files in the vault can't be opened. They are kept.", &[]));
            }
            wrong.set_label(&said.join("\n"));
            wrong.set_visible(!said.is_empty());
            stack.set_visible_child_name(if vault::key_lost() { "lost" } else if vault::shut() { "shut" } else if entries.is_empty() { "empty" } else { "grid" });
            for (k, e) in entries.into_iter().enumerate() {
                let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).build();
                let o = gtk::Overlay::new();
                o.add_css_class("tile");
                o.set_child(Some(&pic));
                if e.is_video() {
                    let i = icon("media-playback-start-symbolic", 24, &["tile-badge"]);
                    i.set_halign(gtk::Align::Center);
                    i.set_valign(gtk::Align::Center);
                    o.add_overlay(&i);
                }
                let frame = crate::ui::square::Square::new(&o);
                if let Some(t) = thumbs.borrow().get(&e.id) {
                    pic.set_paintable(Some(t));
                } else {
                    let (e2, p2, th, ow) = (e.clone(), pic.clone(), thumbs.clone(), o.downgrade());
                    rt::spawn_local(async move {
                        let (id, video) = (e2.id.clone(), e2.is_video());
                        if let Some(t) = rt::thread(move || vault::thumbnail(&e2)).await {
                            p2.set_paintable(Some(&t));
                            th.borrow_mut().insert(id, t);
                        } else if let (false, Some(o)) = (video, ow.upgrade()) {
                            o.add_overlay(&crate::ui::grid::no_picture());
                        }
                    });
                }
                if crate::test_env("GALLERYCTRL_VAULT_ITEM").ok().and_then(|v| v.parse::<usize>().ok()) == Some(k) {
                    unsafe { std::env::remove_var("GALLERYCTRL_VAULT_ITEM") };
                    let (w2, e2) = (w.clone(), e.clone());
                    glib::idle_add_local_once(move || viewer(&w2, e2));
                }
                let click = gtk::GestureClick::new();
                let (w2, e2) = (w.clone(), e.clone());
                click.connect_released(move |_, _, _, _| viewer(&w2, e2.clone()));
                frame.add_controller(click);
                frame.set_hexpand(true);
                grid.attach(&frame, (k % 3) as i32, (k / 3) as i32, 1, 1);
            }
        })
    };
    if vault::entries().is_empty() && vault::new_vault() {
        build();
    } else {
        stack.set_visible_child_name("loading");
        crate::data::guard::ask_again(); // (you open the vault: the keyring may show its question)
        let b = build.clone();
        rt::spawn_local(async move {
            rt::thread(vault::load).await;
            b();
        });
    }
    let b = build.clone();
    events::on(Event::Vault, &col, move || b());
    let bar = BackBar::new(t("Vault"), None);
    let more = gtk::Button::builder().icon_name("view-more-symbolic").tooltip_text(t("Copy of the vault")).css_classes(["square-button"]).valign(gtk::Align::Center).build();
    more.update_property(&[gtk::accessible::Property::Label(t("Copy of the vault"))]);
    let w = win.clone();
    more.connect_clicked(move |_| copy_sheet(&w));
    bar.pack_end(&more);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&bar.hb);
    tv.set_content(Some(&col));
    let p = adw::NavigationPage::builder().title(t("Vault")).tag("vault").child(&tv).build();
    match crate::test_env("GALLERYCTRL_VAULT_COPY").as_deref() {
        Ok("sheet") => {
            let w = win.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || copy_sheet(&w));
        }
        Ok("export") => {
            let w = win.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || export(&w));
        }
        Ok(v) if v.starts_with("import:") => {
            let (w, f) = (win.clone(), std::path::PathBuf::from(&v[7..]));
            glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || import_password(&w, f));
        }
        _ => {}
    }
    // Leaving the vault closes it again (its PIN is asked next time).
    let w = win.clone();
    p.connect_hidden(move |p| {
        if !w.nav().navigation_stack().iter::<adw::NavigationPage>().flatten().any(|x| &x == p) {
            close();
            thumbs.borrow_mut().clear();
        }
    });
    p
}

/// A photo or video from the vault: photos decrypted in memory only, videos streamed from the
/// encrypted file piece by piece (seeking works, nothing decrypted is written).
fn viewer(win: &Window, e: VaultEntry) {
    let overlay = gtk::Overlay::new();
    overlay.add_css_class("viewer");
    let player: Rc<RefCell<Option<Player>>> = Rc::new(RefCell::new(None));
    let playing = Rc::new(Cell::new(true));
    if e.is_video() {
        if let Some(r) = vault::reader(&e) {
            let pl = Player::new(video::Src::Vault(Arc::new(Mutex::new(r))), None);
            pl.root.set_margin_top(16);
            pl.root.set_margin_bottom(76);
            overlay.set_child(Some(&pl.root));
            pl.set_active(true);
            player.replace(Some(pl));
        }
    } else {
        let z = ZoomView::new();
        overlay.set_child(Some(&z));
        let (zw, e2, pl2) = (z.downgrade(), e.clone(), playing.clone());
        rt::spawn_local(async move {
            let animated = mime::might_animate(&e2.mime);
            let r = rt::thread(move || {
                let t = vault::image(&e2, 4096);
                let jpeg_xl = t.is_none() && vault::bytes(&e2).is_some_and(|b| crate::picsize::jpeg_xl(&b));
                (t, if animated { vault::bytes(&e2) } else { None }, jpeg_xl)
            }).await;
            let Some(z) = zw.upgrade() else { return };
            match r.0 {
                Some(t) => z.set_paintable(Some(&t)),
                None => {
                    if let Some(o) = z.parent().and_downcast::<gtk::Overlay>() {
                        o.add_overlay(&crate::ui::viewer::cant_show(r.2));
                    }
                }
            }
            if let Some(b) = r.1 {
                crate::ui::viewer::run_animation(&z, crate::media::decode::animate(None, Some(b)), pl2);
            }
        });
    }
    let bar = hbox(0);
    bar.set_homogeneous(true);
    bar.add_css_class("viewer-bar");
    bar.set_valign(gtk::Align::End);
    let w = win.clone();
    let back = square_button("go-previous-symbolic", t("Back"), move || {
        w.nav().pop();
    });
    let (w, e2) = (win.clone(), e.clone());
    let busy = Rc::new(Cell::new(false));
    let restore = square_button("document-revert-symbolic", t("Restore to library"), move || {
        if busy.replace(true) {
            return;
        }
        let (w, e, busy) = (w.clone(), e2.clone(), busy.clone());
        rt::spawn_local(async move {
            let ok = rt::thread(move || vault::restore(&e)).await;
            busy.set(false);
            if ok != vault::Restored::No {
                if ok == vault::Restored::AlsoInVault {
                    w.toast(t("Restored, but it couldn't be taken out of the vault: it's in both now."));
                }
                crate::media::library::reload();
                if w.nav().visible_page().and_then(|p| p.tag()).as_deref() == Some("vault-item") {
                    w.nav().pop();
                }
            } else {
                w.toast(t("Couldn't restore this item. It's still in the vault."));
            }
        });
    });
    let (w, e2) = (win.clone(), e.clone());
    let delete = square_button("user-trash-symbolic", t("Delete"), move || {
        let (w2, e3) = (w.clone(), e2.clone());
        confirm(w.widget(), t("Delete from the vault?"), t("This is the only copy. It can't be recovered."), t("Delete"), true, move || {
            let (w3, e4) = (w2.clone(), e3.clone());
            rt::spawn_local(async move {
                if rt::thread(move || vault::remove(&e4)).await {
                    w3.nav().pop();
                } else {
                    w3.toast(t("Couldn't delete this item. It's still in the vault."));
                }
            });
        });
    });
    for b in [&back, &restore, &delete] {
        b.add_css_class("on-dark");
        b.set_halign(gtk::Align::Center);
        bar.append(b);
    }
    overlay.add_overlay(&bar);
    let page = adw::NavigationPage::builder().title(&e.name).tag("vault-item").child(&overlay).build();
    let (p2, p3, played) = (player.clone(), player.clone(), Rc::new(Cell::new(false)));
    let played2 = played.clone();
    crate::ui::covered::watch(
        &page,
        move || {
            if let Some(p) = p2.borrow().as_ref().filter(|p| p.playing()) {
                played.set(true);
                p.set_active(false);
            }
        },
        move || {
            if let Some(p) = p3.borrow().as_ref().filter(|_| played2.take()) {
                p.set_active(true);
            }
        },
    );
    page.connect_hidden(move |_| {
        playing.set(false);
        if let Some(p) = player.borrow_mut().take() {
            p.stop();
        }
    });
    win.push(&page);
}

/// The vault's "copy" sheet: a password-protected export to keep elsewhere, and bringing one back.
fn copy_sheet(win: &Window) {
    let (d, list) = crate::ui::actions::sheet(win, Some(t("Copy of the vault")));
    let w = win.clone();
    let r = crate::ui::actions::sheet_row(&d, &list, t("Export the vault to a file"), Some(t("One file, encrypted with a password you choose. Keep it somewhere else: the vault itself can't be read on another phone or after a reset.")), "galleryctrl-download-symbolic", move || if vault::shut() { w.toast(t("The vault can't be opened now")) } else { export(&w) });
    r.set_subtitle_lines(0);
    r.set_sensitive(!vault::entries().is_empty() || vault::shut());
    let w = win.clone();
    let r = crate::ui::actions::sheet_row(&d, &list, t("Bring in a vault export"), Some(t("Adds the photos and videos of an export file to this vault. The file isn't changed.")), "galleryctrl-upload-symbolic", move || {
        lock::expect_return();
        let fd = gtk::FileDialog::builder().modal(true).title(t("Bring in a vault export")).build();
        let w2 = w.clone();
        fd.open(Some(w.widget()), gtk::gio::Cancellable::NONE, move |res| {
            if let Some(p) = res.ok().and_then(|f| f.path()) {
                import_password(&w2, p);
            }
        });
    });
    r.set_subtitle_lines(0);
}

fn password_row(title: &str) -> adw::PasswordEntryRow {
    let r = adw::PasswordEntryRow::builder().title(title).build();
    crate::ui::hint::fits(&r);
    r
}

/// Enter in a password field does what the button does (`ok` off: nothing).
fn enter_goes_on(d: &adw::AlertDialog, rows: &[&adw::PasswordEntryRow]) {
    d.set_default_response(Some("ok"));
    for r in rows {
        r.set_activates_default(true);
    }
}

/// A small dialog that stays while a copy is written or read.
fn busy(win: &Window, text: &str) -> (adw::Dialog, gtk::Label) {
    let l = label(text, &["dim-label"]);
    l.set_wrap(true);
    l.set_justify(gtk::Justification::Center);
    let b = vbox(14);
    b.set_margin_top(28);
    b.set_margin_bottom(28);
    b.set_margin_start(24);
    b.set_margin_end(24);
    b.append(&adw::Spinner::builder().width_request(32).height_request(32).halign(gtk::Align::Center).build());
    b.append(&l);
    let d = adw::Dialog::builder().can_close(false).content_width(320).child(&b).build();
    d.present(Some(win.widget()));
    (d, l)
}

fn export(win: &Window) {
    let pw = password_row(t("Password"));
    let again = password_row(t("Password again"));
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let first = pw.clone();
    list.append(&pw);
    list.append(&again);
    let note = label("", &["caption", "dim-label"]);
    note.set_wrap(true);
    note.set_xalign(0.0);
    let b = vbox(10);
    b.append(&list);
    b.append(&note);
    let d = adw::AlertDialog::new(Some(t("Export the vault")), Some(t("The file can only be opened with this password. It isn't kept anywhere: if you forget it, the copy can't be read.")));
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Export"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_response_enabled("ok", false);
    d.set_close_response("cancel");
    let check = {
        let (pw, again, note, d) = (pw.clone(), again.clone(), note.clone(), d.clone());
        Rc::new(move || {
            let (a, b) = (pw.text(), again.text());
            let short = a.chars().count() < crate::media::vaultexport::PASSWORD_MIN;
            note.set_label(&if short { crate::i18n::f("At least {n} characters", &[("n", &crate::media::vaultexport::PASSWORD_MIN)]) } else if a != b { t("The two passwords differ").to_string() } else { String::new() });
            d.set_response_enabled("ok", !short && a == b);
        })
    };
    check();
    enter_goes_on(&d, &[&pw, &again]);
    for r in [&pw, &again] {
        let c = check.clone();
        r.connect_changed(move |_| c());
    }
    if let Ok(v) = crate::test_env("GALLERYCTRL_VAULT_PW") {
        pw.set_text(&v);
        again.set_text(&crate::test_env("GALLERYCTRL_VAULT_PW2").unwrap_or(v));
    }
    let w = win.clone();
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        let password = pw.text().to_string();
        lock::expect_return();
        let fd = gtk::FileDialog::builder().modal(true).initial_name(format!("galleryctrl-vault-{}.gcvault", crate::ui::util::today_iso())).build();
        let w2 = w.clone();
        let go = move |dest: std::path::PathBuf| {
            let (bd, bl) = busy(&w2, t("Exporting the vault…"));
            let (tx, rx) = async_channel::unbounded::<(usize, usize)>();
            rt::spawn_local(async move {
                while let Ok((done, total)) = rx.recv().await {
                    bl.set_label(&crate::i18n::f("Exporting the vault… {done} of {total}", &[("done", &(done + 1)), ("total", &total)]));
                }
            });
            let w3 = w2.clone();
            rt::spawn_local(async move {
                let r = rt::thread(move || vault::export_to(&dest, &password, &|a, b| { let _ = tx.try_send((a, b)); })).await;
                bd.force_close();
                match r {
                    Ok(x) => {
                        let done = crate::i18n::plural(x.items as i64, "Vault exported: {n} item", "Vault exported: {n} items", &[]);
                        let missing = x.missing.len() + x.unnamed;
                        if missing == 0 {
                            w3.toast(&done);
                            return;
                        }
                        let mut text = crate::i18n::plural(missing as i64, "{n} item can't be read, so it isn't in the file.", "{n} items can't be read, so they aren't in the file.", &[]);
                        for n in x.missing.iter().take(10) {
                            text.push_str(&format!("\n{n}"));
                        }
                        let d = adw::AlertDialog::new(Some(&done), Some(&text));
                        d.add_responses(&[("ok", t("OK"))]);
                        d.present(Some(w3.widget()));
                    }
                    Err(vault::ExportError::Shut) => w3.toast(t("The vault can't be opened now")),
                    Err(vault::ExportError::Io) => w3.toast(t("Couldn't write the export file")),
                }
            });
        };
        if let Ok(p) = crate::test_env("GALLERYCTRL_VAULT_OUT") {
            go(std::path::PathBuf::from(p));
            return;
        }
        fd.save(Some(w.widget()), gtk::gio::Cancellable::NONE, move |res| {
            if let Some(p) = res.ok().and_then(|f| f.path()) {
                go(p);
            }
        });
    });
    auto_respond(&d);
    d.present(Some(win.widget()));
    first.grab_focus();
}

fn import_password(win: &Window, file: std::path::PathBuf) {
    let pw = password_row(t("Password"));
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let first = pw.clone();
    list.append(&pw);
    let d = adw::AlertDialog::new(Some(t("Bring in a vault export")), Some(t("Enter the password this export was made with.")));
    d.set_extra_child(Some(&list));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Bring in"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_close_response("cancel");
    enter_goes_on(&d, &[&pw]);
    if let Ok(v) = crate::test_env("GALLERYCTRL_VAULT_PW") {
        pw.set_text(&v);
    }
    let w = win.clone();
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        use crate::media::vaultexport::ImportError;
        let (password, file, w2) = (pw.text().to_string(), file.clone(), w.clone());
        let (bd, bl) = busy(&w, t("Bringing in the vault export…"));
        let (tx, rx) = async_channel::unbounded::<usize>();
        rt::spawn_local(async move {
            while let Ok(n) = rx.recv().await {
                bl.set_label(&crate::i18n::f("Bringing in the vault export… {n}", &[("n", &n)]));
            }
        });
        rt::spawn_local(async move {
            let f2 = file.clone();
            let r = rt::thread(move || vault::import_from(&f2, &password, &|n| { let _ = tx.try_send(n); })).await;
            bd.force_close();
            match r {
                Err(ImportError::WrongPassword) => {
                    w2.toast(t("Wrong password"));
                    import_password(&w2, file);
                }
                Err(ImportError::NotAnExport) => w2.toast(t("This isn't a GalleryCtrl vault export")),
                Err(ImportError::Shut) => w2.toast(t("The vault can't be opened now")),
                Err(ImportError::Io(_)) => w2.toast(t("Couldn't read the file")),
                Ok(r) => {
                    let mut msg = crate::i18n::plural(r.added as i64, "{n} item added to the vault", "{n} items added to the vault", &[]);
                    if r.already > 0 {
                        msg = format!("{msg} · {}", crate::i18n::f("{n} already there", &[("n", &r.already)]));
                    }
                    if r.damaged > 0 || !r.complete {
                        msg = format!("{msg}. {}", t("The file is damaged or incomplete: not everything could be brought in."));
                    }
                    w2.toast(&msg);
                }
            }
        });
    });
    auto_respond(&d);
    d.present(Some(win.widget()));
    first.grab_focus();
}
