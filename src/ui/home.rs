// SPDX-License-Identifier: GPL-3.0-only
//! The tabs on the floating glass tab bar (AppRoot.kt): Photos and Albums. The profile picture at
//! the top right of every tab opens You (Settings and About).

use std::rc::Rc;

use adw::prelude::*;

use crate::i18n::t;
use crate::ui::widgets::*;
use crate::ui::window::Window;

/// The profile picture (ProfileButton): a person on a square tile, with the accent badge while
/// the app lock is on.
pub fn profile_button(win: &Window) -> gtk::Widget {
    let b = gtk::Button::builder().icon_name("avatar-default-symbolic").css_classes(["profile-button"]).tooltip_text(t("You")).valign(gtk::Align::Center).build();
    let w = win.clone();
    b.connect_clicked(move |_| w.push(&crate::ui::you::page(&w)));
    let o = gtk::Overlay::new();
    o.set_child(Some(&b));
    if crate::data::lock::enabled() {
        let badge = gtk::Box::builder().css_classes(["profile-badge"]).halign(gtk::Align::End).valign(gtk::Align::Start).can_target(false).build();
        o.add_overlay(&badge);
    }
    o.set_valign(gtk::Align::Center);
    o.upcast()
}

/// The top of a tab: the wordmark and the profile picture.
pub fn tab_bar(win: &Window) -> adw::HeaderBar {
    let h = adw::HeaderBar::builder().show_title(false).show_end_title_buttons(false).show_start_title_buttons(false).build();
    h.pack_start(&gtk::Label::builder().label("GalleryCtrl").css_classes(["wordmark"]).build());
    h.pack_end(&profile_button(win));
    h
}

/// The big title of a tab with its buttons (TabTitle).
pub fn tab_title(title: &str, buttons: &[gtk::Widget]) -> gtk::Box {
    let b = hbox(8);
    b.set_margin_start(16);
    b.set_margin_end(12);
    b.set_margin_top(4);
    b.set_margin_bottom(8);
    let l = gtk::Label::builder().label(title).xalign(0.0).hexpand(true).css_classes(["tab-title"]).build();
    b.append(&l);
    for w in buttons {
        b.append(w);
    }
    b
}

pub fn page(win: &Window) -> adw::NavigationPage {
    let stack = adw::ViewStack::new();
    let tabs = [("photos", t("Photos"), "image-x-generic-symbolic"), ("albums", t("Albums"), "folder-pictures-symbolic")];
    let mut headers = vec![];
    for (name, title, icon_name) in tabs {
        let content: gtk::Widget = match name {
            "photos" => crate::ui::photos::view(win),
            _ => crate::ui::albums::view(win),
        };
        let header = tab_bar(win);
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&header);
        tv.set_content(Some(&content));
        stack.add_titled_with_icon(&tv, Some(name), title, icon_name);
        headers.push(header);
    }
    let switcher = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Narrow).build();
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bar.add_css_class("ctrl-tabbar");
    bar.set_halign(gtk::Align::Center);
    bar.set_valign(gtk::Align::End);
    bar.append(&switcher);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    overlay.add_overlay(&bar);
    // Tablets and landscape: the tabs move to the header (Android's side rail).
    let wide = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MinWidth, 700.0, adw::LengthUnit::Sp));
    wide.add_setter(&bar, "visible", Some(&false.to_value()));
    for h in &headers {
        let top = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).visible(false).build();
        h.set_title_widget(Some(&top));
        h.set_show_title(true);
        wide.add_setter(&top, "visible", Some(&true.to_value()));
    }
    win.widget().add_breakpoint(wide);
    // The tab bar hides while photos are selected (the selection bar takes its place).
    crate::ui::window::set_tab_bar(&bar);
    {
        let s = stack.clone();
        win.set_select_tab(Rc::new(move |name: &str| s.set_visible_child_name(name)));
    }
    // For checking screens on a device: GALLERYCTRL_TAB=albums, GALLERYCTRL_PAGE=you|settings|…
    if let Ok(tab) = std::env::var("GALLERYCTRL_TAB") {
        stack.set_visible_child_name(&tab);
    }
    if let Ok(p) = std::env::var("GALLERYCTRL_PAGE") {
        unsafe { std::env::remove_var("GALLERYCTRL_PAGE") };
        let w = win.clone();
        // Once the app is unlocked.
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(1200), move || {
            if crate::data::lock::enabled() && crate::data::lock::is_locked() {
                return gtk::glib::ControlFlow::Continue;
            }
            crate::ui::you::open_named(&w, &p);
            gtk::glib::ControlFlow::Break
        });
    }
    adw::NavigationPage::builder().title("GalleryCtrl").tag("home").child(&overlay).build()
}
