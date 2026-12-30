// SPDX-License-Identifier: GPL-3.0-only
//! The Albums tab and the pages it opens (Grids.kt, Storage.kt): collections (Favourites, Videos,
//! the Vault, Duplicates, On this day, Storage) and every folder, pinned ones first; one album;
//! search; the duplicate finder; and the storage page.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use adw::prelude::*;
use gtk::glib;

use crate::data::settings;
use crate::events::{self, Event};
use crate::i18n::{f, plural, t};
use crate::media::library::{self, Album, MediaItem};
use crate::media::{duplicates, onthisday, storage, thumbs, vault};
use crate::rt;
use crate::ui::grid::{thumb_tile, Grid, Mode};
use crate::ui::home::tab_title;
use crate::ui::settings::sub_page;
use crate::ui::util;
use crate::ui::widgets::*;
use crate::ui::window::Window;

fn collection_row(icon_name: &str, title: &str, count: Option<usize>, on: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::builder().css_classes(["flat", "collection-row"]).build();
    let h = hbox(16);
    h.append(&icon(icon_name, 20, &[]));
    h.append(&gtk::Label::builder().label(title).xalign(0.0).hexpand(true).build());
    if let Some(c) = count {
        h.append(&gtk::Label::builder().label(c.to_string()).css_classes(["mono", "dim-label"]).build());
    }
    b.set_child(Some(&h));
    b.connect_clicked(move |_| on());
    b
}

pub fn view(win: &Window) -> gtk::Widget {
    let root = vbox(0);
    root.append(&tab_title(t("Albums"), &[]));
    // The grid's Gutter - 6 on both sides; the cards add their 6, so covers line up 20 in.
    let col = vbox(0);
    col.set_margin_start(14);
    col.set_margin_end(14);
    col.set_margin_bottom(108);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&adw::Clamp::builder().maximum_size(900).child(&col).build()).build();
    root.append(&sc);
    let build = {
        let (w, col) = (win.clone(), col.clone());
        Rc::new(move || {
            clear(&col);
            let items = library::visible();
            let s = settings::load();
            let w2 = w.clone();
            col.append(&collection_row("emblem-favorite-symbolic", t("Favourites"), Some(items.iter().filter(|i| i.favorite).count()), move || w2.push(&album_page(&w2, Kind::Favourites))));
            let w2 = w.clone();
            col.append(&collection_row("camera-video-symbolic", t("Videos"), Some(items.iter().filter(|i| i.is_video()).count()), move || w2.push(&album_page(&w2, Kind::Videos))));
            let w2 = w.clone();
            col.append(&collection_row("system-lock-screen-symbolic", t("Vault"), (!vault::shut()).then(|| vault::entries().len()), move || crate::ui::vault_ui::open(&w2)));
            let w2 = w.clone();
            col.append(&collection_row("edit-copy-symbolic", t("Duplicates"), None, move || w2.push(&duplicates_page(&w2))));
            let w2 = w.clone();
            col.append(&collection_row("document-open-recent-symbolic", t("On this day"), None, move || w2.push(&on_this_day_page(&w2))));
            let w2 = w.clone();
            col.append(&collection_row("drive-harddisk-symbolic", t("Storage"), None, move || w2.push(&storage_page(&w2))));
            let l = ctrl_label(t("FOLDERS"));
            l.set_margin_start(6);
            l.set_margin_top(16);
            l.set_margin_bottom(8);
            let albums = library::pinned_first(library::albums(&items), &s.pinned_albums);
            // (No heading with nothing under it.)
            l.set_visible(!albums.is_empty());
            col.append(&l);
            let grid = gtk::Grid::builder().column_homogeneous(true).column_spacing(0).row_spacing(0).build();
            for (k, a) in albums.iter().enumerate() {
                grid.attach(&album_card(&w, a, s.pinned_albums.contains(&a.id)), (k % 2) as i32, (k / 2) as i32, 1, 1);
            }
            col.append(&grid);
        })
    };
    build();
    for e in [Event::Library, Event::Settings, Event::Vault] {
        let b = build.clone();
        events::on(e, &root, move || b());
    }
    root.upcast()
}

fn album_card(win: &Window, a: &Album, pinned: bool) -> gtk::Widget {
    let b = vbox(4);
    b.set_margin_start(6);
    b.set_margin_end(6);
    b.set_margin_bottom(12);
    let (tile, _) = thumb_tile(&a.cover, 256, false);
    tile.add_css_class("album-cover");
    let o = gtk::Overlay::new();
    o.set_child(Some(&tile));
    if pinned {
        let p = icon("view-pin-symbolic", 16, &["pin-badge"]);
        p.set_halign(gtk::Align::End);
        p.set_valign(gtk::Align::Start);
        p.set_margin_top(8);
        p.set_margin_end(8);
        p.set_tooltip_text(Some(t("Pinned")));
        o.add_overlay(&p);
    }
    b.append(&o);
    b.append(&gtk::Label::builder().label(if a.name.is_empty() { "—" } else { &a.name }).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build());
    b.append(&gtk::Label::builder().label(a.count.to_string()).xalign(0.0).css_classes(["mono", "dim-label"]).build());
    let click = gtk::GestureClick::new();
    let (w, id, name) = (win.clone(), a.id, a.name.clone());
    click.connect_released(move |_, _, _, _| w.push(&album_page(&w, Kind::Folder(id, name.clone()))));
    b.add_controller(click);
    let lp = gtk::GestureLongPress::new();
    let (w, a2) = (win.clone(), a.clone());
    lp.connect_pressed(move |g, _, _| {
        crate::haptic::haptic(crate::app_id(), crate::haptic::FIRM);
        g.set_state(gtk::EventSequenceState::Claimed);
        album_menu(&w, &a2, pinned);
    });
    b.add_controller(lp);
    b.update_property(&[gtk::accessible::Property::Label(&a.name)]);
    b.upcast()
}

/// Long-press on a folder: pin it to the top of Albums, or hide it.
fn album_menu(win: &Window, a: &Album, pinned: bool) {
    let (d, list) = crate::ui::actions::sheet(win, Some(if a.name.is_empty() { "—" } else { &a.name }));
    let id = a.id;
    crate::ui::actions::sheet_row(&d, &list, if pinned { t("Unpin") } else { t("Pin to the top") }, Some(if pinned { t("Put this folder back in the usual order") } else { t("Show this folder first in Albums") }), "view-pin-symbolic", move || {
        settings::update(|s| {
            s.pinned_albums.retain(|x| *x != id);
            if !pinned {
                s.pinned_albums.push(id);
            }
        });
        events::emit(Event::Settings);
    });
    crate::ui::actions::sheet_row(&d, &list, t("Hide folder"), Some(t("Leave it out of Photos, Albums, search, On this day and duplicates. Show it again in Settings.")), "view-conceal-symbolic", move || {
        settings::update(|s| {
            if !s.hidden_albums.contains(&id) {
                s.hidden_albums.push(id);
            }
            s.pinned_albums.retain(|x| *x != id);
        });
        events::emit(Event::Settings);
        library::refresh_favourites();
    });
}

#[derive(Clone)]
pub enum Kind {
    Folder(i64, String),
    Favourites,
    Videos,
}

/// One album, favourites or videos, with a slideshow of its photos.
pub fn album_page(win: &Window, kind: Kind) -> adw::NavigationPage {
    let title = match &kind {
        Kind::Folder(_, n) => n.clone(),
        Kind::Favourites => t("Favourites").to_string(),
        Kind::Videos => t("Videos").to_string(),
    };
    let grid = Rc::new(Grid::new(win, Mode::Library));
    let stack = gtk::Stack::new();
    stack.add_named(&grid.root, Some("grid"));
    stack.add_named(&scrolls(&message_view("folder-pictures-symbolic", t("Nothing here"), None, None)), Some("empty"));
    let tv = adw::ToolbarView::new();
    let hb = BackBar::new(&title, None);
    let list: Rc<RefCell<Vec<MediaItem>>> = Rc::new(RefCell::new(vec![]));
    let w = win.clone();
    let l2 = list.clone();
    let slide = square_button("x-office-presentation-symbolic", t("Slideshow"), move || {
        let photos: Vec<MediaItem> = l2.borrow().iter().filter(|i| !i.is_video()).cloned().collect();
        if !photos.is_empty() {
            crate::ui::viewer::open(&w, photos, 0, true);
        }
    });
    hb.pack_end(&slide);
    tv.add_top_bar(&hb.hb);
    tv.set_content(Some(&stack));
    let refresh = {
        let (grid, stack, kind, list, slide) = (grid.clone(), stack.clone(), kind.clone(), list.clone(), slide.clone());
        move || {
            let items = library::visible();
            let l: Vec<MediaItem> = items
                .iter()
                .filter(|i| match &kind {
                    Kind::Folder(id, _) => i.album_id == *id,
                    Kind::Favourites => i.favorite,
                    Kind::Videos => i.is_video(),
                })
                .cloned()
                .collect();
            slide.set_visible(l.iter().any(|i| !i.is_video()));
            stack.set_visible_child_name(if l.is_empty() { "empty" } else { "grid" });
            grid.show(l.clone(), !matches!(kind, Kind::Folder(..)), vec![], 24);
            list.replace(l);
        }
    };
    refresh();
    let r = refresh.clone();
    events::on(Event::Library, &stack, move || r());
    adw::NavigationPage::builder().title(&title).child(&tv).build()
}

/// On this day as a page: every memory for today, grouped by year, newest first.
pub fn on_this_day_page(win: &Window) -> adw::NavigationPage {
    let grid = Rc::new(Grid::new(win, Mode::Library));
    let stack = gtk::Stack::new();
    stack.add_named(&adw::Spinner::builder().width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).build(), Some("loading"));
    stack.add_named(&grid.root, Some("grid"));
    stack.add_named(&scrolls(&message_view("document-open-recent-symbolic", t("Nothing from this date yet"), Some(t("Photos and videos taken on this date in earlier years show up here.")), None)), Some("empty"));
    let refresh = {
        let (grid, stack) = (grid.clone(), stack.clone());
        move || {
            let items = library::visible();
            let (grid, stack) = (grid.clone(), stack.clone());
            rt::spawn_local(async move {
                let today = onthisday::today();
                let m = rt::thread(move || onthisday::select(&items, today)).await;
                if m.is_empty() {
                    stack.set_visible_child_name("empty");
                    return;
                }
                let mut sections: Vec<(String, Vec<MediaItem>)> = vec![];
                let mut last_year = None;
                for (item, day) in m {
                    if last_year != Some(day.0) {
                        let years = onthisday::years_ago(day, today) as i64;
                        sections.push((format!("{} · {}", util::date_long(day.0, day.1, day.2), plural(years, "{n} year ago", "{n} years ago", &[])), vec![]));
                        last_year = Some(day.0);
                    }
                    sections.last_mut().unwrap().1.push(item);
                }
                grid.show_sections(sections, 24);
                stack.set_visible_child_name("grid");
            });
        }
    };
    refresh();
    let r = refresh.clone();
    events::on(Event::Library, &stack, move || r());
    sub_page(t("On this day"), "onthisday", &stack)
}

/// Search by file name, folder or date ("june 2024", "12 november").
pub fn search_page(win: &Window) -> adw::NavigationPage {
    let col = vbox(8);
    let entry = gtk::SearchEntry::builder().placeholder_text(t("Name, folder or date")).margin_start(16).margin_end(16).margin_top(8).build();
    crate::ui::hint::fits(&entry);
    entry.update_property(&[gtk::accessible::Property::Label(t("Name, folder or date (e.g. \"june 2024\")"))]);
    col.append(&entry);
    let example = label(t("A date like \"june 2024\" works too."), &["dim-label", "caption"]);
    example.set_margin_start(20);
    example.set_margin_end(20);
    col.append(&example);
    let grid = Rc::new(Grid::new(win, Mode::Library));
    let stack = gtk::Stack::new();
    stack.set_vexpand(true);
    stack.add_named(&grid.root, Some("grid"));
    stack.add_named(&scrolls(&message_view("system-search-symbolic", t("Nothing found"), None, None)), Some("none"));
    col.append(&stack);
    let generation = Rc::new(std::cell::Cell::new(0u64));
    let run = {
        let (grid, stack, entry, generation) = (grid.clone(), stack.clone(), entry.clone(), generation.clone());
        Rc::new(move || {
            let q = entry.text().trim().to_lowercase();
            let n = generation.get() + 1;
            generation.set(n);
            if q.is_empty() {
                stack.set_visible_child_name("grid");
                grid.show(vec![], true, vec![], 24);
                return;
            }
            let items = library::visible();
            let (grid, stack, generation) = (grid.clone(), stack.clone(), generation.clone());
            // The whole library is matched off the main thread; the last results stay until then.
            let names: Vec<String> = (1..=12).map(|m| util::month(m, false).to_lowercase()).collect();
            rt::spawn_local(async move {
                let found = rt::thread(move || {
                    items
                        .iter()
                        .filter(|i| {
                            let (y, m, d) = util::day_of(i.date);
                            let date = format!("{d} {} {y}", names[(m - 1) as usize]);
                            i.name.to_lowercase().contains(&q) || i.album.to_lowercase().contains(&q) || date.contains(&q) || util::date_full(y, m, d).to_lowercase().contains(&q)
                        })
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .await;
                if generation.get() != n {
                    return;
                }
                stack.set_visible_child_name(if found.is_empty() { "none" } else { "grid" });
                grid.show(found, true, vec![], 24);
            });
        })
    };
    let r = run.clone();
    entry.connect_search_changed(move |_| r());
    let r = run.clone();
    events::on(Event::Library, &col, move || r());
    let p = sub_page(t("Search"), "search", &col);
    let e = entry.clone();
    p.connect_shown(move |_| {
        e.grab_focus();
    });
    p
}

/// Duplicate and near-identical photos, found on the phone. Keep the best one of each group.
pub fn duplicates_page(win: &Window) -> adw::NavigationPage {
    let col = vbox(8);
    let sc = scrolled(&col);
    let refresh = {
        let (col, w) = (col.clone(), win.clone());
        Rc::new(move || {
            clear(&col);
            let progress_box = vbox(10);
            progress_box.set_margin_start(16);
            progress_box.set_margin_end(16);
            progress_box.set_margin_top(16);
            progress_box.append(&label(t("Comparing your photos on the phone…"), &[]));
            let bar = gtk::ProgressBar::new();
            progress_box.append(&bar);
            col.append(&progress_box);
            let items = library::visible();
            let (tx, rx) = async_channel::unbounded::<f32>();
            let b2 = bar.clone();
            rt::spawn_local(async move {
                while let Ok(p) = rx.recv().await {
                    b2.set_fraction(p as f64);
                }
            });
            let (col, w) = (col.clone(), w.clone());
            rt::spawn_local(async move {
                let groups = rt::thread(move || duplicates::find(&items, &move |p| {
                    let _ = tx.try_send(p);
                }))
                .await;
                clear(&col);
                if groups.is_empty() {
                    col.append(&message_view("edit-copy-symbolic", t("No duplicates found"), None, None));
                    return;
                }
                for g in groups {
                    let head = hbox(8);
                    // (Large text: the button goes below, beside it the words broke.)
                    if gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() > 98304 * 5 / 4) {
                        head.set_orientation(gtk::Orientation::Vertical);
                        head.set_margin_bottom(8);
                    }
                    head.set_margin_start(16);
                    head.set_margin_end(16);
                    head.set_margin_top(14);
                    // Wraps next to the button ("3 photos similaires" + "Garder la meilleure" at a
                    // larger text size was wider than the phone).
                    let l = gtk::Label::builder().label(plural(g.len() as i64, "{n} similar photo", "{n} similar photos", &[])).xalign(0.0).hexpand(true).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["heading"]).build();
                    head.append(&l);
                    let (w2, rest) = (w.clone(), g[1..].to_vec());
                    head.append(&pill_button(t("Keep best"), move || crate::ui::actions::delete(&w2, rest.clone(), Rc::new(|| {}))));
                    col.append(&head);
                    let grid = gtk::Grid::builder().column_homogeneous(true).column_spacing(4).row_spacing(4).margin_start(16).margin_end(16).build();
                    for (k, item) in g.iter().enumerate() {
                        let (tile, _) = thumb_tile(item, 256, false);
                        tile.add_css_class("dup-tile");
                        let o = gtk::Overlay::new();
                        o.set_child(Some(&tile));
                        if k == 0 {
                            let best = gtk::Label::builder().label(t("BEST")).css_classes(["best-badge"]).halign(gtk::Align::Start).valign(gtk::Align::Start).build();
                            o.add_overlay(&best);
                        }
                        let click = gtk::GestureClick::new();
                        let (w3, list) = (w.clone(), g.clone());
                        click.connect_released(move |_, _, _, _| crate::ui::viewer::open(&w3, list.clone(), k, false));
                        o.add_controller(click);
                        grid.attach(&o, (k % 3) as i32, (k / 3) as i32, 1, 1);
                    }
                    col.append(&grid);
                }
            });
        })
    };
    refresh();
    // After deleting, the groups are worked out again (hashes are remembered, so it's quick).
    let r = refresh.clone();
    let last = Rc::new(std::cell::Cell::new(library::version()));
    events::on(Event::Library, &col, move || {
        if library::version() != last.get() {
            last.set(library::version());
            r();
        }
    });
    sub_page(t("Duplicates"), "duplicates", &sc)
}

fn stat_tile(label_text: &str, value: &str, sub: Option<&str>) -> gtk::Box {
    let b = vbox(4);
    b.add_css_class("stat-tile");
    b.set_hexpand(true);
    // StatTile: the label up to two lines, the value one, the sub line two, cut short rather than widening
    // the tile past half the screen.
    let end = gtk::pango::EllipsizeMode::End;
    b.append(&gtk::Label::builder().label(label_text.to_uppercase()).xalign(0.0).wrap(true).lines(2).ellipsize(end).css_classes(["ctrl-label"]).build());
    b.append(&gtk::Label::builder().label(value).xalign(0.0).ellipsize(end).css_classes(["stat-value"]).build());
    if let Some(s) = sub {
        b.append(&gtk::Label::builder().label(s).xalign(0.0).wrap(true).lines(2).ellipsize(end).css_classes(["mono", "dim-label"]).build());
    }
    b
}

/// At large text a name and its size don't fit side by side: the size stands under it.
fn large_text() -> bool {
    gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() > 98304 * 5 / 4)
}

fn bar_row(name: &str, value: &str, sub: &str, bytes: u64, total: u64) -> gtk::Box {
    let b = vbox(5);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_top(6);
    b.set_margin_bottom(6);
    let h = if large_text() { vbox(0) } else { hbox(8) };
    h.append(&gtk::Label::builder().label(name).xalign(0.0).hexpand(true).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).build());
    h.append(&gtk::Label::builder().label(sub).xalign(0.0).css_classes(["mono", "dim-label"]).build());
    h.append(&gtk::Label::builder().label(value).xalign(0.0).css_classes(["mono"]).build());
    b.append(&h);
    let lb = gtk::LevelBar::builder().min_value(0.0).max_value(1.0).value(if total > 0 { (bytes as f64 / total as f64).clamp(0.005, 1.0) } else { 0.0 }).css_classes(["share-bar"]).build();
    b.append(&lb);
    b
}

/// Albums > Storage: how much space the library takes, by photos and videos, folder and file
/// type, the largest files, and the free space left. Hidden folders count too.
pub fn storage_page(win: &Window) -> adw::NavigationPage {
    let col = vbox(0);
    col.set_margin_bottom(24);
    let sc = scrolled(&col);
    let build = {
        let (col, w) = (col.clone(), win.clone());
        Rc::new(move || {
            clear(&col);
            let items = library::items();
            if library::loading() && items.is_empty() {
                col.append(&label(t("Adding up your library…"), &["dim-label"]));
                return;
            }
            if items.is_empty() {
                col.append(&message_view("drive-harddisk-symbolic", t("No photos yet"), Some(t("Photos and videos you take or save show up here.")), None));
                return;
            }
            let s = storage::of(&items);
            let space = library::roots().first().and_then(|r| storage::space(r)).or_else(|| storage::space(&glib::home_dir()));
            let tiles = gtk::Grid::builder().column_homogeneous(true).column_spacing(10).row_spacing(10).margin_start(16).margin_end(16).margin_top(8).build();
            // (Large text: below each other, or the long words make the page wider than the screen.)
            let columns = if gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() > 98304 * 5 / 4) { 1 } else { 2 };
            let tile = |w: &gtk::Box, n: i32| tiles.attach(w, n % columns, n / columns, 1, 1);
            tile(&stat_tile(t("LIBRARY"), &util::size(s.total_bytes), Some(&plural(s.total_count as i64, "{n} item", "{n} items", &[]))), 0);
            tile(&match space {
                Some((free, total)) => stat_tile(t("FREE ON PHONE"), &util::size(free), Some(&f("of {x}", &[("x", &util::size(total))]))),
                None => stat_tile(t("FREE ON PHONE"), "—", None),
            }, 1);
            tile(&stat_tile(t("PHOTOS"), &util::size(s.photo_bytes), Some(&plural(s.photo_count as i64, "{n} item", "{n} items", &[]))), 2);
            tile(&stat_tile(t("VIDEOS"), &util::size(s.video_bytes), Some(&plural(s.video_count as i64, "{n} item", "{n} items", &[]))), 3);
            let v = vault::entries();
            let vb: u64 = v.iter().map(|e| e.size).sum();
            tile(&stat_tile(t("Vault").to_uppercase().as_str(), &util::size(vb), Some(&plural(v.len() as i64, "{n} item", "{n} items", &[]))), 4);
            let share = space.filter(|(free, total)| total > free).map(|(free, total)| (s.total_bytes as f64 * 100.0 / (total - free) as f64).clamp(0.0, 100.0));
            tile(&stat_tile(t("OF USED SPACE"), &share.map(|x| format!("{x:.0}%")).unwrap_or_else(|| "—".into()), Some(t("taken by the library"))), 5);
            col.append(&tiles);
            let section = |text: &str| {
                let l = ctrl_label(text);
                l.set_margin_start(16);
                l.set_margin_top(20);
                l.set_margin_bottom(6);
                l
            };
            col.append(&section(t("BY FOLDER")));
            for x in s.folders.iter().take(12) {
                col.append(&bar_row(if x.name.is_empty() { "—" } else { &x.name }, &util::size(x.bytes), &plural(x.count as i64, "{n} item", "{n} items", &[]), x.bytes, s.total_bytes));
            }
            col.append(&section(t("BY FILE TYPE")));
            for x in s.types.iter().take(12) {
                col.append(&bar_row(&x.name, &util::size(x.bytes), &plural(x.count as i64, "{n} item", "{n} items", &[]), x.bytes, s.total_bytes));
            }
            col.append(&section(t("LARGEST FILES")));
            for (k, item) in s.largest.iter().enumerate() {
                let row = gtk::Button::builder().css_classes(["flat", "largest-row"]).build();
                let h = hbox(12);
                let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).css_classes(["small-thumb"]).build();
                // (In a square of its own: a wide picture asks for more room, and the names didn't line up.)
                let square = gtk::Overlay::builder().child(&gtk::Box::builder().width_request(52).height_request(52).build()).valign(gtk::Align::Center).build();
                square.add_overlay(&pic);
                let p2 = pic.clone();
                thumbs::request(item, 128, Arc::new(AtomicBool::new(false)), move |t| p2.set_paintable(t.as_ref()));
                h.append(&square);
                let names = vbox(2);
                names.set_hexpand(true);
                names.append(&gtk::Label::builder().label(&item.name).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).build());
                names.append(&gtk::Label::builder().label(&item.album).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["mono", "dim-label"]).build());
                h.append(&names);
                let size = gtk::Label::builder().label(util::size(item.size)).xalign(0.0).css_classes(["mono"]).build();
                if large_text() { names.append(&size) } else { h.append(&size) }
                row.set_child(Some(&h));
                let (w2, list) = (w.clone(), s.largest.clone());
                row.connect_clicked(move |_| crate::ui::viewer::open(&w2, list.clone(), k, false));
                col.append(&row);
            }
            let note = label(t("Sizes come from the files in your library folders. Hidden folders are counted too. The vault is stored inside GalleryCtrl."), &["dim-label", "caption"]);
            note.set_margin_start(16);
            note.set_margin_end(16);
            note.set_margin_top(16);
            col.append(&note);
        })
    };
    build();
    for e in [Event::Library, Event::Vault] {
        let b = build.clone();
        events::on(e, &col, move || b());
    }
    sub_page(t("Storage"), "storage", &sc)
}
