// SPDX-License-Identifier: GPL-3.0-only
//! The vault key (Vault.kt's AndroidKeyStore key): 32 random bytes kept in the keyring
//! (gnome-keyring through org.freedesktop.secrets). It wraps every vault file's own key and
//! encrypts the vault's index; it never leaves the keyring and this process.
//!
//! A new key is only made when the keyring answered and has none; when the keyring can't be
//! reached (or is locked), there is no key for now and nothing is overwritten.

use std::sync::Mutex;

use rand::RngCore;

use super::guard::{self, Secret};

static KEY: Mutex<Option<[u8; 32]>> = Mutex::new(None);
/// One look-up (and at most one new key) at a time.
static GETTING: Mutex<()> = Mutex::new(());

/// The keyring answered, and has no vault key.
static NONE_THERE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The keyring was asked last without making a key, and it answered that it has none.
pub fn none_there() -> bool {
    NONE_THERE.load(std::sync::atomic::Ordering::SeqCst)
}

#[cfg(test)]
thread_local! {
    /// This test's keyring has no key (until one is made).
    pub static NO_KEY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Keyring items of test runs (GALLERYCTRL_TEST_KEYS) are kept apart from the real ones.
pub fn kind(k: &str) -> String {
    if crate::test_env_os("GALLERYCTRL_TEST_KEYS").is_some() || crate::test_mode() { format!("{k}-test") } else { k.to_string() }
}

/// Keyring calls give up after this: a keyring that never answers must not leave the app waiting for ever. Every step
/// has its own limit in guard.rs: 15 s for an answer, two minutes for the question about the keyring's password, so there
/// is time to type it. (15 s for all of it closed that question under who was still typing.)
const KEYRING_WAIT: std::time::Duration = std::time::Duration::from_secs(150);

enum Found {
    Key([u8; 32]),
    None,
    Error,
}

/// Runs `fut` to completion from any thread, on a runtime of its own: the shared one may have
/// every worker waiting on the keyring.
pub fn block<T: Send + 'static>(fut: impl std::future::Future<Output = T> + Send + 'static) -> T {
    std::thread::spawn(move || tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime").block_on(fut)).join().expect("keyring thread")
}

/// The keyring item, through the series' one keyring function. None: no answer in time, or it refused.
async fn keyring(what: Secret) -> Option<Option<Vec<u8>>> {
    tokio::time::timeout(KEYRING_WAIT, guard::keyring(crate::APP_ID, &kind("vault-key"), what)).await.ok()?.ok()
}

async fn fetch() -> Found {
    match keyring(Secret::GetKey).await {
        Some(Some(s)) => <[u8; 32]>::try_from(&s[..]).map(Found::Key).unwrap_or(Found::Error),
        Some(None) => Found::None,
        None => Found::Error,
    }
}

/// Never in the place of a key that is there (the caller reads it back).
async fn store(key: [u8; 32]) -> bool {
    keyring(Secret::PutNew { label: "GalleryCtrl vault key".into(), value: key.to_vec() }).await.is_some()
}

/// The vault key; with [create], one is made when the keyring has none. Call off the main thread.
pub fn get(create: bool) -> Option<[u8; 32]> {
    // Unit tests never touch the keyring.
    #[cfg(test)]
    if cfg!(test) {
        if create {
            NO_KEY.set(false);
        }
        return (!NO_KEY.get()).then_some([9u8; 32]);
    }
    let _one_at_a_time = GETTING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = *KEY.lock().unwrap() {
        return Some(k);
    }
    let found = block(fetch());
    NONE_THERE.store(matches!(found, Found::None), std::sync::atomic::Ordering::SeqCst);
    let key = match found {
        Found::Key(k) => Some(k),
        Found::None if create => {
            let mut k = [0u8; 32];
            rand::thread_rng().fill_bytes(&mut k);
            // Only used once it's safely in the keyring.
            if block(store(k)) && matches!(block(fetch()), Found::Key(x) if x == k) { Some(k) } else { None }
        }
        _ => None,
    };
    if let Some(k) = key {
        *KEY.lock().unwrap() = Some(k);
    }
    key
}

/// Deletes the key ("Forgot PIN?" deletes the vault): what's left on disk can't be decrypted.
pub fn delete() {
    if cfg!(test) {
        return;
    }
    let _one_at_a_time = GETTING.lock().unwrap_or_else(|e| e.into_inner());
    *KEY.lock().unwrap() = None;
    block(async {
        let _ = keyring(Secret::Delete).await;
    });
}
