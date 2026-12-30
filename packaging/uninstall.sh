#!/bin/sh
# Removes Glovebox completely: the app installed by install.sh, plus everything Glovebox
# has stored (settings and login, Spotify Soloist and its pairing, logs, caches).
#   ./uninstall.sh                  remove everything
#   ./uninstall.sh --keep-settings  remove the app and caches, keep settings, login and Soloist
keep=no
[ "$1" = "--keep-settings" ] && keep=yes

if pgrep -x glovebox >/dev/null 2>&1; then
    echo "Glovebox is running: quit it first, then run this again."
    exit 1
fi

# the app
rm -f ~/.local/bin/glovebox
rm -f ~/.local/share/applications/glovebox.desktop
for s in 16 24 32 48 64 512; do
    rm -f ~/.local/share/icons/hicolor/${s}x$s/apps/glovebox.png
    rmdir ~/.local/share/icons/hicolor/${s}x$s/apps ~/.local/share/icons/hicolor/${s}x$s 2>/dev/null || true
done
[ -f ~/.local/share/icons/hicolor/icon-theme.cache ] && gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor >/dev/null 2>&1 || true
update-desktop-database ~/.local/share/applications >/dev/null 2>&1 || true
# folders install.sh may have created: removed only if nothing else is in them
for d in ~/.local/share/icons/hicolor ~/.local/share/icons ~/.local/share/applications ~/.local/bin; do
    rmdir "$d" 2>/dev/null || true
done
echo "Removed the Glovebox app."

# everything Glovebox stored
config="${XDG_CONFIG_HOME:-$HOME/.config}/glovebox"   # settings, login, Soloist key
data="${XDG_DATA_HOME:-$HOME/.local/share}/glovebox"  # Soloist and its pairing, logs
cache="${XDG_CACHE_HOME:-$HOME/.cache}/glovebox"      # Soloist's audio cache, cover images
rm -rf "$cache"
if [ "$keep" = yes ]; then
    echo "Removed the caches. Kept your settings, login and Soloist in $config and $data."
else
    rm -rf "$config" "$data"
    echo "Removed all Glovebox settings, data and caches."
fi

if [ -x /usr/bin/glovebox ]; then
    echo "Note: the Glovebox .deb package is also installed. Remove it with: sudo apt remove glovebox"
fi
