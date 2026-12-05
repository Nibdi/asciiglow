#!/usr/bin/env bash
# Install ASCII Glow for the current user (no sudo).
set -euo pipefail
cd "$(dirname "$0")"

BIN="$HOME/.local/bin/asciiglow"
APPS="$HOME/.local/share/applications"
AUTOSTART="$HOME/.config/autostart"
CACHE="$HOME/.cache/asciiglow"
ICON="$HOME/.local/share/icons/hicolor/256x256/apps/asciiglow.png"

# Stop a running copy, found by the pid file it wrote, only if that pid is
# still this mode (a stale pid may now belong to another program, or to an
# open settings window).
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

if ! command -v cargo >/dev/null && [ -f "$HOME/.cargo/env" ]; then
    # shellcheck disable=SC1091
    . "$HOME/.cargo/env"
fi
echo "Building..."
cargo build --release --quiet

# Stop here on desktops that cannot run it (X11, or neither layer shell nor GNOME), before touching anything.
# Its notes (such as GNOME suspending before the screensaver ends) are shown.
check=$(target/release/asciiglow --check) || { [ -n "$check" ] && echo "$check"; exit 1; }
echo "$check" | grep -v '^Supported' || true

stop daemon
stop saver
mkdir -p "$(dirname "$BIN")" "$APPS" "$AUTOSTART" "$CACHE" "$(dirname "$ICON")"
rm -f "$BIN"
cp target/release/asciiglow "$BIN"
cp assets/icon/asciiglow-256.png "$ICON"
sed "s|@BIN@|$BIN|" packaging/asciiglow-settings.desktop > "$APPS/asciiglow-settings.desktop"
sed "s|@BIN@|$BIN|" packaging/asciiglow-daemon.desktop > "$AUTOSTART/asciiglow-daemon.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" 2>/dev/null || true

"$BIN" --install-screen-off

# The program writes its own log ($CACHE/asciiglow.log); older installs
# redirected the daemon into daemon.log.
rm -f "$CACHE/daemon.log"

# Start it as its own user service: a process started from a terminal is
# stopped when that terminal window closes.
if command -v systemd-run >/dev/null && systemd-run --user --quiet --collect \
    "$BIN" --daemon 2>/dev/null; then
    :
else
    setsid -f "$BIN" --daemon > /dev/null 2>&1 < /dev/null
fi
echo "Installed $BIN"
echo "The screensaver watcher is running. Settings: ASCII Glow Settings in the app menu."
case "${XDG_CURRENT_DESKTOP:-}" in
    *sway*|*Hyprland*|*niri*)
        echo "This desktop does not run autostart entries: add \"$BIN --daemon\" to its config to start it at login (see README)." ;;
    *)
        echo "It starts at login." ;;
esac
