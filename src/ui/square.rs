// SPDX-License-Identifier: GPL-3.0-only
//! A square box: as tall as it is wide (aspectRatio(1f) on Android), so grid tiles keep their
//! shape whatever the picture inside.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::glib;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Square;

    #[glib::object_subclass]
    impl ObjectSubclass for Square {
        const NAME: &'static str = "GalleryCtrlSquare";
        type Type = super::Square;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Square {
        fn dispose(&self) {
            while let Some(c) = self.obj().first_child() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for Square {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }
        fn measure(&self, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match o {
                gtk::Orientation::Horizontal => (0, if for_size > 0 { for_size } else { 96 }, -1, -1),
                _ => {
                    if for_size > 0 { (for_size, for_size, -1, -1) } else { (0, 96, -1, -1) }
                }
            }
        }
        fn size_allocate(&self, w: i32, h: i32, b: i32) {
            if let Some(c) = self.obj().first_child() {
                c.allocate(w, h, b, None);
            }
        }
    }
}

glib::wrapper! {
    pub struct Square(ObjectSubclass<imp::Square>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Square {
    pub fn new(child: &impl IsA<gtk::Widget>) -> Self {
        let s: Self = glib::Object::new();
        child.set_parent(&s);
        s.set_overflow(gtk::Overflow::Hidden);
        s
    }
}
