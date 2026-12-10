#!/bin/sh
# Installs Glovebox for the current user (no root needed). Run it from the unpacked folder.
# To remove it again (and everything Glovebox has stored), run ./uninstall.sh
set -e
cd "$(dirname "$0")"
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/512x512/apps
install -m 755 glovebox ~/.local/bin/glovebox
install -m 644 glovebox.png ~/.local/share/icons/hicolor/512x512/apps/glovebox.png
sed "s|^Exec=glovebox|Exec=$HOME/.local/bin/glovebox|" glovebox.desktop > ~/.local/share/applications/glovebox.desktop
echo "Installed. Start Glovebox from your app menu, or run: ~/.local/bin/glovebox"
