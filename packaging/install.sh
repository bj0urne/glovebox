#!/bin/sh
# Installs Glovebox for the current user (no root needed). Run it from the unpacked folder.
# To remove it again (and everything Glovebox has stored), run ./uninstall.sh
set -e
cd "$(dirname "$0")"
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/512x512/apps
install -m 755 glovebox ~/.local/bin/glovebox
install -m 644 glovebox.png ~/.local/share/icons/hicolor/512x512/apps/glovebox.png
for s in 16 24 32 48 64; do
    mkdir -p ~/.local/share/icons/hicolor/${s}x$s/apps
    install -m 644 icons/$s.png ~/.local/share/icons/hicolor/${s}x$s/apps/glovebox.png
done
sed "s|^Exec=glovebox|Exec=$HOME/.local/bin/glovebox|" glovebox.desktop > ~/.local/share/applications/glovebox.desktop
# refresh the icon and app-menu caches (only ones that already exist), so the icon shows without logging out
[ -f ~/.local/share/icons/hicolor/icon-theme.cache ] && gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor >/dev/null 2>&1 || true
update-desktop-database ~/.local/share/applications >/dev/null 2>&1 || true
echo "Installed. Start Glovebox from your app menu, or run: ~/.local/bin/glovebox"
