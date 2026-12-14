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
- **Updates:** the settings check for a new version when they open and show a dot on
  the About tab. On Windows and for .deb and .rpm installs, the update installs
  from there.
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
   it, see the [FAQ](#faq).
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
4. Put pictures and videos in `%USERPROFILE%\Pictures\Screensaver`. Until it
   has files, the built-in example clips and scenes play (only the scenes
   without ffmpeg).

It installs to `%LOCALAPPDATA%\Programs\asciiglow` and adds "ASCII Glow
Settings" to the Start menu. The wait time and lock can be
changed later on its Screensaver page, which saves them into Windows' own
screensaver settings.

**Updating:** the settings check for a new version when they open and show a
dot on the About tab. Press Update there; it downloads the new version,
checks it, replaces the files and reopens the settings. The first version that
has this button has to be installed the old way (run `install.cmd` from the
new zip).

**Uninstall:** run `uninstall.cmd`. It puts back the screensaver, wait time,
display-off time and lock setting from before install, but leaves any of them
you changed yourself since. Settings (`%APPDATA%\asciiglow`) and the cache and
log (`%LOCALAPPDATA%\asciiglow`) are kept.

**Build from source:** with Rust installed, `cargo build --release`, then run
`windows\install.cmd` (it picks up `target\release\asciiglow.exe`).

## Install on Linux

Needs a Wayland desktop (see [Supported desktops](#supported-desktops)) and
ffmpeg for videos (the packages pull it in). On Fedora, ffmpeg cannot play
H.264 videos (most phone and web MP4s) until you install `openh264`
(`sudo dnf install openh264`), as Fedora's ffmpeg is `ffmpeg-free`; the
built-in examples play either way.

### Install from a package

Download the package for your distribution from
[Releases](https://github.com/Nibdi/asciiglow/releases/latest) and install it:

- **Ubuntu 22.04+, Debian 12+, Pop!_OS, Mint** (`.deb`):
  `sudo apt install ./asciiglow_*_amd64.deb`
- **Fedora 41+** (`.rpm`):
  `sudo dnf install ./asciiglow-*.x86_64.rpm`
- **openSUSE Tumbleweed** (`.rpm`, should work, untested):
  `sudo zypper install ./asciiglow-*.x86_64.rpm`
- **Arch Linux, Manjaro, EndeavourOS, Omarchy:** not on the AUR yet; build the
  package from the recipe in this repo (it repackages the release `.deb`):

  ```sh
  git clone https://github.com/Nibdi/asciiglow.git
  cd asciiglow/packaging/aur
  makepkg -si
  ```

  You also need the Vulkan driver for your graphics card (`vulkan-radeon`,
  `vulkan-intel` or `nvidia-utils`), which most desktops already have.

The `*` stands for the version, so make sure the package you downloaded is the
only matching file in that folder. If you installed with `install.sh` before,
run its `uninstall.sh` first.

Then log out and back in (or run `asciiglow --daemon &`) to start the idle
watcher. On COSMIC, GNOME and Omarchy it adjusts the desktop's screen-off (or
Omarchy's own screensaver and lock) once so they do not cut the screensaver
short, and tells you so ([details](guide/linux.md#what-the-idle-watcher-does-at-first-start)).
On Sway, Hyprland and niri, add the watcher to your compositor config
([how](guide/linux.md#other-desktops)).

Put pictures and videos in `~/Pictures/Screensaver` (the folder is a setting).

**Updating:** the settings check GitHub for a new version when they open and
show a dot on the About tab. For .deb and .rpm installs, press Update there and
enter your password in the desktop's dialog; it installs the package and
restarts the watcher. The first version that has this button has to be
installed the old way (download the package and install it as above). Arch
(`git pull` in the clone, then `makepkg -si` again) and source installs update
as before, and "Check for updates" links to the release page.

**Remove:** `sudo apt remove asciiglow`, `sudo dnf remove asciiglow` or
`sudo pacman -R asciiglow-bin`. It puts the old screen-off time back where it
can. Settings (`~/.config/asciiglow`) and the video cache (`~/.cache/asciiglow`)
are kept.

### Build from source

Needs the Rust toolchain ([rustup](https://rustup.rs)) and ffmpeg.

```sh
git clone https://github.com/Nibdi/asciiglow.git
cd asciiglow
./install.sh
```

`install.sh` checks that your desktop is supported, builds the program, copies
it to `~/.local/bin/asciiglow`, adds "ASCII Glow Settings" to the app menu and
starts the idle watcher at login. `./uninstall.sh` removes it again and puts
the screen-off time back. Settings and the video cache are kept.

### Supported desktops

| desktop | status |
|---|---|
| COSMIC | tested, daily use |
| GNOME 46 (Ubuntu 24.04), GNOME 51 (Fedora 45) | tested (VM), runs in [GNOME mode](guide/linux.md#gnome-mode) |
| KDE Plasma 6.8 | tested (VM) |
| Omarchy 4.6 (Hyprland) | tested (VM), [takes over Omarchy's screensaver](guide/linux.md#what-the-idle-watcher-does-at-first-start) |
| Hyprland 0.57, niri 26.04 | tested (VM) |
| Sway 1.9 | tested (nested session) |
| other wlroots desktops | should work, untested |
| X11 sessions (Xfce, Cinnamon, MATE, i3, Ubuntu on Xorg) | not supported |
| Windows 11 | tested, including three monitors with mixed scaling; Windows 10 untested |

More for Linux (GNOME mode, other desktops, commands, cache and log):
[guide/linux.md](guide/linux.md).

## Videos and pictures

Videos (`.mp4`, `.webm`, `.mkv`, `.mov`) and pictures (`.png`, `.jpg`,
`.webp`, `.gif`) go straight in the folder; subfolders are not read.

- **Only the first 60 seconds of a video are used** (change it with "Max video
  length" in Settings > Advanced, up to 5 min). Each video plays once, then
  the next item comes.
- **Each video is converted once,** in the background the first time it comes
  up, and kept in a cache (2 GB by default).
- **What looks best:** a bright subject on a dark background (flowers,
  jellyfish, fire, ink in water), 10 to 60 seconds long, 720p or 1080p.

Everything about formats, length, framing, the cache and good clips:
[guide/videos.md](guide/videos.md).

## How it works

1. **Convert once:** each video is decoded with ffmpeg and turned into a grid
   of characters and colours: brighter cells get denser characters
   (` .:-=+*#%@`). The result is cached.
2. **Draw live on the GPU:** every frame, the characters are drawn with wgpu,
   then a bloom pass adds the glow. Fades, drift and transitions are live.
3. **Act like a screensaver:** on Linux it covers the screens with layer shell
   surfaces and starts on the compositor's idle notify (on GNOME: fullscreen
   windows, idle time read from GNOME); on Windows it is a `.scr` that Windows
   starts itself.

Built with Rust, [wgpu](https://wgpu.rs), smithay-client-toolkit (Wayland) and
[egui](https://www.egui.rs) (settings window).

## FAQ

**Is the ASCII conversion real-time?**
The drawing is: glow, motion and transitions are rendered live on the GPU. The
video to ASCII conversion runs once per clip, in the background the first time
it plays, and is cached, which keeps the screensaver light.

**How heavy is it?**
Measured on Windows 11 (Ryzen 7 9800X3D, RTX 5070 Ti, three monitors with one
animated): about 0.25% CPU, 7 to 9% GPU and no network use while it runs (it only goes online when the settings open or when you press Check for updates, to ask GitHub for the latest version, and when you press Update). Memory: 237 MB
working set (726 MB committed) and 842 MB of video memory, with full-screen
surfaces on all three monitors (one of them 4K). All of it stayed flat over the
whole run.

**What clips look good?**
A bright subject on a dark background; busy, bright scenes fill the screen
with characters and lose their shape. National Geographic's
[Time-Lapse: Watch Flowers Bloom Before Your Eyes](https://www.youtube.com/watch?v=LjCzPp-MK48)
is full of shots that work well (it is not bundled, it is their video). More
tips in [guide/videos.md](guide/videos.md#tips-for-good-clips).

**Why does Windows warn about it or block it?**
Windows releases are code-signed from version 0.5.2. On a Windows 11 test PC
with Smart App Control on, 0.5.2 downloaded and installed without any warnings.
The certificate is new though, so Windows may still warn on some PCs.
SmartScreen lets you continue with "More info", then "Run anyway". Smart App
Control has no such button: if it blocks ASCII Glow, the only way around it is to
turn it off (Windows Security, App & browser control), and Windows may not let
you turn it back on without resetting Windows. The source is all here, and the
release zip is built by GitHub Actions from this repository
([Code signing policy](CODE_SIGNING_POLICY.md)).

## Credits

- Demo GIF and example clips: free videos from Pexels by Ross Harrison, Magda
  Ehlers and cottonbro studio (details in
  [`assets/CREDITS.md`](assets/CREDITS.md)).
- Fonts: DejaVu Sans Mono, and the braille dots subset of DejaVu Sans
  ([`assets/DejaVu-LICENSE`](assets/DejaVu-LICENSE)).

## Licence

The code is released under the MIT licence (see [`LICENSE`](LICENSE)). The
bundled example clips, the demo GIF's clips and the font keep their own
licences, listed under Credits.
