#!/bin/sh
# Builds the phone release tarball: GalleryCtrl-Linux-<version>-aarch64-alpine.tar.gz
# (galleryctrl, icon, desktop entry, install.sh).
set -eu
cd "$(dirname "$0")/.."
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
sh scripts/build-phone.sh --release
R=target/release-pkg/GalleryCtrl-Linux-$V-aarch64-alpine
rm -rf "$R"; mkdir -p "$R"
cp target/aarch64-unknown-linux-musl/release/galleryctrl "$R/"
cp data/com.vknxworks.GalleryCtrl.desktop data/com.vknxworks.GalleryCtrl.metainfo.xml data/icons/com.vknxworks.GalleryCtrl.png LICENSE "$R/"
cat > "$R/install.sh" <<'INST'
#!/bin/sh
# Installs GalleryCtrl for the current user (no root). Run on the phone:  sh install.sh
# Needs GTK, libadwaita, the keyring, glycin's image loaders and GStreamer:
#   sudo apk add gtk4.0 libadwaita gnome-keyring glycin-loaders-all gst-plugins-base gst-plugins-good gst-plugins-rs-gtk4 gst-libav
set -eu
cd "$(dirname "$0")"
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
install -m 755 galleryctrl ~/.local/bin/galleryctrl.new && mv -f ~/.local/bin/galleryctrl.new ~/.local/bin/galleryctrl
sed "s#^Exec=galleryctrl#Exec=$HOME/.local/bin/galleryctrl#" com.vknxworks.GalleryCtrl.desktop > ~/.local/share/applications/com.vknxworks.GalleryCtrl.desktop
install -m 644 com.vknxworks.GalleryCtrl.png ~/.local/share/icons/hicolor/256x256/apps/
pkill -x galleryctrl 2>/dev/null || true
update-desktop-database -q ~/.local/share/applications 2>/dev/null || true
gtk4-update-icon-cache -q -t -f ~/.local/share/icons/hicolor 2>/dev/null || true
echo "GalleryCtrl installed. Open it from the app grid."
INST
chmod +x "$R/install.sh"
tar -czf "$R.tar.gz" -C target/release-pkg "$(basename "$R")"
sha256sum "$R.tar.gz" | sed 's# .*/#  #' > "$R.tar.gz.sha256"
echo "$R.tar.gz"
