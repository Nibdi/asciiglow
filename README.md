<p align="center">
  <img src="assets/icon/asciiglow-256.png" width="128" alt="ASCII Glow icon: the letter A drawn with ASCII characters">
</p>

<h1 align="center">ASCII Glow</h1>

<p align="center">
  <b>A GPU-rendered ASCII art screensaver for Linux (Wayland) and Windows.</b><br>
  It turns your own videos and pictures into glowing ASCII art.
</p>

<p align="center">
  <img src="assets/readme/demo.gif" alt="ASCII Glow playing a flower, a jellyfish and ink in water as glowing ASCII characters">
</p>

Drop videos and pictures in a folder and ASCII Glow plays them as your
screensaver: every frame becomes coloured letters, digits and symbols, with a
soft bloom glow, drawn on the GPU. Clips of a bright subject on a dark
background (flowers, jellyfish, fire, fireworks, ink in water) look best.

- **Video to ASCII:** videos (MP4, WebM, MKV, MOV) and pictures (PNG, JPG,
  WebP, GIF). See [Videos and pictures](#videos-and-pictures) for limits and
  tips.
- **Glow and motion:** bloom glow, fades between clips, a slow drift.
- **Colour styles:** the clip's own colours (default), Green terminal, Amber
  CRT, Plain white, or a colour you pick (Settings > Look).
- **Built-in scenes:** Plasma, Fire and Falling code play between your clips,
  and on their own when the folder is empty. Each can be turned off in
  Settings > Motion.
- **Braille dots:** an opt-in look that draws each cell as 8 small dots for
  sharper outlines (Settings > Look).
- **Multi monitor:** animates the monitors you pick and blacks out the rest.
  With enough items, no two monitors show the same one at the same time.
- **Behaves like a screensaver:** starts after a set idle time, held off by
  playing videos and games, closes on any key, click or real mouse movement,
  can lock the screen when it closes.
- **Settings window** with a live preview and a one-line explanation per setting.
- **Update check:** the About tab in the settings tells you when a new version is out.
- **Light:** on Windows it used about 0.25% CPU while running (details in the
  [FAQ](#faq)).
- **Free and open source:** MIT licence, written in Rust.

Runs on Windows 10/11 and on Wayland desktops: COSMIC, GNOME, KDE Plasma,
Sway, Hyprland, niri and other wlroots desktops (not X11).

## Install on Windows

On Windows, ASCII Glow is a normal Windows screensaver (`.scr`): Windows
decides when it starts, holds it off for videos and games, and handles the
lock screen.

1. Download `asciiglow-windows.zip` from
   [Releases](https://github.com/Nibdi/asciiglow/releases) and unzip it.
2. Run `install.cmd`. If SmartScreen warns about an unknown app, click
   "More info", then "Run anyway". If Windows 11's Smart App Control blocks
   it, see the FAQ below.
3. Answer the prompts:
   - **ffmpeg:** needed for videos, pictures work without it. If it is
     missing, the installer offers to install it with winget. Saying no
     continues the install; videos are skipped until ffmpeg is there.
   - **Screensaver wait time:** minutes without input before it starts
     (suggested 5).
   - **Display off:** minutes before the display turns off (suggested wait
     time + 30 min of screensaver). Saving in ASCII Glow Settings later keeps
     this in step with "Blank after", unless you change it yourself in Windows.
   - **Lock screen:** whether closing the screensaver shows the lock screen
     (Enter keeps what you have now).

   For the times: Enter keeps the suggestion, a number sets it, 0 leaves it as
   is. The installer shows the current values first and lists every change at
   the end.
4. Put pictures and videos in `%USERPROFILE%\Pictures\Screensaver` (created by
   the installer; until it has files, the built-in example clips and scenes
   play, or only the scenes without ffmpeg).

It installs to `%LOCALAPPDATA%\Programs\asciiglow`, sets ASCII Glow as your
screensaver and adds "ASCII Glow Settings" to the Start menu. Wait time and
lock can be changed later in ASCII Glow Settings (Screensaver page), which
saves them into Windows' own screensaver settings, or in Windows' own dialog;
the settings window has a button that opens it.

**Uninstall:** run `uninstall.cmd`. It puts back the screensaver, wait time,
display-off time and lock setting from before install, but leaves any of them
you changed yourself since. Settings (`%APPDATA%\asciiglow`) and the cache and
log (`%LOCALAPPDATA%\asciiglow`) are kept.

**Build from source:** with Rust installed, `cargo build --release`, then run
`windows\install.cmd` (it picks up `target\release\asciiglow.exe`).

## Install on Linux

Needs a Wayland desktop: GNOME, or one whose compositor has layer shell
(`zwlr_layer_shell_v1`) and idle notify (`ext_idle_notifier_v1`), which covers
COSMIC, KDE Plasma and the wlroots desktops. ffmpeg is needed for videos (the
packages below pull it in). On Fedora, ffmpeg cannot play H.264
videos (most phone and web MP4s) until you install `openh264`
(`sudo dnf install openh264`); the built-in examples play either way. systemd's `busctl`
(installed on most systemd distributions) lets games and some video players hold
the screensaver off; without it only Wayland idle inhibitors do.

### Install from a package

Download the package for your distribution from
[Releases](https://github.com/Nibdi/asciiglow/releases/latest) and install it:

- **Ubuntu 22.04+, Debian 12+, Pop!_OS, Mint** (`.deb`):
  `sudo apt install ./asciiglow_*_amd64.deb`
- **Fedora 41+** (`.rpm`):
  `sudo dnf install ./asciiglow-*.x86_64.rpm`
- **openSUSE Tumbleweed** (`.rpm`, should work, untested):
  `sudo zypper install ./asciiglow-*.x86_64.rpm`

The `*` stands for the version, so make sure the package you downloaded is the
only matching file in that folder.

**Arch Linux, Manjaro, EndeavourOS, Omarchy:** the repo has an Arch package
recipe that repackages the release `.deb`, with ffmpeg as a dependency. Build
and install it with:

```sh
git clone https://github.com/Nibdi/asciiglow.git
cd asciiglow/packaging/aur
makepkg -si
```

It is not on the AUR yet. To update, run `git pull` in the clone and
`makepkg -si` again in `packaging/aur`. You also need the Vulkan driver for
your graphics card (`vulkan-radeon`, `vulkan-intel` or `nvidia-utils`), which
most desktops already have.

ffmpeg comes along as a dependency (on Fedora it is `ffmpeg-free`, so the
openh264 note above still applies). If you installed with `install.sh` before,
run its `uninstall.sh` first so the package version is used.

Then log out and back in (or run `asciiglow --daemon &`) to start the idle
watcher. On COSMIC and GNOME, the first time the watcher runs it sets the
desktop's screen-off time to match "Blank after" (so screen-off does not cut
the screensaver short); on Omarchy it turns off Omarchy's own screensaver and
raises Omarchy's lock instead (see the table below). It does this once (on
COSMIC and GNOME a screen-off of "never" is left alone) and shows a
desktop notification saying so; the settings window shows a note too. On
Hyprland, niri and Sway you still add `asciiglow --daemon` to your compositor
config (see the notes under [Supported desktops](#supported-desktops)).

Put pictures and videos in `~/Pictures/Screensaver` (the folder is a setting).

**Updating:** download the new package and install it the same way. The running
watcher switches to the new version at your next login. "Check for updates" in
the settings links to the release page.

**Remove:** `sudo apt remove asciiglow`, `sudo dnf remove asciiglow` or
`sudo pacman -R asciiglow-bin`. Removal
stops the watcher and puts the old screen-off time back where it can. If it
cannot, run `asciiglow --restore-screen-off` before removing, or set the time in
your desktop's settings. Settings (`~/.config/asciiglow`) and the video cache
(`~/.cache/asciiglow`) are kept.

### Build from source

Needs the Rust toolchain ([rustup](https://rustup.rs)) and ffmpeg.

```sh
git clone https://github.com/Nibdi/asciiglow.git
cd asciiglow
./install.sh
```

`install.sh` first checks that your desktop is supported and stops if not
(`asciiglow --check` does the same check). Then it builds the program, copies
it to `~/.local/bin/asciiglow`, adds "ASCII Glow Settings" to the app menu,
starts the idle watcher and adds it to autostart. On COSMIC and GNOME it also moves the
screen-off time to start delay plus run time (for example 5 + 30 = 35 min) so
screen-off does not cut the screensaver short, and says so while installing.
On Omarchy it turns off Omarchy's own screensaver and raises Omarchy's lock instead.

**Uninstall:** `./uninstall.sh` stops it, removes the program, icon, menu
entry and autostart entry, and on COSMIC, GNOME and Omarchy puts the screen-off time (on
Omarchy: its lock time and screensaver) back to what it was before install. Settings (`~/.config/asciiglow`) and the video cache
(`~/.cache/asciiglow`) are kept.

### Supported desktops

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

### Commands

| command | what it does |
|---|---|
| `asciiglow` | plays the folder in a normal window (F fullscreen, Space skip, Esc quit) |
| `asciiglow --settings` | settings window with live preview |
| `asciiglow --saver` | starts the screensaver now |
| `asciiglow --daemon` | the idle watcher (started at login) |
| `asciiglow --check` | says whether this desktop can run the screensaver |

### Cache and log

The cache folder is `~/.cache/asciiglow` on Linux and `%LOCALAPPDATA%\asciiglow`
on Windows. It holds `prepared-videos/` (the converted copies of your videos),
a `README.txt` that says what is what, and one log, `asciiglow.log`, from the
watcher and the saver (capped at 1 MB). Settings > Advanced shows the size of
both, with Clear cache (deletes only the prepared videos, they are made again
when needed), Open log and Clear log. Settings > About has the version, Check
for updates, links, credits and what is coming next.

If the machine has no usable GPU, the saver exits instead of showing a broken
screen.

## Videos and pictures

### What it reads

- **Videos:** `.mp4`, `.webm`, `.mkv` and `.mov`, decoded by ffmpeg, so any
  codec your ffmpeg can play inside those works (H.264, H.265, VP9, AV1...).
  On Fedora, H.264 needs `openh264` (see Install on Linux). Sound is ignored.
- **Pictures:** `.png`, `.jpg`/`.jpeg`, `.webp` and `.gif`. A GIF shows its
  first frame only, as a still picture. Phone photos are turned the right way
  up.
- Only files directly in the folder are used: subfolders and hidden files
  (names starting with `.`) are skipped. Other file types are ignored.

### What happens to a video

- **Only the first 60 seconds are used.** A longer video is cut there: the
  rest is never converted or played. Change the limit with "Max video length"
  in Settings > Advanced (5 s to 5 min).
- **It plays once, start to end, then the next item comes.** Videos are not
  looped. Black at the start (a fade-in from black) is skipped, so the clip
  starts on its first visible frame. A video that stays too dark for any
  letters is skipped.
- **It is converted once, in the background.** The first time a video comes
  up, ffmpeg converts it to letters at low priority, one video at a time;
  pictures, scenes and videos that are already converted play meanwhile. The
  converted copy is kept in the cache (`prepared-videos`), so later plays start
  right away.
- **Some changes convert it again:** editing, replacing, renaming or moving
  the file, a new screen size, or changing a setting that changes the letters (cell size,
  brightness threshold, characters, braille, framing, max length, frame rate).
- **The cache has a size limit** (2 GB by default, set in Settings >
  Advanced). When it is full, the videos played longest ago are dropped and
  converted again the next time they come up. Clear cache in Settings >
  Advanced empties it.
- **Frame rate:** 30 frames per second are taken from each video (Settings >
  Advanced, 5 to 60). Higher is smoother but makes bigger cache files and uses
  more memory while a clip plays.
- **Size and framing:** each frame is scaled down to the letter grid, which is
  about a third of the screen's width in pixels (640 pixels wide on a 1920
  wide screen with the default cell size). Videos that do not match the
  screen's shape get black bars; "Zoom to fill" (Settings > Framing, Auto by
  default) zooms in on narrower videos, such as portrait phone clips, when the
  picture reaches the side edges. A video whose first 60 frames (2 seconds at
  30 fps) fill more than 60% of the screen with letters is shrunk to 85% with faded edges, so it
  does not turn into a wall of characters (Settings > Framing, "Too-big").

### Pictures

A picture stays on screen for 12 seconds ("Picture hold" in Settings >
Advanced), the same as each built-in scene. Pictures are converted when they
come up and need no ffmpeg.

### Tips for good clips

- **A bright subject on a dark background:** flowers, jellyfish, fire,
  fireworks, ink or smoke in water, light trails, city lights at night. Dark
  areas stay empty, and that empty space is what makes the shapes stand out.
- **10 to 60 seconds,** with the best part at the start. For a long video, cut
  out the part you want instead of raising the length limit, for example 45
  seconds starting at 1:30:
  `ffmpeg -ss 1:30 -t 45 -i long.mp4 -an -c:v libx264 -crf 20 clip.mp4`
  (`-an` drops the sound, which is not used anyway).
- **720p or 1080p is plenty.** Frames are scaled down to the letter grid, so
  4K files only make the first conversion slower and the folder bigger.
- **Landscape, in the screen's shape,** fills the screen best. Portrait clips
  work, with black bars or zoomed in by "Zoom to fill".
- **Calm, slow motion** reads better than fast cuts and shaky camera work,
  where the letters change too quickly to follow.
- **Avoid bright, busy scenes** (a sunny street, a lit room): almost every cell
  gets a dense letter and the shapes get lost. Raising "Brightness threshold"
  in Settings > Look can help.
- Use the preview in the settings window to see how a look works before it
  plays as the screensaver.

## How it works

1. **Convert once:** each video is decoded with ffmpeg and turned into a grid
   of characters and colours: brighter cells get denser characters
   (` .:-=+*#%@`). The result is cached, so a clip is only converted the first
   time it plays. Pictures are converted directly.
2. **Draw live on the GPU:** every frame, the characters are drawn as textured
   quads with wgpu, then a bloom pass adds the glow. Fades, the slow drift and
   the transitions between clips are drawn live.
3. **Act like a screensaver:** on Linux it covers the screens with layer shell
   surfaces and starts on the compositor's idle notify (on GNOME: fullscreen
   windows, with idle time and inhibitors read from GNOME over D-Bus); on
   Windows it is a `.scr` that Windows starts itself.

Built with Rust, [wgpu](https://wgpu.rs), smithay-client-toolkit (Wayland) and
[egui](https://www.egui.rs) (settings window).

## FAQ

**Is the ASCII conversion real-time?**
The drawing is: glow, motion and transitions are rendered live on the GPU. The
video to ASCII conversion runs once per clip, in the background the first time
it plays, and is cached, which keeps the screensaver light.

**How heavy is it?**
Measured on Windows 11 (Ryzen 7 9800X3D, RTX 5070 Ti, three monitors with one
animated): about 0.25% CPU, 7 to 9% GPU and no network use (the only time it goes online is when you press Check for updates in the settings). Memory: 237 MB
working set (726 MB committed) and 842 MB of video memory, with full-screen
surfaces on all three monitors (one of them 4K). All of it stayed flat over the
whole run.

**What clips look good?**
A bright subject on a dark background. Busy, bright scenes fill the screen with
characters and lose their shape. The demo above uses free clips from Pexels.
For a good example of the look, National Geographic's
[Time-Lapse: Watch Flowers Bloom Before Your Eyes](https://www.youtube.com/watch?v=LjCzPp-MK48)
is full of shots that work well (it is not bundled, it is their video).

**Why does Windows warn about it or block it?**
Releases up to now are not code-signed. Free signing through the SignPath
Foundation is being set up (see the [Code signing policy](CODE_SIGNING_POLICY.md));
signed releases will open without the warning. SmartScreen lets you continue
with "More info", then "Run anyway". Smart App Control on Windows 11 has no
such button: an unsigned release only runs with Smart App Control turned off
(Windows Security, App & browser control), and Windows does not let you turn
it back on without resetting Windows. The source is all here, and the release
zip is built by GitHub Actions from this repository.

## Credits

- Demo GIF and example clips: free videos from Pexels by Ross Harrison, Magda
  Ehlers and cottonbro studio (details in
  [`assets/CREDITS.md`](assets/CREDITS.md)).
- Fonts: DejaVu Sans Mono, and the braille dots subset of DejaVu Sans
  ([`assets/DejaVu-LICENSE`](assets/DejaVu-LICENSE)).

## Code signing

[Code signing policy](CODE_SIGNING_POLICY.md). Free code signing provided by
[SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

## Licence

The code is released under the MIT licence (see [`LICENSE`](LICENSE)). The
bundled example clips, the demo GIF's clips and the font keep their own
licences, listed under Credits.
