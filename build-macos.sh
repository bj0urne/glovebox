#!/bin/sh
# Builds Glovebox.app on a Mac and copies it to ~/Applications.
# Needs: Xcode command line tools (xcode-select --install) and Rust (https://rustup.rs).
set -e
cd "$(dirname "$0")"
if ! command -v cargo >/dev/null 2>&1; then
  echo "Rust is not installed. Install it with:"
  echo "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
  echo "then open a new terminal and run this script again."
  exit 1
fi
echo "Building (the first build takes 5-10 minutes)…"
cargo build --release --locked
APP=dist/Glovebox.app
rm -rf "$APP" icon.iconset
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" icon.iconset
cp target/release/glovebox "$APP/Contents/MacOS/Glovebox"
cp packaging/Info.plist "$APP/Contents/"
for s in 16 32 128 256 512; do
  sips -z $s $s packaging/glovebox.png --out icon.iconset/icon_${s}x${s}.png >/dev/null
  d=$((s*2)); [ $d -le 1024 ] && sips -z $d $d packaging/glovebox.png --out icon.iconset/icon_${s}x${s}@2x.png >/dev/null
done
# the small ones are drawn to fit the pixel grid, not shrunk
cp packaging/icons/16.png icon.iconset/icon_16x16.png
cp packaging/icons/32.png icon.iconset/icon_16x16@2x.png
cp packaging/icons/32.png icon.iconset/icon_32x32.png
cp packaging/icons/64.png icon.iconset/icon_32x32@2x.png
iconutil -c icns icon.iconset -o "$APP/Contents/Resources/Glovebox.icns"
rm -rf icon.iconset
codesign --force --deep --sign - "$APP" 2>/dev/null || true
mkdir -p "$HOME/Applications"
rm -rf "$HOME/Applications/Glovebox.app"
cp -R "$APP" "$HOME/Applications/"
echo "Done: Glovebox is in your Applications folder (~/Applications/Glovebox.app)."
