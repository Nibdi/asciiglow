# ASCII Glow on Linux: details

Back to the [README](../README.md).

## Requirements

A Wayland desktop: GNOME, or one whose compositor has layer shell
(`zwlr_layer_shell_v1`) and idle notify (`ext_idle_notifier_v1`), which covers
COSMIC, KDE Plasma and the wlroots desktops. `asciiglow --check` says whether
yours qualifies; `install.sh` runs the same check and stops if it does not.

## What the idle watcher does at first start

The idle watcher (`asciiglow --daemon`) starts at login. On COSMIC and GNOME,
the first time it runs it sets the desktop's screen-off time to match "Blank
after" (start delay plus run time, for example 5 + 30 = 35 min), so screen-off
does not cut the screensaver short. It does this once (a screen-off of "never"
is left alone) and shows a desktop notification saying so; the settings window
shows a note too. `install.sh` does the same while installing and says so.

On Omarchy, Omarchy's own shell runs its own idle screensaver and lock, which
would cover ASCII Glow. ASCII Glow turns Omarchy's screensaver off (its
`screensaver-off` toggle) and raises `idle.lock` in
`~/.config/omarchy/shell.json` to start delay plus run time. It raises it again
when you lengthen the times (it never lowers it), and puts both back on
uninstall. Tested on Omarchy 4.6.0.

Removing the package (or `./uninstall.sh`) puts the old screen-off time back
where it can (on Omarchy: its lock time and screensaver). If it cannot, run
`asciiglow --restore-screen-off` before removing, or set the time in your
desktop's settings.

systemd's `busctl` (installed on most systemd distributions) lets games and
some video players hold the screensaver off; without it only Wayland idle
inhibitors do.

## What was tested

| desktop | status |
|---|---|
| COSMIC | tested, daily use |
| GNOME 46 (Ubuntu 24.04) and GNOME 51 (Fedora 45) | tested (VM): GNOME mode, two monitors, idle start, held off by video and apps, closes on key press and mouse movement, lock, screen-off kept in step, settings window |
| KDE Plasma 6.8 | tested (VM): idle start, saver covers the screen, closes on input, locks on the logind lock request the saver sends |
| Omarchy (Hyprland) | Omarchy's own shell runs its own idle screensaver and lock, which would cover ASCII Glow. ASCII Glow turns Omarchy's screensaver off (its `screensaver-off` toggle) and raises `idle.lock` in `~/.config/omarchy/shell.json` to start delay plus run time, raises it again when you lengthen the times (it never lowers it), and puts both back on uninstall. Tested on Omarchy 4.6.0. |
| Hyprland 0.57 | tested (VM): idle start, saver covers the screen, closes on input |
| niri 26.04 | tested (VM): idle start, saver covers the screen, closes on input |
| Sway 1.9 | tested (nested session): support check, idle start, saver covers the screen |
| other wlroots desktops | should work, untested |
| X11 sessions (Xfce, Cinnamon, MATE, i3, Ubuntu on Xorg) | not supported |
| Windows 11 | tested: install/uninstall, three monitors with mixed scaling (100% and 300%), idle start, lock, wait time and lock set from the settings window; Windows 10 untested |

## GNOME mode

GNOME has no overlay layer for screensavers, so on GNOME ASCII Glow runs in
**GNOME mode**:

- It shows one fullscreen window per monitor instead of drawing over the
  desktop. Key presses and mouse movement still close it right away, and the
  watcher also closes it as soon as GNOME reports you are back.
- Idle time and "apps that keep the screen on" come from GNOME itself, so
  videos in Firefox and calls hold it off.
- GNOME's screen-off time (Settings > Power, "Screen Blank") is kept in step
  like on COSMIC.
- ASCII Glow never changes GNOME's automatic suspend. If suspend would start
  before the screensaver ends (common on laptops on battery), the settings
  window and `asciiglow --check` say so; raise it in Settings > Power.
- GNOME locks the screen when it blanks, so moving the screen-off time also
  moves GNOME's automatic lock (35 min with the defaults). Keep "Lock when the
  screensaver closes" on to lock the screen when the screensaver ends.
- Closing a window can count as activity for GNOME, which restarts the idle
  countdown.
- If Ubuntu shows a gear menu at login, pick "Ubuntu" (Wayland), not
  "Ubuntu on Xorg".

## Other desktops

Notes for desktops other than COSMIC and GNOME:

- **Screen-off and auto-lock:** only COSMIC's and GNOME's screen-off time (and Omarchy's lock, which is only raised) is changed
  automatically. Elsewhere, set your desktop's screen-off (and auto-lock, if
  any) to at least start delay plus run time (35 min with the defaults), or it
  cuts the screensaver short.
- **Start at login:** Sway, Hyprland and niri do not run autostart entries.
  Add the watcher to your config instead (with the package, drop the
  `~/.local/bin/` part: it is on your PATH):
  - Sway: `exec ~/.local/bin/asciiglow --daemon`
  - Hyprland (also Omarchy, if the watcher does not start after login):
    `exec-once = ~/.local/bin/asciiglow --daemon`
  - niri: `spawn-at-startup "sh" "-c" "~/.local/bin/asciiglow --daemon"`
- **Lock on close** runs `loginctl lock-session`. On Sway, Hyprland, Omarchy
  and niri this only locks if your idle tool (swayidle, hypridle) has a lock
  command for that event, e.g. `swayidle lock 'swaylock -f'`.

## Commands


| command | what it does |
|---|---|
| `asciiglow` | plays the folder in a normal window (F fullscreen, Space skip, Esc quit) |
| `asciiglow --settings` | settings window with live preview |
| `asciiglow --saver` | starts the screensaver now |
| `asciiglow --daemon` | the idle watcher (started at login) |
| `asciiglow --check` | says whether this desktop can run the screensaver |

## Cache and log

The cache folder is `~/.cache/asciiglow` on Linux and `%LOCALAPPDATA%\asciiglow`
on Windows. It holds `prepared-videos/` (the converted copies of your videos),
a `README.txt` that says what is what, and one log, `asciiglow.log`, from the
watcher and the saver (capped at 1 MB). Settings > Advanced shows the size of
both, with Clear cache (deletes only the prepared videos, they are made again
when needed), Open log and Clear log. Settings > About has the version, Check
for updates, links, credits and what is coming next.

## Updating

Settings checks GitHub for a new version when it opens and shows a dot on the
About tab. On .deb and .rpm installs the Update button there downloads the
package, checks it against its published checksum, and installs it after you
enter your password in the desktop's dialog (pkexec). It then restarts the idle
watcher and reopens Settings. If pkexec is missing or the install fails, the
message includes the `sudo apt install` or `sudo dnf install` command to run in
a terminal. The first version with this button has to be installed the old way,
and Arch and source installs are updated by hand (`git pull` and `makepkg -si`,
or rebuild).

If the machine has no usable GPU, the saver exits instead of showing a broken
screen.
