// SPDX-License-Identifier: GPL-3.0-only
//! Swipe between photos (HorizontalPager): three pages are laid out side by side (the one before,
//! the current one, the one after) and follow the finger; letting go snaps to a neighbour or back.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::glib;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Pager {
        /// prev, current, next (None where there is no page).
        pub pages: RefCell<[Option<gtk::Widget>; 3]>,
        pub offset: Cell<f64>,
        pub on_turn: RefCell<Option<Box<dyn Fn(i32)>>>,
        pub anim: RefCell<Option<adw::TimedAnimation>>,
        pub locked: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Pager {
        const NAME: &'static str = "GalleryCtrlPager";
        type Type = super::Pager;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Pager {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            obj.set_overflow(gtk::Overflow::Hidden);
        }
        fn dispose(&self) {
            for p in self.pages.borrow_mut().iter_mut() {
                if let Some(w) = p.take() {
                    w.unparent();
                }
            }
        }
    }

    impl WidgetImpl for Pager {
        fn measure(&self, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let nat = self.pages.borrow()[1].as_ref().map(|w| w.measure(o, for_size).1).unwrap_or(0);
            (0, nat, -1, -1)
        }
        fn size_allocate(&self, w: i32, h: i32, _b: i32) {
            let off = self.offset.get() as i32;
            for (k, p) in self.pages.borrow().iter().enumerate() {
                if let Some(c) = p {
                    let x = (k as i32 - 1) * w + off;
                    c.size_allocate(&gtk::Allocation::new(x, 0, w, h), -1);
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct Pager(ObjectSubclass<imp::Pager>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Pager {
    pub fn new() -> Self {
        let p: Self = glib::Object::new();
        p.gesture();
        // on_turn usually holds the viewer around the pager: it goes with the screen (release.rs).
        p.connect_destroy(|p| {
            p.imp().on_turn.take();
        });
        p
    }

    /// Sets the three pages (the current one in the middle).
    pub fn set_pages(&self, prev: Option<gtk::Widget>, cur: Option<gtk::Widget>, next: Option<gtk::Widget>) {
        let imp = self.imp();
        let mut pages = imp.pages.borrow_mut();
        let new = [prev, cur, next];
        for (k, w) in new.iter().enumerate() {
            if pages[k].as_ref() != w.as_ref() {
                if let Some(old) = pages[k].take() {
                    if !new.contains(&Some(old.clone())) {
                        old.unparent();
                    }
                }
            }
        }
        for w in new.iter().flatten() {
            if w.parent().as_ref() != Some(self.upcast_ref()) {
                w.set_parent(self);
            }
        }
        *pages = new;
        drop(pages);
        imp.offset.set(0.0);
        self.queue_allocate();
    }

    /// [f] gets -1 or +1 when the pager settled on the page before or after.
    pub fn connect_turn(&self, f: impl Fn(i32) + 'static) {
        self.imp().on_turn.replace(Some(Box::new(f)));
    }

    /// While locked (a zoomed photo), the finger pans the photo instead.
    pub fn set_locked(&self, l: bool) {
        self.imp().locked.set(l);
    }

    fn has(&self, k: usize) -> bool {
        self.imp().pages.borrow()[k].is_some()
    }

    /// Animates to the page before (-1), after (+1) or back (0), then reports the turn.
    pub fn settle(&self, dir: i32) {
        let imp = self.imp();
        let w = self.width() as f64;
        let target = -(dir as f64) * w;
        let from = imp.offset.get();
        let me = self.downgrade();
        let tgt = adw::CallbackAnimationTarget::new(move |v| {
            if let Some(me) = me.upgrade() {
                me.imp().offset.set(v);
                me.queue_allocate();
            }
        });
        let a = adw::TimedAnimation::new(self, from, target, 220, tgt);
        a.set_easing(adw::Easing::EaseOutCubic);
        let me = self.downgrade();
        a.connect_done(move |_| {
            if let Some(me) = me.upgrade() {
                me.imp().anim.borrow_mut().take();
                if dir != 0 {
                    if let Some(f) = me.imp().on_turn.borrow().as_ref() {
                        f(dir);
                    }
                }
            }
        });
        a.play();
        imp.anim.replace(Some(a));
    }

    fn gesture(&self) {
        let drag = gtk::GestureDrag::new();
        let me = self.downgrade();
        drag.connect_drag_update(move |g, dx, dy| {
            let Some(me) = me.upgrade() else { return };
            if me.imp().locked.get() || me.imp().anim.borrow().is_some() {
                return;
            }
            if dx.abs() < 8.0 || dy.abs() > dx.abs() * 1.5 || crate::ui::aside::from_edge(g) {
                return;
            }
            g.set_state(gtk::EventSequenceState::Claimed);
            let mut off = dx;
            // A rubber band where there's no page.
            if (off > 0.0 && !me.has(0)) || (off < 0.0 && !me.has(2)) {
                off /= 4.0;
            }
            me.imp().offset.set(off);
            me.queue_allocate();
        });
        let me = self.downgrade();
        drag.connect_drag_end(move |_, dx, _| {
            let Some(me) = me.upgrade() else { return };
            let off = me.imp().offset.get();
            if off == 0.0 {
                return;
            }
            let w = me.width() as f64;
            let dir = if off < -w * 0.18 && me.has(2) { 1 } else if off > w * 0.18 && me.has(0) { -1 } else { 0 };
            let _ = dx;
            me.settle(dir);
        });
        self.add_controller(drag);
    }
}

impl Default for Pager {
    fn default() -> Self {
        Self::new()
    }
}
