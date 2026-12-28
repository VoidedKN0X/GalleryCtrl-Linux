// SPDX-License-Identifier: GPL-3.0-only
//! GalleryCtrl for Linux phones: a private, offline gallery for your photos and videos, with an
//! encrypted vault, on GTK4/libadwaita. It never goes online.

mod app;
mod data;
mod events;
mod haptic;
mod i18n;
mod intact;
mod media;
mod picsize;
mod rt;
mod saved;
mod theme;
mod ui;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

pub const APP_ID: &str = "com.vknxworks.GalleryCtrl";

pub fn app_id() -> &'static str {
    APP_ID
}

const HELP: &str = "Usage: galleryctrl [FILE...] [--albums] [--pick [--multiple] [--type TYPE]...]

  FILE...          show a photo or video (with the others in its folder to swipe through)
  --albums         open the Albums tab
  --pick           choose photos or videos for another app or a script: the chosen files'
                   URIs are printed, one per line (exit status 1 when cancelled)
  --multiple       with --pick: allow choosing several
  --type TYPE      with --pick: only these types (image/*, video/*, image/jpeg, ...)
";

/// A test run (GALLERYCTRL_TEST=1).
pub fn test_mode() -> bool {
    crate::test_env("GALLERYCTRL_TEST").as_deref() == Ok("1")
}


/// Test runs only (the `testhooks` feature, and unit tests): an environment hook. Release builds
/// never read these (and don't contain their names).
#[allow(dead_code)]
pub fn test_env(name: &str) -> Result<String, std::env::VarError> {
    if cfg!(any(test, feature = "testhooks")) { std::env::var(name) } else { Err(std::env::VarError::NotPresent) }
}

/// [test_env] for `var_os`.
#[allow(dead_code)]
pub fn test_env_os(name: &str) -> Option<std::ffi::OsString> {
    if cfg!(any(test, feature = "testhooks")) { std::env::var_os(name) } else { None }
}

/// SIGTERM (logout, `kill`) quits like Quit, so shutdown runs (notifications withdrawn, files
/// closed). The handler only writes to a pipe; a thread waiting on it asks the main loop to quit,
/// so nothing polls.
fn quit_on_term() {
    use std::sync::atomic::{AtomicI32, Ordering};
    static FD: AtomicI32 = AtomicI32::new(-1);
    extern "C" fn on_term(_: libc::c_int) {
        let fd = FD.load(Ordering::Relaxed);
        if fd >= 0 {
            // write() is async-signal-safe.
            unsafe { libc::write(fd, b"q".as_ptr().cast(), 1) };
        }
    }
    let mut p = [0; 2];
    if unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return;
    }
    FD.store(p[1], Ordering::Relaxed);
    unsafe { libc::signal(libc::SIGTERM, on_term as *const () as libc::sighandler_t) };
    let rd = p[0];
    let _ = std::thread::Builder::new().name("term".into()).spawn(move || {
        let mut b = [0u8; 1];
        loop {
            let n = unsafe { libc::read(rd, b.as_mut_ptr().cast(), 1) };
            if n == 1 {
                break;
            }
            if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        glib::MainContext::default().invoke(|| {
            if let Some(a) = crate::app::get() {
                a.quit();
            }
        });
    });
}

fn main() -> glib::ExitCode {
    // The main thread owns the main context from here on: a thread that is ready before run() starts would take it otherwise, and the app
    // wouldn't open.
    let context = gtk::glib::MainContext::default();
    let _main = context.acquire();
    data::guard::harden_process();
    let _ = rt::rt();
    // How the lock's file is, before anything is written.
    data::lock::init();
    // "Forgot PIN?" that was cut off is finished before anything shows.
    if data::reset::pending() {
        rt::rt().block_on(data::reset::run());
    }
    // The app lock's state in the keyring and in the app's files are brought in line, off the start
    // path (it asks the keyring). A lock that was taken off by deleting a file comes back on.
    std::thread::spawn(|| {
        let turned_on = data::lock::reconcile();
        gtk::glib::MainContext::default().invoke(move || ui::lock::settled(turned_on));
    });
    gio::resources_register_include!("galleryctrl.gresource").expect("bundled resources");
    // GALLERYCTRL_TEST=1: a test instance with its own app id (never talks to a running GalleryCtrl)
    // and its own keyring items.
    let app_id = if test_mode() { "com.vknxworks.GalleryCtrl.Test" } else { APP_ID };
    let app = adw::Application::builder().application_id(app_id).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    app.connect_startup(|app| {
        // The phone locks its screen or goes to sleep: GalleryCtrl locks with it.
        data::guard::on_screen_lock(|| {
            if data::lock::enabled() {
                match ui::window::Window::current() {
                    Some(w) => w.show_lock(),
                    None => data::lock::lock(),
                }
            }
        });
        app::set(app);
        #[cfg(feature = "testhooks")]
        ui::soak::font("GALLERYCTRL_TEST_FONT");
        events::init();
        let _ = media::video::init();
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::IconTheme::for_display(&display).add_resource_path("/com/vknxworks/GalleryCtrl/icons");
        }
        let s = data::settings::load();
        theme::init("/com/vknxworks/GalleryCtrl", &s.theme, s.wallpaper_colour, s.reduce_transparency);
        let quit = gio::SimpleAction::new("quit", None);
        quit.connect_activate(|_, _| {
            if let Some(a) = app::get() {
                a.quit();
            }
        });
        app.add_action(&quit);
        app.set_accels_for_action("app.quit", &["<Ctrl>q"]);
    });
    app.connect_command_line(|app, cl| {
        let args: Vec<String> = cl.arguments().iter().skip(1).map(|a| a.to_string_lossy().to_string()).collect();
        let mut pending = vec![];
        let mut files: Vec<PathBuf> = vec![];
        let (mut pick, mut multiple, mut types) = (false, false, vec![]);
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--albums" => pending.push(ui::window::Pending::Tab("albums")),
                "--photos" => pending.push(ui::window::Pending::Tab("photos")),
                "--pick" => pick = true,
                "--multiple" => multiple = true,
                "--type" => {
                    if let Some(t) = args.get(i + 1) {
                        types.push(t.clone());
                        i += 1;
                    }
                }
                "--help" | "-h" => {
                    cl.print_literal(HELP);
                    return glib::ExitCode::SUCCESS;
                }
                a if a.starts_with("--") => {}
                a => {
                    if let Some(p) = cl.create_file_for_arg(a).path() {
                        files.push(p);
                    }
                }
            }
            i += 1;
        }
        if !files.is_empty() {
            pending.push(ui::window::Pending::Files(files));
        }
        let fresh = ui::window::Window::current().is_none();
        if pick {
            // The answer goes back to whoever asked, through this command line.
            let held = Rc::new(RefCell::new(Some(cl.clone())));
            let done: Rc<dyn Fn(Option<Vec<PathBuf>>)> = Rc::new(move |chosen| {
                let Some(cl) = held.borrow_mut().take() else { return };
                match &chosen {
                    Some(paths) if !paths.is_empty() => {
                        let text: String = paths.iter().map(|p| media::video::uri(p) + "\n").collect();
                        cl.print_literal(&text);
                        cl.set_exit_code(glib::ExitCode::SUCCESS);
                    }
                    _ => cl.set_exit_code(glib::ExitCode::FAILURE),
                }
                cl.done();
                if let Some(w) = ui::window::Window::current() {
                    if fresh {
                        w.widget().close();
                    } else if w.nav().visible_page().and_then(|p| p.tag()).as_deref() == Some("picker") {
                        if let Some(p) = w.nav().visible_page() {
                            if let Some(prev) = w.nav().previous_page(&p) {
                                w.nav().pop_to_page(&prev);
                            }
                        }
                    }
                }
            });
            pending.push(ui::window::Pending::Pick(types, multiple, done));
        }
        activate(app, pending, pick && fresh);
        glib::ExitCode::SUCCESS
    });
    let args: Vec<String> = std::env::args().collect();
    quit_on_term();
    app.run_with_args(&args)
}

fn activate(app: &adw::Application, pending: Vec<ui::window::Pending>, picker: bool) {
    let w = match ui::window::Window::current() {
        Some(w) => w,
        None => {
            let w = ui::window::Window::new(app);
            for p in pending.clone() {
                w.queue(p);
            }
            w.start(picker);
            w.present();
            return;
        }
    };
    w.present();
    for p in pending {
        w.open(p);
    }
}
