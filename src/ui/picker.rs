// SPDX-License-Identifier: GPL-3.0-only
//! GalleryCtrl as a photo picker for other apps (PickerScreen): your library (hidden folders left
//! out, never the vault), filtered to what was asked for. Tap a photo to hand it over; when several
//! are allowed, tap to select and then Done. On Linux an app (or a script) asks with
//! `galleryctrl --pick [--multiple] [--type image/*]` and gets the chosen files' URIs, one per line.

use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;

use crate::events::{self, Event};
use crate::i18n::{plural, t};
use crate::media::library::{self, MediaItem};
use crate::media::mime::MimeFilter;
use crate::ui::grid::{Grid, Mode};
use crate::ui::widgets::*;
use crate::ui::window::Window;

pub fn page(win: &Window, filter: MimeFilter, multiple: bool, done: Rc<dyn Fn(Option<Vec<PathBuf>>)>) -> adw::NavigationPage {
    let title = match (filter.photos(), filter.videos(), multiple) {
        (true, false, false) => t("Choose a photo"),
        (true, false, true) => t("Choose photos"),
        (false, true, false) => t("Choose a video"),
        (false, true, true) => t("Choose videos"),
        (_, _, false) => t("Choose a photo or video"),
        _ => t("Choose photos and videos"),
    };
    let col = vbox(0);
    let top = hbox(14);
    top.set_margin_start(14);
    top.set_margin_end(12);
    top.set_margin_top(12);
    top.set_margin_bottom(12);
    let d = done.clone();
    top.append(&square_button("window-close-symbolic", t("Cancel"), move || d(None)));
    let titles = vbox(0);
    titles.set_hexpand(true);
    titles.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["back-title"]).build());
    let folder_label = gtk::Label::builder().label(t("All folders")).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["mono", "dim-label"]).build();
    titles.append(&folder_label);
    top.append(&titles);
    let album: Rc<std::cell::Cell<Option<i64>>> = Rc::new(std::cell::Cell::new(None));
    col.append(&top);
    let d = done.clone();
    let grid = Rc::new(Grid::new(win, Mode::Pick { multiple, on_pick: Rc::new(move |items: Vec<MediaItem>| d(Some(items.into_iter().map(|i| i.path).collect()))) }));
    grid.set_columns(4);
    let stack = gtk::Stack::new();
    stack.set_vexpand(true);
    stack.add_named(&grid.root, Some("grid"));
    stack.add_named(&scrolls(&message_view("image-x-generic-symbolic", t("Nothing here that this app can take"), None, None)), Some("none"));
    stack.add_named(&label(t("Adding up your library…"), &["dim-label"]), Some("loading"));
    col.append(&stack);
    if multiple {
        let bottom = hbox(8);
        bottom.set_margin_start(16);
        bottom.set_margin_end(16);
        bottom.set_margin_top(10);
        bottom.set_margin_bottom(10);
        let count = gtk::Label::builder().label(plural(0, "{n} selected", "{n} selected", &[])).xalign(0.0).hexpand(true).build();
        bottom.append(&count);
        let (d, g) = (done.clone(), grid.clone());
        let ok = pill_button(t("Done"), move || d(Some(g.selected().into_iter().map(|i| i.path).collect())));
        ok.set_sensitive(false);
        bottom.append(&ok);
        let (c2, o2) = (count.clone(), ok.clone());
        grid.connect_selection(move |n| {
            c2.set_label(&plural(n as i64, "{n} selected", "{n} selected", &[]));
            o2.set_sensitive(n > 0);
        });
        col.append(&bottom);
    }
    let refresh = {
        let (grid, stack, filter, album) = (grid.clone(), stack.clone(), filter.clone(), album.clone());
        Rc::new(move || {
            let all: Vec<MediaItem> = library::visible().iter().filter(|i| filter.accepts(i.mime)).cloned().collect();
            let shown: Vec<MediaItem> = match album.get() {
                Some(id) => all.into_iter().filter(|i| i.album_id == id).collect(),
                None => all,
            };
            stack.set_visible_child_name(if !shown.is_empty() { "grid" } else if library::loading() { "loading" } else { "none" });
            grid.show(shown, false, vec![], 24);
        })
    };
    let (w, f2, al, fl, r) = (win.clone(), filter.clone(), album.clone(), folder_label.clone(), refresh.clone());
    top.append(&square_button("folder-symbolic", t("Folder"), move || {
        let all: Vec<MediaItem> = library::visible().iter().filter(|i| f2.accepts(i.mime)).cloned().collect();
        let mut options: Vec<(i64, String)> = vec![(i64::MIN, t("All folders").to_string())];
        options.extend(library::albums(&all).into_iter().map(|a| (a.id, if a.name.is_empty() { "—".to_string() } else { a.name })));
        let names = options.clone();
        let (al, fl, r) = (al.clone(), fl.clone(), r.clone());
        choice_sheet(w.widget(), t("Folder"), options, Some(al.get().unwrap_or(i64::MIN)), move |id| {
            al.set(if id == i64::MIN { None } else { Some(id) });
            fl.set_label(&names.iter().find(|x| x.0 == id).map(|x| x.1.clone()).unwrap_or_default());
            r();
        });
    }));
    refresh();
    let r = refresh.clone();
    events::on(Event::Library, &col, move || r());
    adw::NavigationPage::builder().title(title).tag("picker").child(&col).can_pop(false).build()
}
