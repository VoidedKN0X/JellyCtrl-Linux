#!/bin/sh
# Build JellyCtrl for the phone here, then install it into the phone user's ~/.local
# (no root needed): binary, app-grid entry and icon.
#   PHONE=user@172.16.42.1 scripts/install-phone.sh
set -eu
cd "$(dirname "$0")/.."
PHONE="${PHONE:-user@172.16.42.1}"
SSH_OPTS="${SSH_OPTS:-}"
sh scripts/build-phone.sh --release
tar -cf - -C target/aarch64-unknown-linux-musl/release jellyctrl -C "$PWD/data" com.vknxworks.JellyCtrl.desktop -C "$PWD/data/icons" com.vknxworks.JellyCtrl.png |
ssh $SSH_OPTS "$PHONE" 'set -e
  d=$(mktemp -d); tar -xf - -C "$d"
  mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
  # Swapped in with a rename: a running JellyCtrl keeps its old binary and is not stopped; the
  # new one is used from the next start.
  install -m 755 "$d/jellyctrl" ~/.local/bin/.jellyctrl.new && mv -f ~/.local/bin/.jellyctrl.new ~/.local/bin/jellyctrl
  sed "s#^Exec=jellyctrl#Exec=$HOME/.local/bin/jellyctrl#" "$d/com.vknxworks.JellyCtrl.desktop" > ~/.local/share/applications/com.vknxworks.JellyCtrl.desktop
  install -m 644 "$d/com.vknxworks.JellyCtrl.png" ~/.local/share/icons/hicolor/256x256/apps/
  rm -rf "$d"
  gtk4-update-icon-cache -q -t -f ~/.local/share/icons/hicolor 2>/dev/null || true
  update-desktop-database -q ~/.local/share/applications 2>/dev/null || true
  for m in x-scheme-handler/jellyctrl; do xdg-mime default com.vknxworks.JellyCtrl.desktop $m 2>/dev/null || true; done
  echo "installed: ~/.local/bin/jellyctrl"'
