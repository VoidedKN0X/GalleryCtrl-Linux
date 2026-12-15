// SPDX-License-Identifier: GPL-3.0-only
//! Changes the screens follow (Android's StateFlows): the library, the vault and the settings.
//! Listeners live as long as their widget; worker threads send through [`send`].
use std::cell::RefCell;

use gtk::glib;
use gtk::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// The library was read again.
    Library,
    /// What's in the vault changed.
    Vault,
    Settings,
}

type Listener = (Event, Box<dyn Fn() -> bool>);

thread_local! {
    static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(vec![]) };
}

static CHANNEL: std::sync::OnceLock<(async_channel::Sender<Event>, async_channel::Receiver<Event>)> = std::sync::OnceLock::new();

fn channel() -> &'static (async_channel::Sender<Event>, async_channel::Receiver<Event>) {
    CHANNEL.get_or_init(async_channel::unbounded)
}

/// Call once on the main thread: events from worker threads arrive here.
pub fn init() {
    let rx = channel().1.clone();
    glib::MainContext::default().spawn_local(async move {
        while let Ok(e) = rx.recv().await {
            emit(e);
        }
    });
}

/// From any thread.
pub fn send(e: Event) {
    let _ = channel().0.try_send(e);
}

/// [f] runs on every [e] while [w] is alive (main thread).
pub fn on(e: Event, w: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
    let weak = w.downgrade();
    // The widget keeps f (it goes with the widget's screen, release.rs); the list only a weak
    // reference, so a closed screen's closures (and everything they hold) don't stay behind.
    let f = crate::ui::release::tie(w, std::rc::Rc::new(f) as std::rc::Rc<dyn Fn()>);
    LISTENERS.with(|l| {
        l.borrow_mut().push((
            e,
            Box::new(move || {
                let (Some(_), Some(f)) = (weak.upgrade(), f.upgrade()) else { return false };
                f();
                true
            }),
        ))
    });
}

/// Main thread only.
pub fn emit(e: Event) {
    let list = LISTENERS.with(|l| std::mem::take(&mut *l.borrow_mut()));
    let mut kept = Vec::with_capacity(list.len());
    for (ev, f) in list {
        if ev != e || f() {
            kept.push((ev, f));
        }
    }
    LISTENERS.with(|l| {
        let mut cur = l.borrow_mut();
        kept.append(&mut cur);
        *cur = kept;
    });
}
