#!/bin/sh
# Install CrateDeck (binary, desktop entry, icons) into a prefix.
#   cargo build --release && packaging/linux/install.sh [PREFIX] [DESTDIR]
# PREFIX defaults to ~/.local; DESTDIR is for package builds.
set -eu
here=$(cd "$(dirname "$0")/../.." && pwd)
prefix=${1:-"$HOME/.local"}
dest=${2:-}
root="$dest$prefix"
install -Dm755 "$here/target/release/cratedeck" "$root/bin/cratedeck"
install -Dm644 "$here/packaging/linux/cratedeck.desktop" "$root/share/applications/cratedeck.desktop"
for s in 16 24 32 48 64 128 256 512; do
  install -Dm644 "$here/assets/branding/png/cratedeck-icon-$s.png" \
    "$root/share/icons/hicolor/${s}x${s}/apps/cratedeck.png"
done
install -Dm644 "$here/assets/branding/cratedeck-icon.svg" \
  "$root/share/icons/hicolor/scalable/apps/cratedeck.svg"
command -v gtk-update-icon-cache >/dev/null 2>&1 && \
  gtk-update-icon-cache -q -t "$root/share/icons/hicolor" || true
echo "CrateDeck installiert nach $root"
