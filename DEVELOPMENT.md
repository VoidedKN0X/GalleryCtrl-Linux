# GalleryCtrl for Linux phones: development

Building, testing and the test hooks. What the app does and how to install it: [README.md](README.md).

Test hooks (every `*_TEST*` variable, screen hooks, test-only options, frame measurements,
`CTRL_BLUR*`) exist only in builds with the `testhooks` cargo feature, which is off by default and
never used by `scripts/build-phone.sh --release` or `scripts/make-release.sh`:
`scripts/build-phone.sh --profile phonetest --features testhooks`, `cargo test --features testhooks`.

## Build

On a PC, cross-compiled for the phone (nothing is built on the phone):

```sh
scripts/make-sysroot.sh                          # once: the phone's libraries (Alpine aarch64)
scripts/build-phone.sh --release                 # cross-build for the phone
scripts/make-release.sh                          # the release tarball
PHONE=user@172.16.42.1 scripts/install-phone.sh  # build and install into the phone's ~/.local
cargo test                                       # the unit tests (vault format, duplicates, dates, …)
python3 -I scripts/make-test-library.py /tmp/gc-lib   # a synthetic library (no real photos)
GALLERYCTRL_TEST_LIB=/tmp/gc-lib cargo test -- --test-threads=1  # also end to end on it
python3 -I scripts/i18n.py table . <android-res> # the translation tables from the Android app's strings
sh scripts/gresource.sh                          # the resource list after adding an icon
```

For checking on a device: `GALLERYCTRL_DATA=<dir>` keeps the vault, favourites, settings and lock state
in a test folder, `GALLERYCTRL_LIBRARY=<dir>[:<dir>…]` reads the library from those folders instead of
Pictures and Videos, `GALLERYCTRL_TEST_KEYS=1` keeps keyring items apart from the real ones, `GALLERYCTRL_TEST=1` does that
too and runs as its own app (`com.vknxworks.GalleryCtrl.Test`) next to a GalleryCtrl that's already open,
`GALLERYCTRL_TAB=albums` and `GALLERYCTRL_PAGE=you|settings|vault|duplicates|storage|onthisday|search|
favourites|videos|lockon|lockoff|view:<n>|view:<n>:info` open a screen directly. Point `XDG_CACHE_HOME`
somewhere else to keep test thumbnails out of the real thumbnail store. `GALLERYCTRL_TEST_FRAMES=12` scrolls the visible
grid for 4 s after 12 s and prints the frame times (`CTRL_BLUR=0` turns the blur behind the tab bar off,
`CTRL_BLUR_RADIUS=<dp>` changes its radius).

### Long runs and large text (test builds)

`GALLERYCTRL_TEST_SOAK=5` goes back to the first screen and opens the next tab or screen every 5 s, round and
round (`GALLERYCTRL_TEST_SOAK_ONLY=a,b` only those steps; `blank` is a plain page to compare with), to watch
memory, threads and file descriptors over 10 minutes. `GALLERYCTRL_TEST_FONT=1.25` or `CTRL_FONT_SCALE=1.25`
scales text like the system's text size and prints `TEST overflow` lines for anything wider than the
window. `CTRL_TEST_RELEASE=1` reports whether closed screens are freed (release.rs; `=0` keeps their
handlers).

## Releases

Releases are built by GitHub Actions, not on the PC (`.github/workflows/ci.yml`): bump `version` in
`Cargo.toml`, write the release note as the commit message's body, push to main. The tests run first;
then `scripts/make-release.sh` builds the tarball natively on aarch64 in Alpine edge, and the release is
published with the tarball, its SHA-256 and a build attestation.
