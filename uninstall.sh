#!/usr/bin/env bash
# Remove ASCII Glow for the current user (and restore COSMIC's, GNOME's or
# Omarchy's screen-off settings if install changed them).
set -euo pipefail

BIN="$HOME/.local/bin/asciiglow"
APPS="$HOME/.local/share/applications"
AUTOSTART="$HOME/.config/autostart"
CACHE="$HOME/.cache/asciiglow"
ICON="$HOME/.local/share/icons/hicolor/256x256/apps/asciiglow.png"

stop() {
    local pidfile="$CACHE/$1.pid" pid
    [ -f "$pidfile" ] || return 0
    pid=$(cat "$pidfile")
    if [ -r "/proc/$pid/cmdline" ] && tr '\0' ' ' < "/proc/$pid/cmdline" | grep -q -- "asciiglow --$1"; then
        kill "$pid" 2>/dev/null || true
        for _ in 1 2 3 4 5 6 7 8 9 10; do
            [ -e "/proc/$pid" ] || break
            sleep 0.2
        done
    fi
    rm -f "$pidfile"
}

stop daemon
stop saver

if [ -x "$BIN" ]; then
    "$BIN" --restore-screen-off
else
    echo "asciiglow is not installed in $BIN; screen-off left as it is."
fi
# The program is going away, so forget the once-only setup too: a later install
# (or the package) takes over screen-off again on its first run.
rm -f "$HOME/.local/share/asciiglow/screen-off-setup-done"

rm -f "$BIN" "$ICON" "$APPS/asciiglow-settings.desktop" "$AUTOSTART/asciiglow-daemon.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" 2>/dev/null || true

echo "Removed ASCII Glow."
echo "Kept your settings in $HOME/.config/asciiglow and the video cache in $CACHE; delete them by hand if you like."
