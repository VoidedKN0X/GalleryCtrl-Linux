// SPDX-License-Identifier: GPL-3.0-only
//! The Photos tab (PhotosScreen): everything newest first, grouped by day, with "On this day" at
//! the top, search and the grid size.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use adw::prelude::*;
use gtk::glib;

use crate::data::settings;
use crate::events::{self, Event};
use crate::i18n::{plural, t};
use crate::media::library::{self, MediaItem};
use crate::media::onthisday::{self, Day};
use crate::media::thumbs;
use crate::rt;
use crate::ui::grid::{Grid, Mode};
use crate::ui::home::tab_title;
use crate::ui::widgets::*;
use crate::ui::window::Window;

pub fn view(win: &Window) -> gtk::Widget {
    let root = vbox(0);
    let w = win.clone();
    let search = square_button("system-search-symbolic", t("Search"), move || w.push(&crate::ui::albums::search_page(&w)));
    let size = square_button("view-grid-symbolic", t("Grid size"), || {
        settings::update(|s| s.columns = if s.columns >= 5 { 3 } else { s.columns + 1 });
        events::emit(Event::Settings);
    });
    root.append(&tab_title(t("Photos"), &[search.upcast(), size.upcast()]));
    let stack = gtk::Stack::new();
    stack.set_vexpand(true);
    let grid = Grid::new(win, Mode::Library);
    grid.connect_selection(|n| crate::ui::window::tab_bar_visible(n == 0));
    stack.add_named(&grid.root, Some("grid"));
    let none = message_view("image-x-generic-symbolic", t("No photos yet"), Some(t("Photos and videos you take or save show up here.")), None);
    // Its last line ends above the floating tab bar, also when it has to scroll.
    none.set_margin_bottom(108);
    stack.add_named(&scrolls(&none), Some("empty"));
    let spinner = adw::Spinner::builder().width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
    stack.add_named(&spinner, Some("loading"));
    root.append(&stack);
    let grid = Rc::new(grid);
    let memories: Rc<RefCell<Option<(Day, Vec<(MediaItem, Day)>)>>> = Rc::new(RefCell::new(None));
    let refresh = {
        let (grid, stack, w, mem) = (grid.clone(), stack.clone(), win.clone(), memories.clone());
        Rc::new(move || {
            let items = library::visible();
            if items.is_empty() {
                stack.set_visible_child_name(if library::loading() { "loading" } else { "empty" });
                return;
            }
            stack.set_visible_child_name("grid");
            let s = settings::load();
            let headers: Vec<gtk::Widget> = match mem.borrow().as_ref() {
                Some((_, m)) if s.on_this_day && !m.is_empty() => vec![memories_row(&w, m)],
                _ => vec![],
            };
            grid.show(items.to_vec(), true, headers, 108);
        })
    };
    // On this day is worked out off the main thread, again when the library or the date changes.
    let recompute = {
        let (mem, refresh) = (memories.clone(), refresh.clone());
        Rc::new(move || {
            if !settings::load().on_this_day {
                mem.replace(None);
                refresh();
                return;
            }
            let items = library::visible();
            let (mem, refresh) = (mem.clone(), refresh.clone());
            rt::spawn_local(async move {
                let today = onthisday::today();
                let m = rt::thread(move || onthisday::select(&items, today)).await;
                let changed = mem.borrow().as_ref().map(|(d, old)| *d != today || old.iter().map(|x| x.0.id).ne(m.iter().map(|x| x.0.id))).unwrap_or(true);
                mem.replace(Some((today, m)));
                if changed {
                    refresh();
                }
            });
        })
    };
    refresh();
    recompute();
    // For checking on a device: GALLERYCTRL_SELECT=3 selects the first photos once the library is
    // in, GALLERYCTRL_ACTION=vault|delete|favourite|more then uses the selection bar.
    if let Ok(n) = crate::test_env("GALLERYCTRL_SELECT").map(|v| v.parse::<usize>().unwrap_or(1)) {
        let (g, w) = (grid.clone(), win.clone());
        glib::timeout_add_local_once(std::time::Duration::from_millis(2500), move || {
            g.select_first(n);
            let items = g.selected();
            let done: Rc<dyn Fn()> = { let g = g.clone(); Rc::new(move || g.select_first(0)) };
            match crate::test_env("GALLERYCTRL_ACTION").as_deref() {
                Ok("vault") => crate::ui::actions::move_to_vault(&w, items),
                Ok("delete") => crate::ui::actions::delete(&w, items, done),
                Ok("favourite") => crate::ui::actions::toggle_favourite(&items),
                Ok("more") => crate::ui::actions::more_sheet(&w, items, done),
                _ => {}
            }
        });
    }
    let (r, rc) = (refresh.clone(), recompute.clone());
    events::on(Event::Library, &root, move || {
        r();
        rc();
    });
    let rc = recompute.clone();
    events::on(Event::Settings, &root, move || rc());
    // Coming back the next morning shows the new day.
    let rc = recompute.clone();
    let mem = memories.clone();
    win.widget().connect_is_active_notify(move |w| {
        if w.is_active() && mem.borrow().as_ref().is_some_and(|(d, _)| *d != onthisday::today()) {
            rc();
        }
    });
    root.upcast()
}

/// The "On this day" row at the top of Photos: up to 20 memories, and See all for the rest.
fn memories_row(win: &Window, memories: &[(MediaItem, Day)]) -> gtk::Widget {
    let today = onthisday::today();
    let shown: Vec<(MediaItem, Day)> = memories.iter().take(20).cloned().collect();
    let items: Vec<MediaItem> = shown.iter().map(|x| x.0.clone()).collect();
    let col = vbox(8);
    col.set_margin_top(8);
    col.set_margin_bottom(8);
    let head = hbox(8);
    head.set_margin_start(16);
    head.set_margin_end(12);
    let l = ctrl_label(t("ON THIS DAY"));
    l.set_hexpand(true);
    head.append(&l);
    let w = win.clone();
    let see = gtk::Button::builder().label(t("SEE ALL")).css_classes(["flat", "accent-text", "ctrl-label"]).build();
    see.connect_clicked(move |_| w.push(&crate::ui::albums::on_this_day_page(&w)));
    head.append(&see);
    col.append(&head);
    let row = hbox(8);
    row.set_margin_start(16);
    row.set_margin_end(16);
    for (k, (item, day)) in shown.iter().enumerate() {
        let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).width_request(132).height_request(176).build();
        let o = gtk::Overlay::new();
        o.add_css_class("memory-card");
        o.set_overflow(gtk::Overflow::Hidden);
        o.set_child(Some(&pic));
        let years = onthisday::years_ago(*day, today) as i64;
        let label = gtk::Label::builder().label(plural(years, "{n} YEAR AGO", "{n} YEARS AGO", &[])).css_classes(["memory-label"]).halign(gtk::Align::Start).valign(gtk::Align::End).margin_start(10).margin_bottom(10).build();
        o.add_overlay(&label);
        let p2 = pic.clone();
        thumbs::request(item, 256, Arc::new(AtomicBool::new(false)), move |t| p2.set_paintable(t.as_ref()));
        let click = gtk::GestureClick::new();
        let (w, items) = (win.clone(), items.clone());
        click.connect_released(move |_, _, _, _| crate::ui::viewer::open(&w, items.clone(), k, false));
        o.add_controller(click);
        row.append(&o);
    }
    let sc = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).child(&row).build();
    col.append(&sc);
    let _ = glib::markup_escape_text;
    col.upcast()
}
