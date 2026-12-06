#!/bin/sh
# Install CrateDeck (binary, desktop entry, icons) into a prefix.
#
# From the source tree:     cargo build --release && packaging/linux/install.sh [PREFIX] [DESTDIR]
# From a release tarball:   ./install.sh [PREFIX]
#
# PREFIX defaults to ~/.local; DESTDIR is for package builds.
set -eu
dir=$(cd "$(dirname "$0")" && pwd)
prefix=${1:-"$HOME/.local"}
dest=${2:-}
root="$dest$prefix"

if [ -x "$dir/cratedeck" ]; then
  # Release tarball: everything lies next to this script.
  bin="$dir/cratedeck"
  desktop="$dir/cratedeck.desktop"
  rules="$dir/70-cratedeck-hid.rules"
  icons="$dir/icons"
  svg="$dir/icons/cratedeck-icon.svg"
else
  # Source tree: packaging/linux/install.sh
  src=$(cd "$dir/../.." && pwd)
  bin="$src/target/release/cratedeck"
  desktop="$src/packaging/linux/cratedeck.desktop"
  rules="$src/packaging/linux/70-cratedeck-hid.rules"
  icons="$src/assets/branding/png"
  svg="$src/assets/branding/cratedeck-icon.svg"
fi

install -Dm755 "$bin" "$root/bin/cratedeck"
install -Dm644 "$desktop" "$root/share/applications/cratedeck.desktop"
install -Dm644 "$rules" "$root/share/cratedeck/70-cratedeck-hid.rules"
for s in 16 24 32 48 64 128 256 512; do
  install -Dm644 "$icons/cratedeck-icon-$s.png" \
    "$root/share/icons/hicolor/${s}x${s}/apps/cratedeck.png"
done
install -Dm644 "$svg" "$root/share/icons/hicolor/scalable/apps/cratedeck.svg"
command -v gtk-update-icon-cache >/dev/null 2>&1 && \
  gtk-update-icon-cache -q -t "$root/share/icons/hicolor" || true
echo "CrateDeck installed to $root"
echo "HID controllers (Traktor Kontrol …): see $root/share/cratedeck/70-cratedeck-hid.rules and docs/hid.md"
