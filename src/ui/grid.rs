// SPDX-License-Identifier: GPL-3.0-only
//! The photo grid used everywhere (MediaGrid in Grids.kt): photos grouped by day (or by the
//! sections given, such as years for On this day), 2 to 6 per row. Tap opens the viewer;
//! long-press starts selecting and sliding over other photos selects everything in between (the
//! grid scrolls along near its edges); the bar at the bottom shares, favourites, moves to the vault,
//! deletes, and moves, copies or renames. A handle on the right jumps through long grids with a
//! month-and-year bubble (FastScroll.kt). In the picker, a tap hands the photo over.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::data::settings;
use crate::events::{self, Event};
use crate::i18n::{plural, t};
use crate::media::library::MediaItem;
use crate::media::thumbs;
use crate::ui::util;
use crate::ui::widgets::*;
use crate::ui::window::Window;

#[derive(Clone)]
enum Row {
    Custom(usize),
    Header(String),
    /// Start index into the grid's order, and how many.
    Cells(usize, usize),
    Spacer(i32),
}

pub enum Mode {
    Library,
    Pick { multiple: bool, on_pick: Rc<dyn Fn(Vec<MediaItem>)> },
}

#[derive(Default)]
pub struct Spec {
    /// Groups with their own headings; None: grouped by day ([by_day]) or one plain group.
    pub sections: Option<Vec<(String, Vec<MediaItem>)>>,
    pub items: Vec<MediaItem>,
    pub by_day: bool,
    pub headers: Vec<gtk::Widget>,
    pub columns: Option<u32>,
    /// Room at the end for the tab bar (or none).
    pub bottom: i32,
}

pub struct Grid {
    pub root: gtk::Overlay,
    inner: Rc<Inner>,
}

struct Inner {
    win: Window,
    mode: Mode,
    list: gtk::ListView,
    scroller: gtk::ScrolledWindow,
    store: gio::ListStore,
    rows: RefCell<Vec<Row>>,
    row_dates: RefCell<Vec<i64>>,
    order: RefCell<Rc<Vec<MediaItem>>>,
    headers: RefCell<Vec<gtk::Widget>>,
    columns: Cell<u32>,
    fixed_columns: Cell<Option<u32>>,
    spec: RefCell<Option<(Option<Vec<(String, Vec<MediaItem>)>>, bool, i32)>>,
    items: RefCell<Rc<Vec<MediaItem>>>,
    selected: RefCell<HashSet<u64>>,
    on_selection: RefCell<Vec<Box<dyn Fn(usize)>>>,
    bar: gtk::Box,
    bar_label: gtk::Button,
    drag_anchor: Cell<Option<usize>>,
    drag_adding: Cell<bool>,
    drag_base: RefCell<HashSet<u64>>,
    drag_point: Cell<Option<(f64, f64)>>,
    /// The edge auto-scroll timer runs (only during a drag-select).
    autoscroll: Cell<bool>,
    handle: gtk::Box,
    bubble: gtk::Label,
    track: gtk::Box,
    hide_handle: RefCell<Option<glib::SourceId>>,
    handle_drag: Cell<bool>,
}

/// The thumbnail size for a grid of [columns]: a tile is a third of a phone's width at three
/// columns, on a screen with three pixels to the point, and shows the shorter side of the picture.
/// Smaller thumbnails are stretched and look soft.
fn px_for(columns: u32) -> u32 {
    if columns >= 6 { 256 } else { 512 }
}

impl Grid {
    pub fn new(win: &Window, mode: Mode) -> Grid {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let sel = gtk::NoSelection::new(Some(store.clone()));
        let factory = gtk::SignalListItemFactory::new();
        let list = gtk::ListView::builder().model(&sel).factory(&factory).css_classes(["media-grid"]).build();
        let scroller = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&list).build();
        let root = gtk::Overlay::new();
        root.set_child(Some(&scroller));
        root.set_vexpand(true);

        // Selection bar (SelectionBar).
        let bar = hbox(4);
        bar.add_css_class("selection-bar");
        bar.set_valign(gtk::Align::End);
        bar.set_margin_start(12);
        bar.set_margin_end(12);
        bar.set_margin_bottom(12);
        bar.set_visible(false);
        let bar_label = gtk::Button::builder().css_classes(["flat", "selection-count"]).hexpand(true).build();
        bar.append(&bar_label);
        root.add_overlay(&bar);

        // Fast scroll: a track on the right edge with a handle, and the month bubble.
        let track = gtk::Box::builder().width_request(28).halign(gtk::Align::End).valign(gtk::Align::Fill).visible(false).build();
        let handle = gtk::Box::builder().css_classes(["fast-handle"]).width_request(8).height_request(48).halign(gtk::Align::End).valign(gtk::Align::Start).margin_end(4).build();
        track.append(&handle);
        let bubble = gtk::Label::builder().css_classes(["fast-bubble"]).halign(gtk::Align::End).valign(gtk::Align::Start).margin_end(36).visible(false).build();
        root.add_overlay(&track);
        root.add_overlay(&bubble);

        let inner = Rc::new(Inner {
            win: win.clone(),
            mode,
            list: list.clone(),
            scroller: scroller.clone(),
            store,
            rows: RefCell::new(vec![]),
            row_dates: RefCell::new(vec![]),
            order: RefCell::new(Rc::new(vec![])),
            headers: RefCell::new(vec![]),
            columns: Cell::new(settings::load().columns),
            fixed_columns: Cell::new(None),
            spec: RefCell::new(None),
            items: RefCell::new(Rc::new(vec![])),
            selected: RefCell::new(HashSet::new()),
            on_selection: RefCell::new(vec![]),
            bar,
            bar_label,
            drag_anchor: Cell::new(None),
            drag_adding: Cell::new(true),
            drag_base: RefCell::new(HashSet::new()),
            drag_point: Cell::new(None),
            autoscroll: Cell::new(false),
            handle,
            bubble,
            track,
            hide_handle: RefCell::new(None),
            handle_drag: Cell::new(false),
        });
        if matches!(inner.mode, Mode::Library) {
            build_bar(&inner);
        }
        {
            let me = Rc::downgrade(&inner);
            inner.bar_label.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.set_selection(HashSet::new());
                }
            });
        }
        factory.connect_setup(|_, li| {
            let li = li.downcast_ref::<gtk::ListItem>().unwrap();
            li.set_activatable(false);
            li.set_focusable(false);
            li.set_child(Some(&gtk::Box::new(gtk::Orientation::Vertical, 0)));
        });
        {
            let me = Rc::downgrade(&inner);
            factory.connect_bind(move |_, li| {
                let li = li.downcast_ref::<gtk::ListItem>().unwrap();
                let Some(me) = me.upgrade() else { return };
                let b = li.child().and_downcast::<gtk::Box>().unwrap();
                clear(&b);
                let Some(obj) = li.item().and_downcast::<glib::BoxedAnyObject>() else { return };
                let row = obj.borrow::<Row>().clone();
                let flags = me.build_row(&b, &row);
                unsafe { li.set_data("cancel", flags) };
            });
        }
        factory.connect_unbind(|_, li| {
            let li = li.downcast_ref::<gtk::ListItem>().unwrap();
            if let Some(flags) = unsafe { li.steal_data::<Vec<Arc<AtomicBool>>>("cancel") } {
                for f in flags {
                    f.store(true, Ordering::Relaxed);
                }
            }
            if let Some(b) = li.child().and_downcast::<gtk::Box>() {
                // Header widgets are moved, never destroyed.
                clear(&b);
            }
        });
        inner.drag_select();
        inner.fast_scroll();
        {
            let me = Rc::downgrade(&inner);
            events::on(Event::Settings, &root, move || {
                let Some(me) = me.upgrade() else { return };
                let c = settings::load().columns;
                if me.fixed_columns.get().is_none() && c != me.columns.get() {
                    me.columns.set(c);
                    me.rebuild();
                }
            });
        }
        // Back leaves the selection first (BackHandler).
        let keys = gtk::EventControllerKey::new();
        let me = Rc::downgrade(&inner);
        keys.connect_key_pressed(move |_, k, _, _| {
            if let Some(me) = me.upgrade() {
                if k == gtk::gdk::Key::Escape && !me.selected.borrow().is_empty() {
                    me.set_selection(HashSet::new());
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        root.add_controller(keys);
        Grid { root, inner }
    }

    pub fn set(&self, spec: Spec) {
        let i = &self.inner;
        i.fixed_columns.set(spec.columns);
        if let Some(c) = spec.columns {
            i.columns.set(c);
        }
        for h in i.headers.borrow().iter() {
            if let Some(p) = h.parent().and_downcast::<gtk::Box>() {
                p.remove(h);
            }
        }
        *i.headers.borrow_mut() = spec.headers;
        *i.order.borrow_mut() = Rc::new(vec![]);
        *i.spec.borrow_mut() = Some((spec.sections, spec.by_day, spec.bottom));
        *i.items.borrow_mut() = Rc::new(spec.items);
        // The place in the grid stays when the list changes (a favourite, a delete).
        let adj = i.scroller.vadjustment();
        let keep_at = adj.value();
        // Selected photos that are gone are dropped.
        i.rebuild();
        if keep_at > 0.0 {
            let a = adj.clone();
            glib::idle_add_local_once(move || a.set_value(keep_at.min((a.upper() - a.page_size()).max(0.0))));
        }
        let ids: HashSet<u64> = i.order.borrow().iter().map(|x| x.id).collect();
        let keep: HashSet<u64> = i.selected.borrow().iter().filter(|x| ids.contains(x)).copied().collect();
        if keep.len() != i.selected.borrow().len() {
            i.set_selection(keep);
        }
    }

    pub fn selected(&self) -> Vec<MediaItem> {
        self.inner.selected_items()
    }

    /// For checking on a device: selects the first [n] photos.
    pub fn select_first(&self, n: usize) {
        let ids = self.inner.order.borrow().iter().take(n).map(|i| i.id).collect();
        self.inner.set_selection(ids);
    }

    pub fn connect_selection(&self, f: impl Fn(usize) + 'static) {
        self.inner.on_selection.borrow_mut().push(Box::new(f));
    }

}

fn build_bar(me: &Rc<Inner>) {
    let w = Rc::downgrade(me);
    let act = move |f: fn(&Window, Vec<MediaItem>, Rc<dyn Fn()>)| {
        let w = w.clone();
        move || {
            let Some(me) = w.upgrade() else { return };
            let items = me.selected_items();
            if items.is_empty() {
                return;
            }
            let w2 = Rc::downgrade(&me);
            let done: Rc<dyn Fn()> = Rc::new(move || {
                if let Some(m) = w2.upgrade() {
                    m.set_selection(HashSet::new());
                }
            });
            f(&me.win, items, done);
        }
    };
    let b = hbox(4);
    b.set_halign(gtk::Align::Center);
    b.append(&square_button("send-to-symbolic", t("Share"), act(|w, i, _| crate::ui::actions::share(w, &i))));
    b.append(&square_button("emblem-favorite-symbolic", t("Favourite"), act(|_, i, _| crate::ui::actions::toggle_favourite(&i))));
    b.append(&square_button("system-lock-screen-symbolic", t("Move to vault"), act(|w, i, done| {
        crate::ui::actions::move_to_vault(w, i);
        done();
    })));
    b.append(&square_button("user-trash-symbolic", t("Delete"), act(|w, i, done| crate::ui::actions::delete(w, i, done))));
    b.append(&square_button("view-more-symbolic", t("More"), act(|w, i, done| crate::ui::actions::more_sheet(w, i, done))));
    me.bar.append(&b);
}

impl Inner {
    fn selected_items(&self) -> Vec<MediaItem> {
        let s = self.selected.borrow();
        self.order.borrow().iter().filter(|i| s.contains(&i.id)).cloned().collect()
    }

    fn set_selection(&self, s: HashSet<u64>) {
        let changed: HashSet<u64> = self.selected.borrow().symmetric_difference(&s).copied().collect();
        *self.selected.borrow_mut() = s;
        let n = self.selected.borrow().len();
        if matches!(self.mode, Mode::Library) {
            self.bar.set_visible(n > 0);
            self.bar_label.set_label(&plural(n as i64, "{n} selected", "{n} selected", &[]));
            // Large text: the words stand above the buttons when there is no room beside them.
            self.bar.set_orientation(gtk::Orientation::Horizontal);
            if n > 0 && self.bar.measure(gtk::Orientation::Horizontal, -1).0 > self.scroller.width() {
                self.bar.set_orientation(gtk::Orientation::Vertical);
            }
        }
        if !changed.is_empty() {
            self.redraw(&changed);
        }
        for f in self.on_selection.borrow().iter() {
            f(n);
        }
    }

    /// Fills the rows with these photos again. New objects: a list keeps the row of an object it already shows.
    fn redraw(&self, ids: &HashSet<u64>) {
        let (rows, order) = (self.rows.borrow().clone(), self.order.borrow().clone());
        let hit = |r: &Row| matches!(r, Row::Cells(start, len) if order[*start..start + len].iter().any(|i| ids.contains(&i.id)));
        let (Some(a), Some(b)) = (rows.iter().position(hit), rows.iter().rposition(hit)) else { return };
        let objs: Vec<glib::BoxedAnyObject> = rows[a..=b].iter().cloned().map(glib::BoxedAnyObject::new).collect();
        self.store.splice(a as u32, objs.len() as u32, &objs);
    }

    fn rebuild(&self) {
        let Some((sections, by_day, bottom)) = self.spec.borrow().clone() else { return };
        let cols = self.columns.get().max(1) as usize;
        let mut rows = vec![];
        let mut dates = vec![];
        for (k, _) in self.headers.borrow().iter().enumerate() {
            rows.push(Row::Custom(k));
            dates.push(i64::MAX);
        }
        let mut order: Vec<MediaItem> = vec![];
        let groups: Vec<(Option<String>, Vec<MediaItem>)> = match sections {
            Some(s) => s.into_iter().map(|(h, l)| (Some(h), l)).collect(),
            None => {
                let all = self.current_items();
                if by_day {
                    let mut g: Vec<(Option<String>, Vec<MediaItem>)> = vec![];
                    let mut last = None;
                    for i in all.iter() {
                        let d = util::day_of(i.date);
                        if last != Some(d) {
                            g.push((Some(util::day_label(d)), vec![]));
                            last = Some(d);
                        }
                        g.last_mut().unwrap().1.push(i.clone());
                    }
                    g
                } else {
                    vec![(None, all.to_vec())]
                }
            }
        };
        for (h, list) in groups {
            if list.is_empty() {
                continue;
            }
            if let Some(h) = h {
                rows.push(Row::Header(h));
                dates.push(list[0].date);
            }
            for chunk in list.chunks(cols) {
                rows.push(Row::Cells(order.len(), chunk.len()));
                dates.push(chunk[0].date);
                order.extend(chunk.iter().cloned());
            }
        }
        if bottom > 0 {
            rows.push(Row::Spacer(bottom));
            dates.push(i64::MIN);
        }
        *self.order.borrow_mut() = Rc::new(order);
        *self.rows.borrow_mut() = rows.clone();
        *self.row_dates.borrow_mut() = dates;
        let objs: Vec<glib::BoxedAnyObject> = rows.into_iter().map(glib::BoxedAnyObject::new).collect();
        self.store.splice(0, self.store.n_items(), &objs);
        let photos = self.order.borrow().len();
        self.track.set_visible(false);
        self.track.set_widget_name(if photos >= 120 { "on" } else { "" });
    }

    /// The plain list the grid was given (kept in the first section when there are no headings).
    fn current_items(&self) -> Rc<Vec<MediaItem>> {
        self.items.borrow().clone()
    }

    fn build_row(self: &Rc<Self>, b: &gtk::Box, row: &Row) -> Vec<Arc<AtomicBool>> {
        match row {
            Row::Custom(k) => {
                if let Some(w) = self.headers.borrow().get(*k) {
                    if let Some(p) = w.parent().and_downcast::<gtk::Box>() {
                        p.remove(w);
                    }
                    b.append(w);
                }
                vec![]
            }
            Row::Header(text) => {
                let l = gtk::Label::builder().label(text).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["day-heading"]).build();
                b.append(&l);
                vec![]
            }
            Row::Spacer(h) => {
                let s = gtk::Box::new(gtk::Orientation::Vertical, 0);
                s.set_size_request(-1, *h);
                b.append(&s);
                vec![]
            }
            Row::Cells(start, len) => {
                let cols = self.columns.get() as usize;
                let h = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).spacing(2).homogeneous(true).margin_bottom(2).build();
                let order = self.order.borrow().clone();
                let mut flags = vec![];
                for k in 0..cols {
                    if k >= *len {
                        h.append(&gtk::Box::new(gtk::Orientation::Vertical, 0));
                        continue;
                    }
                    let idx = start + k;
                    let Some(item) = order.get(idx) else { continue };
                    let (tile, flag) = self.tile(item, idx);
                    flags.push(flag);
                    h.append(&tile);
                }
                b.append(&h);
                flags
            }
        }
    }

    fn tile(self: &Rc<Self>, item: &MediaItem, idx: usize) -> (gtk::Widget, Arc<AtomicBool>) {
        let selected = self.selected.borrow().contains(&item.id);
        let (frame, flag) = thumb_tile(item, px_for(self.columns.get()), selected);
        frame.set_widget_name(&format!("t{idx}"));
        let click = gtk::GestureClick::new();
        let me = Rc::downgrade(self);
        let id = item.id;
        click.connect_released(move |g, _, _, _| {
            let Some(me) = me.upgrade() else { return };
            if me.drag_anchor.get().is_some() {
                return;
            }
            g.set_state(gtk::EventSequenceState::Claimed);
            me.tap(idx, id);
        });
        frame.add_controller(click);
        let lp = gtk::GestureLongPress::new();
        let me = Rc::downgrade(self);
        lp.connect_pressed(move |g, _, _| {
            let Some(me) = me.upgrade() else { return };
            g.set_state(gtk::EventSequenceState::Claimed);
            me.long_press(idx, id);
        });
        frame.add_controller(lp);
        (frame.upcast(), flag)
    }

    fn tap(self: &Rc<Self>, idx: usize, id: u64) {
        let selecting = !self.selected.borrow().is_empty();
        match &self.mode {
            Mode::Pick { multiple: false, on_pick } => {
                if let Some(i) = self.order.borrow().get(idx) {
                    on_pick(vec![i.clone()]);
                }
            }
            Mode::Pick { multiple: true, .. } => self.toggle(id),
            Mode::Library if selecting => self.toggle(id),
            Mode::Library => {
                let order = self.order.borrow().clone();
                crate::ui::viewer::open(&self.win, order.to_vec(), idx, false);
            }
        }
    }

    fn toggle(&self, id: u64) {
        let mut s = self.selected.borrow().clone();
        if !s.remove(&id) {
            s.insert(id);
        }
        self.set_selection(s);
    }

    fn long_press(self: &Rc<Self>, idx: usize, id: u64) {
        if let Mode::Pick { multiple: false, .. } = self.mode {
            return;
        }
        crate::app::haptic(crate::haptic::FIRM);
        let adding = !self.selected.borrow().contains(&id);
        self.drag_adding.set(adding);
        *self.drag_base.borrow_mut() = self.selected.borrow().clone();
        self.drag_anchor.set(Some(idx));
        self.drag_to_index(idx);
    }

    fn drag_to_index(&self, i: usize) {
        let Some(anchor) = self.drag_anchor.get() else { return };
        let order = self.order.borrow().clone();
        let (a, b) = (anchor.min(i), anchor.max(i));
        let range: Vec<u64> = order[a..=b.min(order.len().saturating_sub(1))].iter().map(|x| x.id).collect();
        let mut next = self.drag_base.borrow().clone();
        for id in range {
            if self.drag_adding.get() {
                next.insert(id);
            } else {
                next.remove(&id);
            }
        }
        if next != *self.selected.borrow() {
            self.set_selection(next);
        }
    }

    fn index_at(&self, x: f64, y: f64) -> Option<usize> {
        let mut w = self.list.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(x) = w {
            let n = x.widget_name();
            if let Some(i) = n.strip_prefix('t').and_then(|s| s.parse::<usize>().ok()) {
                return Some(i);
            }
            w = x.parent();
        }
        None
    }

    /// Drag to select: after a long-press, sliding selects (or unselects) every photo between the
    /// first and the one under the finger; near the top or bottom edge the grid scrolls along.
    fn drag_select(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::new();
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        drag.connect_drag_update(move |g, dx, dy| {
            let Some(me) = me.upgrade() else { return };
            if me.drag_anchor.get().is_none() {
                return;
            }
            g.set_state(gtk::EventSequenceState::Claimed);
            let Some((sx, sy)) = g.start_point() else { return };
            let p = (sx + dx, sy + dy);
            me.drag_point.set(Some(p));
            if let Some(i) = me.index_at(p.0, p.1) {
                me.drag_to_index(i);
            }
            me.start_autoscroll();
        });
        let me = Rc::downgrade(self);
        let end = move || {
            if let Some(me) = me.upgrade() {
                // The release that ends a long-press isn't a tap.
                let m2 = Rc::downgrade(&me);
                glib::idle_add_local_once(move || {
                    if let Some(m) = m2.upgrade() {
                        m.drag_anchor.set(None);
                        m.drag_point.set(None);
                    }
                });
            }
        };
        let e2 = end.clone();
        drag.connect_drag_end(move |_, _, _| e2());
        drag.connect_cancel(move |_, _| end());
        self.list.add_controller(drag);
    }

    /// Scrolls along near the edges while a drag-select runs (a frame-rate timer only then: it
    /// stops with the drag, so an idle grid never wakes the phone).
    fn start_autoscroll(self: &Rc<Self>) {
        if self.autoscroll.replace(true) {
            return;
        }
        let me = Rc::downgrade(self);
        glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
            let Some(me) = me.upgrade() else { return glib::ControlFlow::Break };
            let (Some(_), Some((x, y))) = (me.drag_anchor.get(), me.drag_point.get()) else {
                me.autoscroll.set(false);
                return glib::ControlFlow::Break;
            };
            let h = me.list.height() as f64;
            let speed = if y < 72.0 { -((72.0 - y) / 72.0).clamp(0.0, 1.0) * 28.0 } else if y > h - 120.0 { ((y - (h - 120.0)) / 72.0).clamp(0.0, 1.0) * 28.0 } else { 0.0 };
            if speed != 0.0 {
                let a = me.scroller.vadjustment();
                a.set_value((a.value() + speed).clamp(0.0, (a.upper() - a.page_size()).max(0.0)));
                if let Some(i) = me.index_at(x, y) {
                    me.drag_to_index(i);
                }
            }
            glib::ControlFlow::Continue
        });
    }

    fn fast_scroll(self: &Rc<Self>) {
        let adj = self.scroller.vadjustment();
        let me = Rc::downgrade(self);
        adj.connect_value_changed(move |a| {
            let Some(me) = me.upgrade() else { return };
            if me.track.widget_name() != "on" {
                return;
            }
            me.track.set_visible(true);
            let travel = (me.track.height() - 48).max(1) as f64;
            let f = if a.upper() - a.page_size() > 0.0 { a.value() / (a.upper() - a.page_size()) } else { 0.0 };
            me.handle.set_margin_top((f.clamp(0.0, 1.0) * travel) as i32);
            me.show_bubble_for(f);
            me.schedule_hide();
        });
        let drag = gtk::GestureDrag::new();
        let me = Rc::downgrade(self);
        let start_y = Rc::new(Cell::new(0.0));
        let sy = start_y.clone();
        drag.connect_drag_begin(move |_, _, y| {
            let Some(me) = me.upgrade() else { return };
            me.handle_drag.set(true);
            me.handle.add_css_class("dragging");
            sy.set(y);
            me.jump(y - 24.0);
        });
        let me = Rc::downgrade(self);
        let sy = start_y.clone();
        drag.connect_drag_update(move |_, _, dy| {
            if let Some(me) = me.upgrade() {
                me.jump(sy.get() + dy - 24.0);
            }
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_end(move |_, _, _| {
            if let Some(me) = me.upgrade() {
                me.handle_drag.set(false);
                me.handle.remove_css_class("dragging");
                me.bubble.set_visible(false);
                me.schedule_hide();
            }
        });
        self.track.add_controller(drag);
    }

    fn jump(&self, y: f64) {
        let travel = (self.track.height() - 48).max(1) as f64;
        let f = (y / travel).clamp(0.0, 1.0);
        let a = self.scroller.vadjustment();
        a.set_value(f * (a.upper() - a.page_size()));
    }

    fn show_bubble_for(&self, f: f64) {
        if !self.handle_drag.get() {
            self.bubble.set_visible(false);
            return;
        }
        let dates = self.row_dates.borrow();
        if dates.is_empty() {
            return;
        }
        let i = ((f * (dates.len() - 1) as f64).round() as usize).min(dates.len() - 1);
        let d = dates[i..].iter().chain(dates[..i].iter().rev()).find(|d| **d != i64::MAX && **d != i64::MIN).copied();
        if let Some(d) = d {
            self.bubble.set_label(&util::month_year(d));
            self.bubble.set_visible(true);
            self.bubble.set_margin_top((self.handle.margin_top() + 4).max(0));
        }
    }

    fn schedule_hide(self: &Rc<Self>) {
        if let Some(id) = self.hide_handle.borrow_mut().take() {
            id.remove();
        }
        let me = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
            if let Some(me) = me.upgrade() {
                me.hide_handle.borrow_mut().take();
                if !me.handle_drag.get() {
                    me.track.set_visible(false);
                }
            }
        });
        *self.hide_handle.borrow_mut() = Some(id);
    }
}

impl Grid {
    /// Shows [items] (grouped by day when [by_day]) with optional [headers] above them.
    pub fn show(&self, items: Vec<MediaItem>, by_day: bool, headers: Vec<gtk::Widget>, bottom: i32) {
        self.set(Spec { sections: None, items, by_day, headers, columns: self.inner.fixed_columns.get(), bottom });
    }

    pub fn show_sections(&self, sections: Vec<(String, Vec<MediaItem>)>, bottom: i32) {
        self.set(Spec { sections: Some(sections), items: vec![], by_day: false, headers: vec![], columns: self.inner.fixed_columns.get(), bottom });
    }

    pub fn set_columns(&self, c: u32) {
        self.inner.fixed_columns.set(Some(c));
        self.inner.columns.set(c);
    }
}

/// In place of a picture that can't be shown.
pub fn no_picture() -> gtk::Image {
    let i = icon("image-x-generic-symbolic", 24, &["dim-label"]);
    i.set_halign(gtk::Align::Center);
    i.set_valign(gtk::Align::Center);
    i
}

/// A square thumbnail: the picture, a play badge with the length for videos, a heart for
/// favourites and a check mark when selected (Thumb).
pub fn thumb_tile(item: &MediaItem, px: u32, selected: bool) -> (crate::ui::square::Square, Arc<AtomicBool>) {
    let pic = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).css_classes(["thumb"]).build();
    let o = gtk::Overlay::new();
    o.set_child(Some(&pic));
    o.add_css_class("tile");
    if item.is_video() {
        let b = hbox(3);
        b.set_halign(gtk::Align::Start);
        b.set_valign(gtk::Align::End);
        b.set_margin_start(5);
        b.set_margin_bottom(5);
        b.add_css_class("tile-badge");
        b.append(&icon("media-playback-start-symbolic", 12, &[]));
        b.append(&gtk::Label::builder().label(util::duration(item.duration_ms)).css_classes(["mono"]).build());
        o.add_overlay(&b);
    }
    if item.favorite {
        let i = icon("emblem-favorite-symbolic", 14, &["tile-badge"]);
        i.set_halign(gtk::Align::End);
        i.set_valign(gtk::Align::End);
        i.set_margin_end(5);
        i.set_margin_bottom(5);
        o.add_overlay(&i);
    }
    if selected {
        o.add_css_class("selected");
        let i = icon("object-select-symbolic", 14, &["tile-check"]);
        i.set_halign(gtk::Align::End);
        i.set_valign(gtk::Align::Start);
        i.set_margin_end(6);
        i.set_margin_top(6);
        o.add_overlay(&i);
    }
    let flag = Arc::new(AtomicBool::new(false));
    let p2 = pic.clone();
    let (ow, video) = (o.downgrade(), item.is_video());
    thumbs::request(item, px, flag.clone(), move |t| match (t, ow.upgrade()) {
        // Not an empty square for ever: a photo that is damaged or too large.
        (None, Some(o)) if !video => o.add_overlay(&no_picture()),
        (t, _) => p2.set_paintable(t.as_ref()),
    });
    (crate::ui::square::Square::new(&o), flag)
}
