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
    let grid = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).min_children_per_line(3).max_children_per_line(3).homogeneous(true).column_spacing(2).row_spacing(2).build();
    let stack = gtk::Stack::new();
    stack.set_vexpand(true);
    let inner = vbox(6);
    inner.append(&hint);
    inner.append(&grid);
    stack.add_named(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&inner).build(), Some("grid"));
    stack.add_named(&message_view("system-lock-screen-symbolic", t("The vault is empty"), Some(t("Select photos or videos and tap the lock to move them here. They're encrypted inside GalleryCtrl and removed from your library, so other apps can't see them.")), None), Some("empty"));
    stack.add_named(&adw::Spinner::builder().width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).build(), Some("loading"));
    col.append(&stack);
    let thumbs: Rc<RefCell<std::collections::HashMap<String, gtk::gdk::Texture>>> = Rc::new(RefCell::new(Default::default()));
    let build = {
        let (grid, stack, w, thumbs) = (grid.clone(), stack.clone(), win.clone(), thumbs.clone());
        Rc::new(move || {
            while let Some(c) = grid.first_child() {
                grid.remove(&c);
            }
            let entries = vault::entries();
            stack.set_visible_child_name(if entries.is_empty() { "empty" } else { "grid" });
            for e in entries {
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
                    let (e2, p2, th) = (e.clone(), pic.clone(), thumbs.clone());
                    rt::spawn_local(async move {
                        let id = e2.id.clone();
                        if let Some(t) = rt::thread(move || vault::thumbnail(&e2)).await {
                            p2.set_paintable(Some(&t));
                            th.borrow_mut().insert(id, t);
                        }
                    });
                }
                if std::env::var("GALLERYCTRL_VAULT_ITEM").ok().and_then(|v| v.parse::<usize>().ok()) == Some(grid.observe_children().n_items() as usize) {
                    unsafe { std::env::remove_var("GALLERYCTRL_VAULT_ITEM") };
                    let (w2, e2) = (w.clone(), e.clone());
                    glib::idle_add_local_once(move || viewer(&w2, e2));
                }
                let click = gtk::GestureClick::new();
                let (w2, e2) = (w.clone(), e.clone());
                click.connect_released(move |_, _, _, _| viewer(&w2, e2.clone()));
                frame.add_controller(click);
                grid.append(&frame);
            }
        })
    };
    if vault::entries().is_empty() && !vault::dir().join("index.bin").exists() {
        build();
    } else {
        stack.set_visible_child_name("loading");
        let b = build.clone();
        rt::spawn_local(async move {
            rt::thread(vault::load).await;
            b();
        });
    }
    let b = build.clone();
    events::on(Event::Vault, &col, move || b());
    let p = crate::ui::settings::sub_page(t("Vault"), "vault", &col);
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
            let r = rt::thread(move || (vault::image(&e2, 4096), if animated { vault::bytes(&e2) } else { None })).await;
            let Some(z) = zw.upgrade() else { return };
            if let Some(t) = r.0 {
                z.set_paintable(Some(&t));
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
            if ok {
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
                rt::thread(move || vault::remove(&e4)).await;
                w3.nav().pop();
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
    page.connect_hidden(move |_| {
        playing.set(false);
        if let Some(p) = player.borrow_mut().take() {
            p.stop();
        }
    });
    win.push(&page);
}
