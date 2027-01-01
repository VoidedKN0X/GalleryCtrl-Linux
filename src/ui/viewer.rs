// SPDX-License-Identifier: GPL-3.0-only
//! The full-screen viewer (Viewer.kt): swipe between photos and videos, pinch or double-tap to
//! zoom (big photos are decoded at screen size first, then sharper when zoomed), animated GIF and
//! WebP play, tap to hide the bars, slideshows, Info, and the actions of the bottom bar and the
//! More sheet. Favourites and deletions show at once.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use adw::prelude::*;
use gtk::glib;

use crate::data::settings;
use crate::events::{self, Event};
use crate::i18n::{f, t};
use crate::media::library::{self, MediaItem};
use crate::media::{decode, meta, mime, thumbs, video};
use crate::rt;
use crate::ui::pager::Pager;
use crate::ui::player::Player;
use crate::ui::util;
use crate::ui::widgets::*;
use crate::ui::window::Window;
use crate::ui::zoom::ZoomView;

struct Page {
    widget: gtk::Overlay,
    zoom: Option<ZoomView>,
    hires: Cell<bool>,
    playing: Rc<Cell<bool>>,
    player: RefCell<Option<Player>>,
}

struct Viewer {
    win: Window,
    items: RefCell<Vec<MediaItem>>,
    index: Cell<usize>,
    pager: Pager,
    pages: RefCell<HashMap<u64, Rc<Page>>>,
    chrome: Cell<bool>,
    top: gtk::Box,
    bottom: gtk::Box,
    title: gtk::Label,
    subtitle: gtk::Label,
    slide_button: gtk::Button,
    fav_button: gtk::Button,
    slideshow: Cell<bool>,
    stop_hint: gtk::Label,
    catcher: gtk::Box,
    /// The easter egg's "Enhance!" pill (EggOverlay).
    egg: gtk::Label,
    /// Opened from a file: the folder is read again instead of the library.
    folder: Option<PathBuf>,
    page: adw::NavigationPage,
}

/// The longest edge a photo is decoded at for the screen.
fn screen_edge(w: &Window) -> u32 {
    let s = w.widget().scale_factor().max(1) as u32;
    let (a, b) = (w.widget().width().max(360) as u32, w.widget().height().max(720) as u32);
    (a.max(b) * s).min(4096)
}

pub fn open(win: &Window, items: Vec<MediaItem>, start: usize, slideshow: bool) {
    open_full(win, items, start, slideshow, None);
}

/// Files another app opened with GalleryCtrl ("Open with"): the first one with its folder.
pub fn open_files(win: &Window, paths: Vec<PathBuf>) {
    let Some(first) = paths.into_iter().next() else { return };
    let w = win.clone();
    rt::spawn_local(async move {
        let f2 = first.clone();
        let (readable, items) = rt::thread(move || {
            let readable = std::fs::File::open(&f2).is_ok() && f2.is_file();
            let dir = f2.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            (readable, if readable { library::folder_items(&dir) } else { vec![] })
        })
        .await;
        let start = items.iter().position(|i| i.path == first);
        match (readable, start) {
            (true, Some(s)) => open_full(&w, items, s, false, first.parent().map(|p| p.to_path_buf())),
            _ => {
                let w2 = w.clone();
                let m = message_view("image-missing-symbolic", t("Can't open this file"), Some(t("The app that sent it didn't give GalleryCtrl access, or the file is gone.")), Some((t("Close"), Box::new(move || {
                    w2.nav().pop();
                }))));
                w.push(&crate::ui::settings::sub_page(&first.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), "external", &m));
            }
        }
    });
}

fn open_full(win: &Window, items: Vec<MediaItem>, start: usize, slideshow: bool, folder: Option<PathBuf>) {
    if items.is_empty() {
        return;
    }
    let pager = Pager::new();
    let overlay = gtk::Overlay::new();
    overlay.add_css_class("viewer");
    overlay.set_child(Some(&pager));
    // Top bar: back, date and folder, slideshow, more.
    let top = hbox(8);
    top.add_css_class("viewer-bar");
    top.set_valign(gtk::Align::Start);
    let back = gtk::Button::builder().icon_name("go-previous-symbolic").css_classes(["square-button", "on-dark"]).tooltip_text(t("Back")).valign(gtk::Align::Center).build();
    top.append(&back);
    let titles = vbox(0);
    titles.set_hexpand(true);
    titles.set_valign(gtk::Align::Center);
    let title = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["viewer-title"]).build();
    let subtitle = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["viewer-sub", "mono"]).build();
    titles.append(&title);
    titles.append(&subtitle);
    top.append(&titles);
    let slide_button = gtk::Button::builder().icon_name("x-office-presentation-symbolic").css_classes(["square-button", "on-dark"]).tooltip_text(t("Slideshow")).valign(gtk::Align::Center).build();
    top.append(&slide_button);
    let more = gtk::Button::builder().icon_name("view-more-symbolic").css_classes(["square-button", "on-dark"]).tooltip_text(t("More")).valign(gtk::Align::Center).build();
    top.append(&more);
    overlay.add_overlay(&top);
    // As high as the date and folder need at the width there is (an overlay asks for the height of one long line).
    overlay.connect_get_child_position({
        let top = top.downgrade();
        move |ov, w| {
            let top = top.upgrade().filter(|t| t.upcast_ref::<gtk::Widget>() == w)?;
            let wide = ov.width().max(top.measure(gtk::Orientation::Horizontal, -1).0);
            Some(gtk::gdk::Rectangle::new(0, 0, wide, top.measure(gtk::Orientation::Vertical, wide).1))
        }
    });
    // Bottom bar: share, favourite, edit, info, delete.
    let bottom = hbox(0);
    bottom.add_css_class("viewer-bar");
    bottom.set_valign(gtk::Align::End);
    bottom.set_homogeneous(true);
    let mk = |icon_name: &str, tip: &str| {
        let b = gtk::Button::builder().icon_name(icon_name).css_classes(["square-button", "on-dark"]).tooltip_text(tip).halign(gtk::Align::Center).build();
        bottom.append(&b);
        b
    };
    let share = mk("send-to-symbolic", t("Share"));
    let fav_button = mk("emblem-favorite-symbolic", t("Favourite"));
    let edit = mk("document-edit-symbolic", t("Edit"));
    let info = mk("help-about-symbolic", t("Info"));
    let delete = mk("user-trash-symbolic", t("Delete"));
    overlay.add_overlay(&bottom);
    let stop_hint = gtk::Label::builder().label(t("TAP TO STOP")).css_classes(["ctrl-label", "on-dark"]).valign(gtk::Align::End).margin_bottom(24).visible(false).build();
    overlay.add_overlay(&stop_hint);
    let catcher = gtk::Box::builder().hexpand(true).vexpand(true).visible(false).build();
    overlay.add_overlay(&catcher);
    let egg = gtk::Label::builder().label(t("Enhance! 🔍 …no, that's really all of it")).css_classes(["egg-pill"]).halign(gtk::Align::Center).valign(gtk::Align::Start).wrap(true).justify(gtk::Justification::Center).can_target(false).visible(false).build();
    overlay.add_overlay(&egg);

    let page = adw::NavigationPage::builder().title(t("Photos")).child(&overlay).build();
    let v = Rc::new(Viewer {
        win: win.clone(),
        items: RefCell::new(items),
        index: Cell::new(start),
        pager: pager.clone(),
        pages: RefCell::new(HashMap::new()),
        chrome: Cell::new(true),
        top,
        bottom,
        title,
        subtitle,
        slide_button: slide_button.clone(),
        fav_button: fav_button.clone(),
        slideshow: Cell::new(false),
        stop_hint,
        catcher: catcher.clone(),
        egg: egg.clone(),
        folder,
        page: page.clone(),
    });
    let w = win.clone();
    back.connect_clicked(move |_| {
        w.nav().pop();
    });
    let vw = Rc::downgrade(&v);
    pager.connect_turn(move |dir| {
        if let Some(v) = vw.upgrade() {
            let n = v.items.borrow().len();
            if n == 0 {
                return;
            }
            let i = (v.index.get() as i64 + dir as i64).clamp(0, n as i64 - 1) as usize;
            v.index.set(i);
            v.show();
        }
    });
    let cur = {
        let vw = Rc::downgrade(&v);
        move || vw.upgrade().and_then(|v| v.current().map(|i| (v.clone(), i)))
    };
    let c = cur.clone();
    share.connect_clicked(move |_| {
        if let Some((v, i)) = c() {
            crate::ui::actions::share(&v.win, &[i]);
        }
    });
    let c = cur.clone();
    fav_button.connect_clicked(move |_| {
        if let Some((v, i)) = c() {
            crate::ui::actions::toggle_favourite(std::slice::from_ref(&i));
            if v.folder.is_some() {
                v.refresh();
            }
        }
    });
    let c = cur.clone();
    edit.connect_clicked(move |_| {
        if let Some((v, i)) = c() {
            crate::ui::actions::edit(&v.win, &i.path);
        }
    });
    let c = cur.clone();
    info.connect_clicked(move |_| {
        if let Some((v, i)) = c() {
            info_sheet(&v.win, &i);
        }
    });
    let c = cur.clone();
    delete.connect_clicked(move |_| {
        if let Some((v, i)) = c() {
            let vw = Rc::downgrade(&v);
            crate::ui::actions::delete(&v.win, vec![i], Rc::new(move || {
                if let Some(v) = vw.upgrade() {
                    v.refresh();
                }
            }));
        }
    });
    let c = cur.clone();
    more.connect_clicked(move |_| {
        if let Some((v, i)) = c() {
            v.more(i);
        }
    });
    let vw = Rc::downgrade(&v);
    slide_button.connect_clicked(move |_| {
        if let Some(v) = vw.upgrade() {
            v.start_slideshow();
        }
    });
    let click = gtk::GestureClick::new();
    let vw = Rc::downgrade(&v);
    click.connect_released(move |_, _, _, _| {
        if let Some(v) = vw.upgrade() {
            v.stop_slideshow();
        }
    });
    catcher.add_controller(click);
    let vw = Rc::downgrade(&v);
    events::on(Event::Library, &overlay, move || {
        if let Some(v) = vw.upgrade() {
            v.refresh();
        }
    });
    // Leaving the viewer stops its videos and animations.
    let vw = Rc::downgrade(&v);
    let stop = move || {
        if let Some(v) = vw.upgrade() {
            for p in v.pages.borrow().values() {
                p.playing.set(false);
                if let Some(pl) = p.player.borrow_mut().take() {
                    pl.stop();
                }
            }
            v.pages.borrow_mut().clear();
        }
    };
    let vw = Rc::downgrade(&v);
    let again = move || {
        if let Some(v) = vw.upgrade() {
            if v.pages.borrow().is_empty() {
                v.show();
            }
        }
    };
    page.connect_hidden(move |_| stop());
    page.connect_shown(move |_| again());
    // Behind the lock or another app they pause, and go on from there after that.
    let (vw, vw2, played) = (Rc::downgrade(&v), Rc::downgrade(&v), Rc::new(Cell::new(false)));
    let played2 = played.clone();
    crate::ui::covered::watch(
        &page,
        move || {
            let Some(v) = vw.upgrade() else { return };
            for p in v.pages.borrow().values() {
                if p.playing.replace(false) {
                    played.set(true);
                }
                if let Some(pl) = p.player.borrow().as_ref().filter(|pl| pl.playing()) {
                    played.set(true);
                    pl.set_active(false);
                }
            }
        },
        move || {
            if let Some(v) = vw2.upgrade().filter(|_| played2.take()) {
                v.show();
            }
        },
    );
    // Keyboard: arrows page, Escape goes back.
    let keys = gtk::EventControllerKey::new();
    let vw = Rc::downgrade(&v);
    keys.connect_key_pressed(move |_, k, _, _| {
        let Some(v) = vw.upgrade() else { return glib::Propagation::Proceed };
        match k {
            gtk::gdk::Key::Left => v.pager.settle(if v.index.get() > 0 { -1 } else { 0 }),
            gtk::gdk::Key::Right => v.pager.settle(if v.index.get() + 1 < v.items.borrow().len() { 1 } else { 0 }),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    overlay.add_controller(keys);
    // Keep the viewer alive as long as its page; the viewer holds the page too, so that cycle is
    // broken once the page is closed (release.rs), or every photo opened stayed in memory.
    unsafe { page.set_data("viewer", v.clone()) };
    let pw = page.downgrade();
    crate::ui::release::on_close(&page, move || {
        if let Some(p) = pw.upgrade() {
            let _ = unsafe { p.steal_data::<Rc<Viewer>>("viewer") };
        }
    });
    win.push(&page);
    v.show();
    if slideshow {
        v.start_slideshow();
    }
}

impl Viewer {
    /// Easter egg: "Enhance!" pops up at the top in a soft accent pill and fades away (EggOverlay).
    fn show_egg(&self) {
        let egg = self.egg.clone();
        egg.remove_css_class("pop");
        egg.set_visible(true);
        crate::app::haptic(crate::haptic::FIRM);
        glib::idle_add_local_once({
            let egg = egg.clone();
            move || egg.add_css_class("pop")
        });
        let id = egg.widget_name().to_string().parse::<u32>().unwrap_or(0) + 1;
        egg.set_widget_name(&id.to_string());
        glib::timeout_add_local_once(std::time::Duration::from_millis(2800), move || {
            // Only the latest pop hides it.
            if egg.widget_name() == id.to_string() {
                egg.set_visible(false);
                egg.remove_css_class("pop");
            }
        });
    }

    fn current(&self) -> Option<MediaItem> {
        self.items.borrow().get(self.index.get()).cloned()
    }

    /// The list again after a change (favourite, delete, move), keeping the place.
    fn refresh(self: &Rc<Self>) {
        let cur = self.current().map(|i| i.id);
        let fresh: Vec<MediaItem> = match &self.folder {
            Some(d) => library::folder_items(d),
            None => {
                let live = library::items();
                if library::loading() && live.is_empty() {
                    return;
                }
                let by: HashMap<u64, &MediaItem> = live.iter().map(|i| (i.id, i)).collect();
                self.items.borrow().iter().filter_map(|i| by.get(&i.id).map(|x| (*x).clone())).collect()
            }
        };
        if fresh.is_empty() {
            if self.win.nav().visible_page().as_ref() == Some(&self.page) {
                self.win.nav().pop();
            }
            return;
        }
        let old_index = self.index.get();
        let idx = cur.and_then(|id| fresh.iter().position(|i| i.id == id)).unwrap_or(old_index.min(fresh.len() - 1));
        let changed = *self.items.borrow() != fresh;
        *self.items.borrow_mut() = fresh;
        self.index.set(idx);
        if changed {
            // Pages of items that changed (a heart, a new name) are made again.
            let items = self.items.borrow().clone();
            self.pages.borrow_mut().retain(|id, _| items.iter().any(|i| i.id == *id));
            self.show();
        }
    }

    fn page_for(self: &Rc<Self>, item: &MediaItem) -> Rc<Page> {
        if let Some(p) = self.pages.borrow().get(&item.id) {
            return p.clone();
        }
        let o = gtk::Overlay::new();
        o.add_css_class("viewer-page");
        let page = if item.is_video() {
            let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).build();
            if let Some(t) = thumbs::cached(item, 256).or_else(|| thumbs::cached(item, 128)) {
                pic.set_paintable(Some(&t));
            } else {
                let p2 = pic.clone();
                thumbs::request(item, 512, Arc::new(AtomicBool::new(false)), move |t| p2.set_paintable(t.as_ref()));
            }
            o.set_child(Some(&pic));
            Rc::new(Page { widget: o, zoom: None, hires: Cell::new(false), playing: Rc::new(Cell::new(false)), player: RefCell::new(None) })
        } else {
            let z = ZoomView::new();
            if let Some(t) = thumbs::cached(item, 256).or_else(|| thumbs::cached(item, 128)) {
                z.set_paintable(Some(&t));
            }
            o.set_child(Some(&z));
            let vw = Rc::downgrade(self);
            z.connect_tap(move || {
                if let Some(v) = vw.upgrade() {
                    v.set_chrome(!v.chrome.get());
                }
            });
            let vw = Rc::downgrade(self);
            z.connect_egg(move || {
                if let Some(v) = vw.upgrade() {
                    v.show_egg();
                }
            });
            let page = Rc::new(Page { widget: o, zoom: Some(z.clone()), hires: Cell::new(false), playing: Rc::new(Cell::new(false)), player: RefCell::new(None) });
            // Decoded at screen size, then sharper once zoomed in.
            let edge = screen_edge(&self.win);
            let (ow, file) = (page.widget.downgrade(), item.path.clone());
            load_into(&z, item.path.clone(), edge, move || {
                if let Some(o) = ow.upgrade() {
                    o.add_overlay(&cant_show(crate::picsize::file_jpeg_xl(&file)));
                }
            });
            let (pw, path, vw) = (Rc::downgrade(&page), item.path.clone(), Rc::downgrade(self));
            z.connect_zoom(move |s| {
                let (Some(p), Some(v)) = (pw.upgrade(), vw.upgrade()) else { return };
                v.pager.set_locked(s > 1.0);
                if s > 1.5 && !p.hires.replace(true) {
                    if let Some(z) = &p.zoom {
                        load_into(z, path.clone(), (edge * 3).min(12_000), || ());
                    }
                }
            });
            page
        };
        self.pages.borrow_mut().insert(item.id, page.clone());
        page
    }

    fn show(self: &Rc<Self>) {
        let items = self.items.borrow().clone();
        let i = self.index.get().min(items.len().saturating_sub(1));
        let Some(item) = items.get(i).cloned() else { return };
        let prev = i.checked_sub(1).and_then(|k| items.get(k)).map(|x| self.page_for(x));
        let cur = self.page_for(&item);
        let next = items.get(i + 1).map(|x| self.page_for(x));
        // Pages further away go (their videos and animations stop).
        let keep: Vec<u64> = [i.checked_sub(1), Some(i), Some(i + 1)].iter().flatten().filter_map(|k| items.get(*k)).map(|x| x.id).collect();
        self.pages.borrow_mut().retain(|id, p| {
            let k = keep.contains(id);
            if !k {
                p.playing.set(false);
                if let Some(pl) = p.player.borrow_mut().take() {
                    pl.stop();
                }
            }
            k
        });
        for p in [&prev, &next].into_iter().flatten() {
            p.playing.set(false);
            if let Some(pl) = p.player.borrow().as_ref() {
                pl.set_active(false);
            }
            if let Some(z) = &p.zoom {
                if z.scale() > 1.0 {
                    z.reset();
                }
            }
        }
        self.pager.set_locked(cur.zoom.as_ref().is_some_and(|z| z.scale() > 1.0));
        self.pager.set_pages(prev.map(|p| p.widget.clone().upcast()), Some(cur.widget.clone().upcast()), next.map(|p| p.widget.clone().upcast()));
        // The current page plays.
        if item.is_video() {
            if cur.player.borrow().is_none() {
                let fps = video::info(&item.path).and_then(|i| i.fps);
                let pl = Player::new(video::Src::File(item.path.clone()), fps);
                pl.root.set_margin_top(64);
                pl.root.set_margin_bottom(68);
                cur.widget.set_child(Some(&pl.root));
                cur.player.replace(Some(pl));
            }
            if let Some(pl) = cur.player.borrow().as_ref() {
                pl.set_active(true);
            }
        } else if mime::might_animate(item.mime) && !cur.playing.get() {
            if let Some(z) = &cur.zoom {
                play_animation(z, item.path.clone(), cur.playing.clone());
            }
        }
        // Bars.
        self.title.set_label(&util::date_time(item.date, false));
        self.subtitle.set_label(&item.album);
        self.slide_button.set_visible(!item.is_video());
        if item.favorite {
            self.fav_button.set_icon_name("emblem-favorite-symbolic");
            self.fav_button.add_css_class("accent-icon");
        } else {
            self.fav_button.set_icon_name("galleryctrl-heart-symbolic");
            self.fav_button.remove_css_class("accent-icon");
        }
        self.page.set_title(&item.name);
        let _ = f;
    }

    fn set_chrome(&self, on: bool) {
        self.chrome.set(on);
        self.top.set_visible(on);
        self.bottom.set_visible(on);
    }

    fn start_slideshow(self: &Rc<Self>) {
        if self.slideshow.replace(true) {
            return;
        }
        self.set_chrome(false);
        self.stop_hint.set_visible(true);
        self.catcher.set_visible(true);
        let vw = Rc::downgrade(self);
        let secs = settings::load().slide_seconds as u64;
        glib::timeout_add_local(std::time::Duration::from_secs(secs), move || {
            let Some(v) = vw.upgrade() else { return glib::ControlFlow::Break };
            if !v.slideshow.get() {
                return glib::ControlFlow::Break;
            }
            // Paused while GalleryCtrl isn't on screen.
            if !v.win.widget().is_active() {
                return glib::ControlFlow::Continue;
            }
            let n = v.items.borrow().len();
            if n == 0 {
                return glib::ControlFlow::Break;
            }
            if v.index.get() + 1 < n {
                v.pager.settle(1);
            } else {
                v.index.set(0);
                v.show();
            }
            glib::ControlFlow::Continue
        });
    }

    fn stop_slideshow(&self) {
        self.slideshow.set(false);
        self.stop_hint.set_visible(false);
        self.catcher.set_visible(false);
        self.set_chrome(true);
    }

    fn more(self: &Rc<Self>, item: MediaItem) {
        let (d, list) = crate::ui::actions::sheet(&self.win, None);
        use crate::ui::actions::sheet_row;
        let w = self.win.clone();
        if !item.is_video() {
            let i = item.clone();
            let w2 = w.clone();
            sheet_row(&d, &list, t("Set as wallpaper"), None, "preferences-desktop-wallpaper-symbolic", move || crate::ui::actions::set_wallpaper(&w2, &i));
        }
        let nothing: Rc<dyn Fn()> = Rc::new(|| {});
        let (w2, i, n) = (w.clone(), item.clone(), nothing.clone());
        sheet_row(&d, &list, t("Move to…"), None, "document-send-symbolic", move || crate::ui::actions::pick_folder(&w2, true, vec![i.clone()], n.clone()));
        let (w2, i, n) = (w.clone(), item.clone(), nothing.clone());
        sheet_row(&d, &list, t("Copy to…"), None, "edit-copy-symbolic", move || crate::ui::actions::pick_folder(&w2, false, vec![i.clone()], n.clone()));
        let (w2, i, n) = (w.clone(), item.clone(), nothing.clone());
        sheet_row(&d, &list, t("Rename"), None, "text-editor-symbolic", move || crate::ui::actions::rename(&w2, i.clone(), n.clone()));
        let (w2, i) = (w.clone(), item.clone());
        sheet_row(&d, &list, t("Move to vault"), Some(t("Encrypted inside GalleryCtrl; removed from the library")), "system-lock-screen-symbolic", move || crate::ui::actions::move_to_vault(&w2, vec![i.clone()]));
    }
}

/// Said in place of a photo that doesn't open (taps go through it).
pub fn cant_show(jpeg_xl: bool) -> gtk::Label {
    let text = if jpeg_xl { t("JPEG XL pictures can't be shown") } else { t("This photo can't be shown: it's damaged, has too many pixels, or is of a kind this phone can't open. The file is kept.") };
    gtk::Label::builder().label(text).wrap(true).justify(gtk::Justification::Center).halign(gtk::Align::Center).valign(gtk::Align::Center).margin_start(32).margin_end(32).can_target(false).css_classes(["cant-show"]).build()
}

/// Decodes [path] at [edge] on a thread and shows it (keeping what's there until it's ready); [failed] when it can't.
fn load_into(z: &ZoomView, path: PathBuf, edge: u32, failed: impl FnOnce() + 'static) {
    let zw = z.downgrade();
    rt::spawn_local(async move {
        let t = rt::thread(move || decode::load(decode::Source::File(&path), edge).ok()).await;
        match (t, zw.upgrade()) {
            (Some(t), Some(z)) => z.set_paintable(Some(&t)),
            (None, _) => failed(),
            _ => {}
        }
    });
}

/// Plays an animated picture while [playing] stays true (only the page on screen).
pub fn play_animation(z: &ZoomView, path: PathBuf, playing: Rc<Cell<bool>>) {
    playing.set(true);
    run_animation(z, decode::animate(Some(path), None), playing);
}

pub fn run_animation(z: &ZoomView, rx: async_channel::Receiver<decode::Frame>, playing: Rc<Cell<bool>>) {
    let zw = z.downgrade();
    rt::spawn_local(async move {
        while let Ok(frame) = rx.recv().await {
            let Some(z) = zw.upgrade() else { break };
            if !playing.get() {
                break;
            }
            z.set_paintable(Some(&frame.texture));
            drop(z);
            glib::timeout_future(std::time::Duration::from_micros(frame.delay_us.clamp(10_000, 10_000_000) as u64)).await;
        }
    });
}

/// Details: name, date, size, length, folder, camera, lens, exposure and location (read only
/// here, from the file, and never kept or sent anywhere).
pub fn info_sheet(win: &Window, item: &MediaItem) {
    let (d, list) = crate::ui::actions::sheet(win, Some(t("Info")));
    let _ = d;
    let add = |k: &str, v: &str| {
        let b = vbox(2);
        b.set_margin_start(16);
        b.set_margin_end(16);
        b.set_margin_top(8);
        b.set_margin_bottom(8);
        b.append(&gtk::Label::builder().label(k.to_uppercase()).xalign(0.0).css_classes(["ctrl-label"]).build());
        b.append(&gtk::Label::builder().label(v).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).selectable(true).build());
        let r = gtk::ListBoxRow::builder().child(&b).activatable(false).build();
        list.append(&r);
    };
    add(t("Name"), &item.name);
    add(t("Date"), &util::date_time(item.date, true));
    add(t("Size"), &format!("{} × {} · {}", item.width, item.height, util::size(item.size)));
    if item.is_video() {
        add(t("Length"), &util::duration(item.duration_ms));
    }
    add(t("Folder"), &item.relative_path);
    if !item.is_video() {
        let path = item.path.clone();
        let list = list.clone();
        rt::spawn_local(async move {
            let ex = rt::thread(move || meta::read_exif(&path)).await;
            let Some(e) = ex else { return };
            let row = |k: &str, v: &str| {
                let b = vbox(2);
                b.set_margin_start(16);
                b.set_margin_end(16);
                b.set_margin_top(8);
                b.set_margin_bottom(8);
                b.append(&gtk::Label::builder().label(k.to_uppercase()).xalign(0.0).css_classes(["ctrl-label"]).build());
                b.append(&gtk::Label::builder().label(v).xalign(0.0).wrap(true).selectable(true).build());
                list.append(&gtk::ListBoxRow::builder().child(&b).activatable(false).build());
            };
            let camera = [e.make.clone(), e.model.clone()].into_iter().flatten().collect::<Vec<_>>().join(" ");
            if !camera.trim().is_empty() {
                row(t("Camera"), camera.trim());
            }
            if let Some(l) = &e.lens {
                row(t("Lens"), l);
            }
            let mut parts = vec![];
            if let Some(fnum) = e.f_number {
                parts.push(format!("ƒ/{}", trim_num(fnum)));
            }
            if let Some(x) = e.exposure {
                parts.push(if x < 1.0 && x > 0.0 { format!("1/{} s", (1.0 / x).round() as i64) } else { format!("{} s", trim_num(x)) });
            }
            if let Some(iso) = e.iso {
                parts.push(format!("ISO {iso}"));
            }
            if let Some(fl) = e.focal {
                parts.push(crate::ui::util::decimal(&format!("{fl:.1} mm")));
            }
            if !parts.is_empty() {
                row(t("Exposure"), &parts.join(" · "));
            }
            if let Some((la, lo)) = e.lat_lon {
                row(t("Location"), &format!("{la:.5}, {lo:.5}"));
            }
            crate::ui::actions::fit(&list);
        });
    }
}

fn trim_num(x: f64) -> String {
    let s = format!("{x:.1}");
    crate::ui::util::decimal(s.strip_suffix(".0").unwrap_or(&s))
}
