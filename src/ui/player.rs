// SPDX-License-Identifier: GPL-3.0-only
//! A video with player controls (VideoBox in Playback.kt): play and pause, a seek bar and the
//! time, plus GalleryCtrl's own row under it: one frame back, the playback speed (0.25× to 2×) and
//! one frame forward. Stepping a frame pauses first. GStreamer's playbin draws into a GTK picture
//! (gtk4paintablesink); vault videos stream from the encrypted file.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gst::prelude::*;
use gtk::glib;

use crate::i18n::t;
use crate::media::hand::Hand;
use crate::media::video::{self, Src};
use crate::ui::util;
use crate::ui::widgets::*;

const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 1.5, 2.0];

fn speed_label(s: f64) -> String {
    if s.fract() == 0.0 { format!("{}×", s as i64) } else { format!("{s}×") }
}

pub struct Player {
    pub root: gtk::Box,
    inner: Rc<Inner>,
}

struct Inner {
    pipeline: Option<gst::Element>,
    /// What the player is told goes through this: a sound service that hangs may not hold the window. It stops when
    /// this goes.
    hand: Option<Hand>,
    play: gtk::Button,
    /// It was told to play. (While it's on its way to a new place, the player itself says "paused".)
    plays: Cell<bool>,
    seek: gtk::Scale,
    time: gtk::Label,
    speed: Cell<f64>,
    speed_button: gtk::Button,
    frame_ms: Cell<u64>,
    seeking: Cell<bool>,
    ended: Cell<bool>,
    alive: Cell<bool>,
    tick: RefCell<Option<glib::SourceId>>,
    bus: RefCell<Option<gst::bus::BusWatchGuard>>,
}

impl Player {
    pub fn new(src: Src, fps: Option<f64>) -> Player {
        let root = vbox(8);
        root.set_vexpand(true);
        root.set_valign(gtk::Align::Fill);
        let picture = gtk::Picture::builder().vexpand(true).content_fit(gtk::ContentFit::Contain).build();
        let words = gtk::Label::builder().label(t("This video can't be played: it's damaged, or of a kind this phone can't play. The file is kept.")).wrap(true).justify(gtk::Justification::Center).halign(gtk::Align::Center).valign(gtk::Align::Center).margin_start(32).margin_end(32).can_target(false).visible(false).css_classes(["cant-show"]).build();
        let over = gtk::Overlay::builder().child(&picture).hexpand(true).vexpand(true).build();
        over.add_overlay(&words);
        root.append(&over);
        let pipeline = video::playbin(&src);
        if let Some(pb) = &pipeline {
            match gst::ElementFactory::make("gtk4paintablesink").build() {
                Ok(sink) => {
                    let paintable = sink.property::<gtk::gdk::Paintable>("paintable");
                    picture.set_paintable(Some(&paintable));
                    // GL when the sink offers it, else plain.
                    let s = gst::ElementFactory::make("glsinkbin").property("sink", &sink).build().unwrap_or(sink);
                    pb.set_property("video-sink", &s);
                }
                Err(_) => {}
            }
            if let Ok(st) = gst::ElementFactory::make("scaletempo").build() {
                pb.set_property("audio-filter", &st);
            }
        }
        // Controls: play, seek, time.
        let bar = hbox(8);
        bar.add_css_class("player-bar");
        bar.set_margin_start(12);
        bar.set_margin_end(12);
        let play = gtk::Button::builder().icon_name("media-playback-start-symbolic").css_classes(["flat", "on-dark"]).tooltip_text(t("Play")).build();
        let seek = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.001);
        seek.set_hexpand(true);
        seek.set_draw_value(false);
        let time = gtk::Label::builder().label("0:00").css_classes(["mono", "on-dark"]).build();
        bar.append(&play);
        bar.append(&seek);
        bar.append(&time);
        root.append(&bar);
        // Frame back, speed, frame forward.
        let row = hbox(10);
        row.set_halign(gtk::Align::Center);
        row.add_css_class("player-steps");
        let back = gtk::Button::builder().icon_name("media-skip-backward-symbolic").css_classes(["square-button", "on-dark"]).tooltip_text(t("One frame back")).build();
        let speed_button = gtk::Button::builder().label("1×").css_classes(["flat", "on-dark", "speed-button"]).tooltip_text(t("Playback speed")).build();
        let fwd = gtk::Button::builder().icon_name("media-skip-forward-symbolic").css_classes(["square-button", "on-dark"]).tooltip_text(t("One frame forward")).build();
        row.append(&back);
        row.append(&speed_button);
        row.append(&fwd);
        root.append(&row);
        let frame_ms = fps.filter(|f| (1.0..=480.0).contains(f)).map(|f| (1000.0 / f) as u64).unwrap_or(33).max(1);
        let hand = pipeline.as_ref().and_then(Hand::new);
        let inner = Rc::new(Inner { pipeline, hand, play, plays: Cell::new(false), seek, time, speed: Cell::new(1.0), speed_button, frame_ms: Cell::new(frame_ms), seeking: Cell::new(false), ended: Cell::new(false), alive: Cell::new(true), tick: RefCell::new(None), bus: RefCell::new(None) });
        if inner.pipeline.is_none() {
            words.set_visible(true);
            for w in [inner.play.clone().upcast::<gtk::Widget>(), back.clone().upcast(), fwd.clone().upcast(), inner.speed_button.clone().upcast()] {
                w.set_sensitive(false);
            }
        }
        let me = Rc::downgrade(&inner);
        inner.play.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.toggle();
            }
        });
        let me = Rc::downgrade(&inner);
        back.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.step(-1);
            }
        });
        let me = Rc::downgrade(&inner);
        fwd.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.step(1);
            }
        });
        let me = Rc::downgrade(&inner);
        inner.speed_button.connect_clicked(move |b| {
            let Some(me) = me.upgrade() else { return };
            let me2 = Rc::downgrade(&me);
            choice_sheet(b, t("Playback speed"), SPEEDS.iter().map(|s| ((*s * 100.0) as i64, speed_label(*s))).collect(), Some((me.speed.get() * 100.0) as i64), move |v| {
                if let Some(me) = me2.upgrade() {
                    me.set_speed(v as f64 / 100.0);
                }
            });
        });
        let me = Rc::downgrade(&inner);
        inner.seek.connect_change_value(move |_, _, v| {
            if let Some(me) = me.upgrade() {
                me.seek_to_fraction(v);
            }
            glib::Propagation::Proceed
        });
        if let Some(bus) = inner.pipeline.as_ref().and_then(|p| p.bus()) {
            let me = Rc::downgrade(&inner);
            let g = bus.add_watch_local(move |_, msg| {
                let Some(me) = me.upgrade() else { return glib::ControlFlow::Break };
                match msg.view() {
                    gst::MessageView::Eos(_) => {
                        me.ended.set(true);
                        if let Some(p) = &me.hand {
                            p.set_state(gst::State::Paused);
                        }
                        me.shows(false);
                    }
                    gst::MessageView::Error(_) => {
                        me.shows(false);
                        me.play.set_sensitive(false);
                        words.set_visible(true);
                    }
                    _ => {}
                }
                glib::ControlFlow::Continue
            });
            inner.bus.replace(g.ok());
        }
        let me = Rc::downgrade(&inner);
        let id = glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
            let Some(me) = me.upgrade() else { return glib::ControlFlow::Break };
            me.update();
            glib::ControlFlow::Continue
        });
        inner.tick.replace(Some(id));
        Player { root, inner }
    }

    pub fn playing(&self) -> bool {
        self.inner.playing()
    }

    pub fn set_active(&self, on: bool) {
        let Some(p) = &self.inner.hand else { return };
        if on {
            p.set_state(gst::State::Playing);
            self.inner.shows(true);
        } else {
            p.set_state(gst::State::Paused);
            self.inner.shows(false);
        }
    }

    pub fn stop(&self) {
        self.inner.alive.set(false);
        if let Some(id) = self.inner.tick.borrow_mut().take() {
            id.remove();
        }
        self.inner.bus.replace(None);
        if let Some(p) = &self.inner.hand {
            p.set_state(gst::State::Null);
        }
    }
}

impl Inner {
    fn playing(&self) -> bool {
        self.plays.get()
    }

    fn shows(&self, plays: bool) {
        self.plays.set(plays);
        self.play.set_icon_name(if plays { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
    }

    fn toggle(&self) {
        let Some(p) = &self.hand else { return };
        if self.playing() {
            p.set_state(gst::State::Paused);
            self.shows(false);
        } else {
            if self.ended.replace(false) {
                self.seek_ms(0, false);
            }
            p.set_state(gst::State::Playing);
            self.shows(true);
        }
    }

    fn position_ms(&self) -> Option<u64> {
        self.hand.as_ref()?.place.position(false).map(|ms| ms as u64)
    }

    /// The same, with the time since that was last heard.
    fn position_now(&self) -> Option<u64> {
        self.hand.as_ref()?.place.position(self.playing()).map(|ms| ms as u64)
    }

    fn duration_ms(&self) -> Option<u64> {
        self.hand.as_ref()?.place.duration().map(|ms| ms as u64)
    }

    fn seek_ms(&self, ms: u64, accurate: bool) {
        let Some(p) = &self.hand else { return };
        p.seek_with(ms as i64, self.speed.get(), if accurate { gst::SeekFlags::ACCURATE } else { gst::SeekFlags::KEY_UNIT });
    }

    fn seek_to_fraction(&self, f: f64) {
        if let Some(d) = self.duration_ms() {
            self.ended.set(false);
            self.seek_ms((f.clamp(0.0, 1.0) * d as f64) as u64, true);
        }
    }

    fn set_speed(&self, s: f64) {
        self.speed.set(s);
        self.speed_button.set_label(&speed_label(s));
        // A paused video stays paused and plays at this speed when started.
        if let Some(pos) = self.position_now() {
            self.seek_ms(pos, true);
        }
    }

    fn step(&self, frames: i64) {
        let Some(p) = &self.hand else { return };
        let at = self.position_now();
        if self.playing() {
            p.set_state(gst::State::Paused);
            self.shows(false);
        }
        let (Some(pos), d) = (at, self.duration_ms().unwrap_or(u64::MAX)) else { return };
        let to = (pos as i64 + frames * self.frame_ms.get() as i64).clamp(0, d as i64) as u64;
        self.seek_ms(to, true);
    }

    fn update(&self) {
        if !self.alive.get() || self.seeking.get() {
            return;
        }
        let (Some(pos), Some(d)) = (self.position_ms(), self.duration_ms()) else { return };
        if d > 0 {
            self.seek.set_value(pos as f64 / d as f64);
        }
        self.time.set_label(&format!("{} / {}", util::duration(pos as i64), util::duration(d as i64)));
    }
}
