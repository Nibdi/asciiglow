# Videos and pictures

Back to the [README](../README.md).


## What it reads

- **Videos:** `.mp4`, `.webm`, `.mkv` and `.mov`, decoded by ffmpeg, so any
  codec your ffmpeg can play inside those works (H.264, H.265, VP9, AV1...).
  On Fedora, H.264 needs `openh264` (see [Install on Linux](../README.md#install-on-linux)). Sound is ignored.
- **Pictures:** `.png`, `.jpg`/`.jpeg`, `.webp` and `.gif`. A GIF shows its
  first frame only, as a still picture. Phone photos are turned the right way
  up.
- Only files directly in the folder are used: subfolders and hidden files
  (names starting with `.`) are skipped. Other file types are ignored.

## What happens to a video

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

## Pictures

A picture stays on screen for 12 seconds ("Picture hold" in Settings >
Advanced), the same as each built-in scene. Pictures are converted when they
come up and need no ffmpeg.

## Tips for good clips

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
