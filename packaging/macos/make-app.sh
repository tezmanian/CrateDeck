#!/bin/sh
# Build CrateDeck.app without extra tools (alternative: `cargo bundle --release`,
# configured in Cargo.toml under [package.metadata.bundle]).
set -eu
here=$(cd "$(dirname "$0")/../.." && pwd)
cd "$here"
cargo build --release
app=target/release/CrateDeck.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/cratedeck "$app/Contents/MacOS/cratedeck"
cp assets/branding/cratedeck.icns "$app/Contents/Resources/cratedeck.icns"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"
echo "Fertig: $app"
