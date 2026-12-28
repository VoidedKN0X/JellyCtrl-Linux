#!/bin/sh
# Builds the phone release tarball: JellyCtrl-Linux-<version>-aarch64-alpine.tar.gz
# (jellyctrl, icon, desktop entry, install.sh).
set -eu
cd "$(dirname "$0")/.."
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
sh scripts/build-phone.sh --release
R=target/release-pkg/JellyCtrl-Linux-$V-aarch64-alpine
rm -rf "$R"; mkdir -p "$R"
cp target/aarch64-unknown-linux-musl/release/jellyctrl "$R/"
cp data/com.vknxworks.JellyCtrl.desktop data/com.vknxworks.JellyCtrl.metainfo.xml data/icons/com.vknxworks.JellyCtrl.png LICENSE "$R/"
cat > "$R/install.sh" <<'INST'
#!/bin/sh
# Installs JellyCtrl for the current user (no root). Run on the phone:  sh install.sh
# Needs: gtk4.0 libadwaita gnome-keyring (gst-plugins-good, gst-plugins-bad, gst-libav and gst-plugins-rs-gtk4 for playback)
#   sudo apk add gtk4.0 libadwaita gnome-keyring gst-plugins-good gst-plugins-bad gst-libav gst-plugins-rs-gtk4
set -eu
cd "$(dirname "$0")"
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
install -m 755 jellyctrl ~/.local/bin/
sed "s#^Exec=jellyctrl#Exec=$HOME/.local/bin/jellyctrl#" com.vknxworks.JellyCtrl.desktop > ~/.local/share/applications/com.vknxworks.JellyCtrl.desktop
install -m 644 com.vknxworks.JellyCtrl.png ~/.local/share/icons/hicolor/256x256/apps/
pkill -x jellyctrl 2>/dev/null || true
for m in x-scheme-handler/jellyctrl; do xdg-mime default com.vknxworks.JellyCtrl.desktop $m 2>/dev/null || true; done
echo "JellyCtrl installed. Open it from the app grid."
INST
chmod +x "$R/install.sh"
tar -czf "$R.tar.gz" -C target/release-pkg "$(basename "$R")"
sha256sum "$R.tar.gz" | sed 's# .*/#  #' > "$R.tar.gz.sha256"
echo "$R.tar.gz"
