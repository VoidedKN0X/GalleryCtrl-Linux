// SPDX-License-Identifier: GPL-3.0-only
//! "Forgot PIN?": the vault goes first, the app lock last.
//!
//! That a reset has started is written down before anything else, in a file that survives GalleryCtrl
//! being killed. The lock is only taken off when the vault is empty, and a reset that was cut off
//! is finished at the next start, before a window shows. Only GalleryCtrl's own folder is touched,
//! never the photo library.

use std::path::{Path, PathBuf};

use crate::data::{guard, lock, paths, settings};

fn marker() -> PathBuf {
    paths::files_dir().join("reset-started")
}

/// Makes a rename or removal in [dir] survive a power cut.
fn sync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

/// A reset was started and not finished.
pub fn pending() -> bool {
    marker().exists()
}

/// The right PIN was given after all (a reset that couldn't delete everything): what's left stays.
pub fn cancel() {
    if pending() {
        let _ = std::fs::remove_file(marker());
    }
}

/// Test builds: CTRL_TEST_RESET_KILL=<step> kills the app the hard way at that step.
fn test_kill(step: &str) {
    if crate::test_env("CTRL_TEST_RESET_KILL").as_deref() == Ok(step) {
        unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
    }
}

/// Deletes everything the lock protects, then turns the lock off. False: something couldn't be
/// deleted (or the start couldn't be written down); the lock is still on.
pub async fn run() -> bool {
    let m = marker();
    if guard::write_private(&m, b"1").is_err() {
        return false;
    }
    sync_dir(&paths::files_dir());
    test_kill("started");
    if !tokio::task::spawn_blocking(crate::media::vault::delete_all).await.unwrap_or(false) {
        return false;
    }
    test_kill("erased");
    settings::reset();
    if !lock::reset().await {
        return false;
    }
    crate::intact::forget(&paths::files_dir());
    test_kill("unlocked");
    let _ = std::fs::remove_file(&m);
    sync_dir(&paths::files_dir());
    crate::media::vault::open_again();
    true
}
