// SPDX-License-Identifier: GPL-3.0-only
//! The window (MainActivity.kt, AppRoot.kt): navigation, toasts, the app lock and the tabs.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::i18n::t;
use crate::data::lock;

/// Something to open once GalleryCtrl is unlocked.
#[derive(Clone)]
pub enum Pending {
    Tab(&'static str),
    /// Files another app opened with GalleryCtrl.
    Files(Vec<PathBuf>),
    /// The picker: what was asked for, whether several may be picked, and where the answer goes.
    Pick(Vec<String>, bool, Rc<dyn Fn(Option<Vec<PathBuf>>)>),
    /// A question that waited for the unlock.
    Do(Rc<dyn Fn()>),
}

#[derive(Clone)]
pub struct Window(Rc<Inner>);

struct Inner {
    win: adw::ApplicationWindow,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    pending: RefCell<Vec<Pending>>,
    select_tab: RefCell<Option<Rc<dyn Fn(&str)>>>,
}

thread_local! {
    static CURRENT: RefCell<Option<Window>> = const { RefCell::new(None) };
    static TAB_BAR: RefCell<Option<gtk::Widget>> = const { RefCell::new(None) };
}

pub fn set_tab_bar(b: &gtk::Widget) {
    TAB_BAR.with(|t| t.replace(Some(b.clone())));
}

/// The tab bar hides while photos are selected (the selection bar takes its place).
pub fn tab_bar_visible(on: bool) {
    TAB_BAR.with(|t| {
        if let Some(b) = t.borrow().as_ref() {
            b.set_opacity(if on { 1.0 } else { 0.0 });
            b.set_can_target(on);
        }
    });
}

impl Window {
    pub fn new(app: &adw::Application) -> Self {
        let nav = adw::NavigationView::new();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&nav));
        let win = adw::ApplicationWindow::builder().application(app).title("GalleryCtrl").default_width(400).default_height(800).width_request(360).height_request(120).build();
        crate::ui::calm::dialogs(&win);
        crate::ui::inview::pages(&win);
        crate::ui::touchtext::install(&win);
        crate::ui::cover::install(&win, &toasts);
        // Closed screens and dialogs are freed (release.rs).
        crate::ui::release::watch(&win, &nav);
        win.connect_close_request(|_| {
            lock::left_app();
            crate::ui::vault_ui::close();
            CURRENT.with(|c| c.replace(None));
            glib::Propagation::Proceed
        });
        win.connect_is_active_notify(|w| {
            let Some(me) = Window::current() else { return };
            if !w.is_active() {
                lock::left_app();
                crate::media::library::on_background();
            } else {
                crate::media::library::on_foreground();
                if lock::needs_unlock() {
                    me.show_lock();
                }
                crate::data::away::here();
            }
        });
        let this = Self(Rc::new(Inner { win, nav, toasts, pending: RefCell::new(vec![]), select_tab: RefCell::new(None) }));
        CURRENT.with(|c| c.replace(Some(this.clone())));
        this
    }

    pub fn current() -> Option<Window> {
        CURRENT.with(|c| c.borrow().clone())
    }
    pub fn present(&self) {
        // Locked before it's on the screen again, not once it is.
        if lock::enabled() && lock::needs_unlock() {
            self.show_lock();
        }
        self.0.win.present();
    }
    pub fn widget(&self) -> &adw::ApplicationWindow {
        &self.0.win
    }
    pub fn nav(&self) -> &adw::NavigationView {
        &self.0.nav
    }
    pub fn push(&self, p: &adw::NavigationPage) {
        self.0.nav.push(p);
    }
    /// Messages sit above the floating tab bar while the tabs show, not on it.
    fn lift_toasts(&self) {
        if self.0.nav.visible_page().and_then(|p| p.tag()).is_some_and(|t| t == "home") {
            self.0.toasts.add_css_class("above-bar");
        } else {
            self.0.toasts.remove_css_class("above-bar");
        }
    }
    pub fn toast(&self, t: &str) {
        // A long text wraps instead of being cut off at the edge of the message. A short one stays whole (the message would break its only word).
        let toast = adw::Toast::new("");
        // Fewer characters a line when the text is large, or the message is measured wider than the screen,
        // too low for its lines, and the first and last line are cut off.
        let chars = (30.0 * 98304.0 / gtk::Settings::default().map_or(98304, |s| s.gtk_xft_dpi()).max(98304) as f64) as i32;
        let label = gtk::Label::builder().label(t).wrap(t.chars().count() as i32 > chars).wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(chars).justify(gtk::Justification::Center).build();
        toast.set_custom_title(Some(&label));
        toast.set_timeout(4);
        self.lift_toasts();
        self.0.toasts.add_toast(toast);
    }
    pub fn set_select_tab(&self, f: Rc<dyn Fn(&str)>) {
        self.0.select_tab.replace(Some(f));
    }
    pub fn select_tab(&self, name: &str) {
        if let Some(h) = self.0.nav.find_page("home") {
            self.0.nav.pop_to_page(&h);
        }
        let f = self.0.select_tab.borrow().clone();
        if let Some(f) = f {
            f(name);
        }
    }

    /// [picker]: the window only picks for another app (no tabs).
    pub fn start(&self, picker: bool) {
        if lock::needs_unlock() {
            lock::lock();
        }
        crate::media::library::start();
        if picker {
            self.0.nav.replace(&[adw::NavigationPage::builder().title("GalleryCtrl").child(&gtk::Box::new(gtk::Orientation::Vertical, 0)).build()]);
            self.run_pending();
        } else {
            self.show_main();
        }
        if lock::enabled() && lock::is_locked() {
            self.show_lock();
        }
        // The vault's list is read in the background (the keyring may take a moment).
        if !lock::enabled() || !lock::is_locked() {
            self.load_vault();
        }
    }

    /// Then says what couldn't be read, once.
    fn load_vault(&self) {
        let me = self.clone();
        crate::saved::on_failure(move || {
            let now = me.widget().is_visible() && !(lock::enabled() && !lock::is_open());
            if now {
                me.toast(crate::i18n::t("This couldn't be saved. Is this phone's storage full?"));
            }
            now
        });
        let win = self.0.win.clone();
        crate::rt::spawn_local(async move {
            crate::rt::thread(crate::media::vault::load).await;
            crate::data::favourites::all();
            tell_unreadable(&win);
            crate::saved::later();
        });
    }

    pub fn show_main(&self) {
        self.0.select_tab.replace(None);
        self.0.nav.replace(&[crate::ui::home::page(self)]);
        self.run_pending();
    }

    pub fn show_lock(&self) {
        if crate::ui::cover::shown(&self.0.win) {
            return;
        }
        lock::lock();
        // What was read from photos is forgotten (AppContainer.onLocked), the vault closes.
        crate::ui::vault_ui::close();
        crate::media::thumbs::clear();
        crate::media::onthisday::clear();
        crate::media::duplicates::clear();
        // Nothing of the app shows while it's locked: open sheets and dialogs close, and pages
        // inside the vault go.
        let mut dialog = self.0.win.visible_dialog();
        while let Some(d) = dialog {
            d.force_close();
            dialog = self.0.win.visible_dialog();
        }
        for tag in ["vault-item", "vault", "vault-pin"] {
            while let Some(p) = self.0.nav.find_page(tag) {
                if let Some(prev) = self.0.nav.previous_page(&p) {
                    self.0.nav.pop_to_page(&prev);
                } else {
                    break;
                }
            }
        }
        crate::ui::lock::lock_screen(self);
    }

    /// After unlocking.
    pub fn unlocked(&self) {
        self.load_vault();
        self.run_pending();
    }

    /// Waits for [start].
    pub fn queue(&self, p: Pending) {
        self.0.pending.borrow_mut().push(p);
    }

    pub fn open(&self, p: Pending) {
        self.0.pending.borrow_mut().push(p);
        self.run_pending();
    }

    fn run_pending(&self) {
        if lock::enabled() && lock::is_locked() {
            return;
        }
        let list = std::mem::take(&mut *self.0.pending.borrow_mut());
        for p in list {
            match p {
                Pending::Tab(t) => self.select_tab(t),
                Pending::Do(f) => f(),
                Pending::Files(f) => crate::ui::viewer::open_files(self, f),
                Pending::Pick(types, multiple, done) => {
                    let filter = crate::media::mime::MimeFilter::new(&types);
                    self.push(&crate::ui::picker::page(self, filter, multiple, done));
                }
            }
        }
    }
}

/// Says once what of the app's own files couldn't be read.
pub fn tell_unreadable(win: &impl IsA<gtk::Widget>) {
    // Behind the app lock the note stays where it is: unlocking calls this again.
    if win.as_ref().downcast_ref::<adw::ApplicationWindow>().is_some_and(crate::ui::cover::shown) {
        return;
    }
    crate::ui::unreadable::tell(win, &[
        (crate::media::vault::dir().join("index.bin"), t("The vault's list: your photos and videos are still in the vault, but without their names.")),
        (crate::data::favourites::path(), t("Favourites: some may be missing.")),
        (crate::data::settings::path(), t("Settings: some are back to what they were at the start. Check them.")),
        (crate::data::lock::lost_file(), t("App lock: what it saved was damaged, so the lock is off now. Set a PIN again.")),
    ]);
}
