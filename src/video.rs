//! Video to grid frames via an ffmpeg subprocess, and a background converter
//! that fills the cache one video at a time at low priority.

use crate::cache::{self, pack_frame, VideoGrids};
use crate::grid::{letterbox, to_grid, GridParams, Zoom};
use image::RgbImage;
use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};

/// Frames inspected before deciding whether a video is too big.
const DECIDE_FRAMES: usize = 60;

pub const FFMPEG_MISSING: &str = "ffmpeg not found";

/// Decode up to `max_secs` of `path` at `fps` into box-sized frames with
/// ffmpeg (low priority, one thread) and convert each to a grid. If any of
/// the first 60 frames covers more than the limit, every frame is shrunk and
/// edge-faded.
pub fn convert_video(path: &Path, p: &GridParams, max_secs: f32, fps: u32) -> Result<VideoGrids, String> {
    let (bw, bh) = (p.box_w, p.box_h);
    let zoomed = decide_zoom(path, p, fps)?;
    let vf = if zoomed {
        format!("fps={fps},scale={bw}:{bh}:force_original_aspect_ratio=increase,crop={bw}:{bh}")
    } else {
        format!("fps={fps},scale={bw}:{bh}:force_original_aspect_ratio=decrease,pad={bw}:{bh}:(ow-iw)/2:(oh-ih)/2:black")
    };
    let (mut child, mut stdout, err_thread) =
        spawn_ffmpeg(path, max_secs, &vf, &["-f", "rawvideo", "-pix_fmt", "rgb24"])?;

    let frame_len = (bw * bh * 3) as usize;
    let mut buf = vec![0u8; frame_len];
    let mut head: Vec<RgbImage> = Vec::new();
    // Packed at once: unpacked, a long video would fill the memory.
    let mut frames = Vec::new();
    let mut decoded = false;
    let mut too_big: Option<bool> = None;
    let mut add = |img: &RgbImage, big: bool| -> Result<(), String> {
        let g = if big { to_grid(&letterbox(img, bw, bh, p.too_big_scale), p, true) } else { to_grid(img, p, false) };
        decoded = true;
        // Start on the first visible frame, so fade-ins from black still play.
        if !frames.is_empty() || !g.is_empty() {
            frames.push(pack_frame(&g).map_err(|e| e.to_string())?);
        }
        Ok(())
    };
    loop {
        if stdout.read_exact(&mut buf).is_err() {
            break;
        }
        let img = RgbImage::from_raw(bw, bh, buf.clone()).expect("frame size");
        match too_big {
            Some(big) => add(&img, big)?,
            None => {
                head.push(img);
                if head.len() == DECIDE_FRAMES {
                    let big = head.iter().any(|f| to_grid(f, p, false).coverage() > p.coverage_limit);
                    head.drain(..).try_for_each(|f| add(&f, big))?;
                    too_big = Some(big);
                }
            }
        }
    }
    if too_big.is_none() {
        let big = head.iter().any(|f| to_grid(f, p, false).coverage() > p.coverage_limit);
        head.drain(..).try_for_each(|f| add(&f, big))?;
        too_big = Some(big);
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let err = err_thread.join().unwrap_or_default();
    if status.code() == Some(127) {
        return Err(FFMPEG_MISSING.to_string());
    }
    if !status.success() || !decoded {
        let msg = err.lines().last().unwrap_or("no frames decoded").to_string();
        return Err(format!("ffmpeg failed ({status}): {msg}"));
    }
    if frames.is_empty() {
        return Err("nothing above the brightness threshold in any frame".to_string());
    }
    let mut v = VideoGrids::new(fps, (p.cols, p.rows), frames);
    v.too_big = too_big.unwrap_or(false);
    v.zoomed = zoomed;
    Ok(v)
}

/// Average over frames of the larger share of pixel rows whose outer strip
/// (left or right, `strip` px wide) is at least `threshold` bright.
pub fn edge_share(frames: &[RgbImage], strip: u32, threshold: f32) -> f32 {
    if frames.is_empty() {
        return 0.0;
    }
    let lum = |px: &image::Rgb<u8>| {
        (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) / 255.0
    };
    let mut total = 0.0;
    for f in frames {
        let (w, h) = (f.width(), f.height());
        if w == 0 || h == 0 {
            continue;
        }
        let s = strip.clamp(1, w);
        let (mut left, mut right) = (0u32, 0u32);
        for y in 0..h {
            let l: f32 = (0..s).map(|x| lum(f.get_pixel(x, y))).sum::<f32>() / s as f32;
            let r: f32 = (w - s..w).map(|x| lum(f.get_pixel(x, y))).sum::<f32>() / s as f32;
            left += (l >= threshold) as u32;
            right += (r >= threshold) as u32;
        }
        total += left.max(right) as f32 / h as f32;
    }
    total / frames.len() as f32
}

/// Frames sampled to decide the zoom.
const PROBE_FRAMES: u32 = 60;

type Ffmpeg = (std::process::Child, std::process::ChildStdout, std::thread::JoinHandle<String>);

/// Windows process flags for ffmpeg: no console window (it would flash over
/// the screensaver) and below-normal priority.
const WINDOWS_FFMPEG_FLAGS: u32 = 0x0800_0000 | 0x0000_4000;

/// The ffmpeg to run. Linux: `ffmpeg` from PATH. Windows: ffmpeg.exe from PATH,
/// else where our setup or winget puts it (a screensaver started by Windows may
/// still have the PATH from before ffmpeg was installed), else plain `ffmpeg.exe`.
fn find_ffmpeg(path_var: Option<&str>, local_app_data: Option<&Path>, exists: impl Fn(&Path) -> bool, windows: bool) -> PathBuf {
    if !windows {
        return PathBuf::from("ffmpeg");
    }
    let on_path = path_var
        .into_iter()
        .flat_map(|v| v.split(';'))
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d).join("ffmpeg.exe"))
        .find(|p| exists(p));
    if let Some(p) = on_path {
        return p;
    }
    let setup = local_app_data.map(|l| l.join("Programs").join("ffmpeg").join("bin").join("ffmpeg.exe"));
    let winget = local_app_data.map(|l| l.join("Microsoft").join("WinGet").join("Links").join("ffmpeg.exe"));
    [setup, winget].into_iter().flatten().find(|p| exists(p)).unwrap_or_else(|| PathBuf::from("ffmpeg.exe"))
}

/// ffmpeg at low priority: `nice -n 19 ffmpeg` on Linux, below-normal priority
/// without a console window on Windows.
fn ffmpeg_command() -> Command {
    let path = std::env::var("PATH").ok();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let ffmpeg = find_ffmpeg(path.as_deref(), local.as_deref(), |p| p.is_file(), cfg!(windows));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new(ffmpeg);
        c.creation_flags(WINDOWS_FFMPEG_FLAGS);
        c
    }
    #[cfg(not(windows))]
    {
        let _ = WINDOWS_FFMPEG_FLAGS;
        let mut c = Command::new("nice");
        c.args(["-n", "19"]).arg(ffmpeg);
        c
    }
}

/// Start low-priority ffmpeg decoding up to `max_secs` of `path` through `vf`
/// to stdout with the given output format args. Stderr is drained on a thread.
fn spawn_ffmpeg(path: &Path, max_secs: f32, vf: &str, out: &[&str]) -> Result<Ffmpeg, String> {
    let mut child = ffmpeg_command()
        .args(["-nostdin", "-v", "error", "-threads", "1", "-t"])
        .arg(format!("{max_secs}"))
        .arg("-i")
        .arg(path)
        .args(["-an", "-vf", vf])
        .args(out)
        .arg("-")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            // Windows starts ffmpeg directly, so a missing one fails here
            // (Linux: nice starts and exits 127, handled by the callers).
            if e.kind() == std::io::ErrorKind::NotFound && cfg!(windows) {
                FFMPEG_MISSING.to_string()
            } else {
                format!("could not start ffmpeg: {e}")
            }
        })?;
    let stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    Ok((child, stdout, err_thread))
}

/// Read one binary PPM (P6, maxval 255) from `r`; None at end of stream.
fn read_ppm(r: &mut impl Read) -> Option<RgbImage> {
    let mut fields = Vec::new();
    let mut tok = Vec::new();
    let mut byte = [0u8; 1];
    while fields.len() < 4 {
        r.read_exact(&mut byte).ok()?;
        if byte[0].is_ascii_whitespace() {
            if !tok.is_empty() {
                fields.push(String::from_utf8(std::mem::take(&mut tok)).ok()?);
            }
        } else {
            tok.push(byte[0]);
        }
    }
    let (w, h): (u32, u32) = (fields[1].parse().ok()?, fields[2].parse().ok()?);
    let mut data = vec![0u8; (w * h * 3) as usize];
    r.read_exact(&mut data).ok()?;
    RgbImage::from_raw(w, h, data)
}

/// Whether to zoom this video to fill the box width.
fn decide_zoom(path: &Path, p: &GridParams, fps: u32) -> Result<bool, String> {
    match p.zoom {
        Zoom::Off => return Ok(false),
        Zoom::Always => return Ok(true),
        Zoom::Auto => {}
    }
    let (bw, bh) = (p.box_w, p.box_h);
    let vf = format!("fps={fps},scale={bw}:{bh}:force_original_aspect_ratio=decrease");
    let frames_arg = PROBE_FRAMES.to_string();
    let (mut child, mut stdout, err_thread) =
        spawn_ffmpeg(path, 60.0, &vf, &["-frames:v", &frames_arg, "-f", "image2pipe", "-pix_fmt", "rgb24", "-c:v", "ppm"])?;
    let mut frames = Vec::new();
    while let Some(f) = read_ppm(&mut stdout) {
        frames.push(f);
    }
    // If reading stopped early (a stream read_ppm cannot parse), ffmpeg may
    // still be writing: stop it so the wait below cannot hang.
    drop(stdout);
    let _ = child.kill();
    let status = child.wait().map_err(|e| e.to_string())?;
    let err = err_thread.join().unwrap_or_default();
    if status.code() == Some(127) {
        return Err(FFMPEG_MISSING.to_string());
    }
    let Some(first) = frames.first() else {
        let msg = err.lines().last().unwrap_or("no frames decoded").to_string();
        return Err(format!("ffmpeg failed ({status}): {msg}"));
    };
    // Only videos narrower than the screen have side bars to remove.
    if first.width() as f32 >= bw as f32 * 0.95 {
        return Ok(false);
    }
    let strip = (bw / p.cols.max(1)).max(1);
    Ok(edge_share(&frames, strip, p.threshold) > p.zoom_edge)
}

#[derive(Default)]
struct State {
    queue: VecDeque<PathBuf>,
    requested: HashSet<PathBuf>,
    ready: HashSet<PathBuf>,
    failed: HashSet<PathBuf>,
    ffmpeg_missing: bool,
}

/// One background worker converting requested videos into the cache.
pub struct Converter {
    shared: Arc<(Mutex<State>, Condvar)>,
}

impl Converter {
    pub fn spawn(cache_dir: PathBuf, p: GridParams, max_secs: f32, fps: u32, max_bytes: u64) -> Converter {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let worker = Arc::clone(&shared);
        // The worker exits when the Converter (the only other owner) is dropped.
        std::thread::spawn(move || {
            let p_hash = cache::params_hash(&p, max_secs, fps);
            loop {
                let path = {
                    let (lock, cv) = &*worker;
                    let mut st = lock.lock().unwrap();
                    loop {
                        if Arc::strong_count(&worker) == 1 {
                            return;
                        }
                        if let Some(p) = st.queue.pop_front() {
                            break p;
                        }
                        st = cv.wait_timeout(st, std::time::Duration::from_millis(500)).unwrap().0;
                    }
                };
                let result = match cache::key_for_file(&path, p_hash) {
                    Err(e) => Err(e.to_string()),
                    Ok(key) if cache_dir.join(format!("{key}.vg")).exists() => Ok(()),
                    Ok(key) => convert_video(&path, &p, max_secs, fps).and_then(|v| {
                        cache::store(&cache_dir, &key, &v).map_err(|e| e.to_string())?;
                        cache::evict(&cache_dir, max_bytes);
                        Ok(())
                    }),
                };
                let mut st = worker.0.lock().unwrap();
                match result {
                    Ok(()) => {
                        st.ready.insert(path);
                    }
                    Err(e) if e == FFMPEG_MISSING => {
                        if !st.ffmpeg_missing {
                            eprintln!("ffmpeg not found, videos skipped");
                        }
                        st.ffmpeg_missing = true;
                        st.failed.insert(path);
                    }
                    Err(e) => {
                        eprintln!("skipping video {}: {}", path.display(), e);
                        st.failed.insert(path);
                    }
                }
            }
        });
        Converter { shared }
    }

    /// Queue a video for conversion. Non-blocking; repeats are ignored.
    pub fn request(&self, path: PathBuf) {
        let (lock, cv) = &*self.shared;
        let mut st = lock.lock().unwrap();
        if st.requested.insert(path.clone()) {
            st.queue.push_back(path);
            cv.notify_one();
        }
    }

    /// Forget a converted video (its cache entry is gone) and convert it again.
    pub fn invalidate(&self, path: &Path) {
        {
            let mut st = self.shared.0.lock().unwrap();
            st.ready.remove(path);
            st.failed.remove(path);
            st.requested.remove(path);
        }
        self.request(path.to_path_buf());
    }

    pub fn is_ready(&self, path: &Path) -> bool {
        self.shared.0.lock().unwrap().ready.contains(path)
    }

    pub fn failed(&self, path: &Path) -> bool {
        let st = self.shared.0.lock().unwrap();
        st.ffmpeg_missing || st.failed.contains(path)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::DEFAULT_RAMP;
    use std::process::Command;
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    pub(crate) fn params() -> GridParams {
        GridParams {
            cols: 40,
            rows: 20,
            box_w: 160,
            box_h: 80,
            threshold: 0.08,
            ramp: DEFAULT_RAMP.as_bytes().to_vec(),
            coverage_limit: 0.60,
            too_big_scale: 0.85,
            edge_margin: 0.07,
            fade_width: 0.12,
            zoom: Zoom::Off,
            zoom_edge: 0.25,
            braille: false,
        }
    }

    #[test]
    fn ffmpeg_on_path_wins() {
        let found = find_ffmpeg(Some(r"C:\x;C:\bin"), None, |p| p == Path::new(r"C:\bin").join("ffmpeg.exe"), true);
        assert_eq!(found, Path::new(r"C:\bin").join("ffmpeg.exe"));
    }

    #[test]
    fn ffmpeg_winget_links_fallback() {
        let links = Path::new(r"C:\L").join("Microsoft").join("WinGet").join("Links").join("ffmpeg.exe");
        let found = find_ffmpeg(Some(r"C:\x"), Some(Path::new(r"C:\L")), |p| p == links, true);
        assert_eq!(found, links);
    }

    #[test]
    fn ffmpeg_from_our_setup_is_found_without_path() {
        let own = Path::new(r"C:\L").join("Programs").join("ffmpeg").join("bin").join("ffmpeg.exe");
        assert_eq!(find_ffmpeg(Some(r"C:\x"), Some(Path::new(r"C:\L")), |p| p == own, true), own);
    }

    #[test]
    fn ffmpeg_linux_is_plain_name() {
        assert_eq!(find_ffmpeg(Some("/usr/bin"), None, |_| true, false), PathBuf::from("ffmpeg"));
    }

    #[test]
    fn windows_flags_value() {
        assert_eq!(WINDOWS_FFMPEG_FLAGS, 0x0800_4000);
    }

    /// Generates tests/fixtures/{small,full,fake}.mp4 once per test run.
    pub(crate) fn fixtures() -> &'static Path {
        static DIR: OnceLock<PathBuf> = OnceLock::new();
        DIR.get_or_init(|| {
            let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
            std::fs::create_dir_all(&d).unwrap();
            let run = |args: &str| {
                let ok = Command::new("ffmpeg")
                    .args(["-v", "error", "-y"])
                    .args(args.split(' '))
                    .status()
                    .unwrap()
                    .success();
                assert!(ok, "ffmpeg fixture failed: {args}");
            };
            run(&format!(
                "-f lavfi -i color=black:s=320x180:d=2 -vf drawbox=x=140:y=70:w=40:h=40:color=white:t=fill -r 30 {}",
                d.join("small.mp4").display()
            ));
            run(&format!("-f lavfi -i color=white:s=320x180:d=1 -r 30 {}", d.join("full.mp4").display()));
            run(&format!(
                "-f lavfi -i color=black:s=320x180:d=2 -vf drawbox=x=140:y=70:w=40:h=40:color=white:t=fill:enable=gte(t\\,1) -r 30 {}",
                d.join("fadein.mp4").display()
            ));
            run(&format!("-f lavfi -i color=black:s=320x180:d=1 -r 30 {}", d.join("black.mp4").display()));
            run(&format!(
                "-f lavfi -i color=black:s=320x180:d=1 -vf drawbox=x=0:y=0:w=24:h=180:color=white:t=fill -r 30 {}",
                d.join("edge.mp4").display()
            ));
            // 10-bit, like HDR phone or demo videos: a PPM probe without a
            // pixel format gets 16-bit samples.
            run(&format!(
                "-f lavfi -i color=black:s=320x180:d=3 -vf drawbox=x=0:y=0:w=24:h=180:color=white:t=fill -r 30 -pix_fmt yuv420p10le -c:v ffv1 {}",
                d.join("edge10.mkv").display()
            ));
            std::fs::write(d.join("fake.mp4"), "hello").unwrap();
            d
        })
    }

    fn with_zoom(z: Zoom) -> GridParams {
        GridParams { zoom: z, ..params() }
    }

    /// Leftmost occupied column over a grid.
    fn min_col(g: &crate::grid::Grid) -> u32 {
        (0..g.cells.len()).filter(|&i| g.cells[i].is_some()).map(|i| i as u32 % g.cols).min().unwrap()
    }

    #[test]
    fn edge_share_measures_side_contact() {
        let bar = RgbImage::from_fn(100, 50, |x, _| image::Rgb(if x < 5 { [255; 3] } else { [0; 3] }));
        let blob = RgbImage::from_fn(100, 50, |x, y| {
            image::Rgb(if (40..60).contains(&x) && (20..30).contains(&y) { [255; 3] } else { [0; 3] })
        });
        assert!(edge_share(&[bar.clone()], 4, 0.08) > 0.99);
        assert_eq!(edge_share(&[blob], 4, 0.08), 0.0);
        assert_eq!(edge_share(&[], 4, 0.08), 0.0);
    }

    #[test]
    fn auto_zoom_fills_when_content_hits_side() {
        let v = convert_video(&fixtures().join("edge.mp4"), &with_zoom(Zoom::Auto), 60.0, 30).unwrap();
        assert!(v.zoomed);
        assert_eq!(min_col(&v.frame(0).unwrap()), 0);
    }

    #[test]
    fn ten_bit_video_converts_and_zooms() {
        let path = fixtures().join("edge10.mkv");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(convert_video(&path, &with_zoom(Zoom::Auto), 60.0, 30));
        });
        let v = rx.recv_timeout(std::time::Duration::from_secs(30)).expect("conversion hung").unwrap();
        assert!(v.zoomed);
        assert_eq!(min_col(&v.frame(0).unwrap()), 0);
    }

    #[test]
    fn auto_zoom_leaves_centred_content() {
        let v = convert_video(&fixtures().join("small.mp4"), &with_zoom(Zoom::Auto), 60.0, 30).unwrap();
        assert!(!v.zoomed);
    }

    #[test]
    fn always_zoom_fills() {
        let v = convert_video(&fixtures().join("small.mp4"), &with_zoom(Zoom::Always), 60.0, 30).unwrap();
        assert!(v.zoomed);
    }

    #[test]
    fn zoom_off_keeps_side_bars() {
        let v = convert_video(&fixtures().join("edge.mp4"), &with_zoom(Zoom::Off), 60.0, 30).unwrap();
        assert!(!v.zoomed);
        assert!(min_col(&v.frame(0).unwrap()) >= 2);
    }

    #[test]
    fn small_video_converts() {
        let v = convert_video(&fixtures().join("small.mp4"), &params(), 60.0, 30).unwrap();
        assert_eq!(v.fps, 30);
        assert!((55..=65).contains(&v.len()), "frames {}", v.len());
        assert!(!v.too_big);
        assert!(v.frame(0).unwrap().cells[(10 * 40 + 20) as usize].is_some());
    }

    #[test]
    fn full_white_video_is_too_big() {
        let v = convert_video(&fixtures().join("full.mp4"), &params(), 60.0, 30).unwrap();
        assert!(v.too_big);
        let g = &v.frame(0).unwrap();
        assert!(g.cells[0].is_none());
        assert!(g.cells[(10 * 40 + 20) as usize].is_some());
    }

    #[test]
    fn max_secs_limits_frames() {
        let v = convert_video(&fixtures().join("small.mp4"), &params(), 1.0, 30).unwrap();
        assert!((28..=32).contains(&v.len()), "frames {}", v.len());
    }

    #[test]
    fn text_file_named_mp4_errs() {
        assert!(convert_video(&fixtures().join("fake.mp4"), &params(), 60.0, 30).is_err());
    }

    #[test]
    fn leading_black_frames_are_trimmed() {
        let v = convert_video(&fixtures().join("fadein.mp4"), &params(), 60.0, 30).unwrap();
        assert!(!v.frame(0).unwrap().is_empty());
        assert!((25..=35).contains(&v.len()), "frames {}", v.len());
    }

    #[test]
    fn all_black_video_errs() {
        assert!(convert_video(&fixtures().join("black.mp4"), &params(), 60.0, 30).is_err());
    }

    #[test]
    fn converter_rebuilds_after_invalidate() {
        let cache = tempfile::tempdir().unwrap();
        let c = Converter::spawn(cache.path().to_path_buf(), params(), 60.0, 30, 1 << 30);
        let v = fixtures().join("small.mp4");
        c.request(v.clone());
        assert!(wait_for(|| c.is_ready(&v)));
        for e in std::fs::read_dir(cache.path()).unwrap().flatten() {
            std::fs::remove_file(e.path()).unwrap();
        }
        c.invalidate(&v);
        assert!(!c.is_ready(&v));
        assert!(wait_for(|| c.is_ready(&v)));
        assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 1);
    }

    fn wait_for(f: impl Fn() -> bool) -> bool {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(20) {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn converter_marks_ready() {
        let cache = tempfile::tempdir().unwrap();
        let c = Converter::spawn(cache.path().to_path_buf(), params(), 60.0, 30, 1 << 30);
        let v = fixtures().join("small.mp4");
        c.request(v.clone());
        assert!(wait_for(|| c.is_ready(&v)));
        let n = std::fs::read_dir(cache.path()).unwrap().flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "vg")).count();
        assert_eq!(n, 1);
    }

    #[test]
    fn converter_marks_failed() {
        let cache = tempfile::tempdir().unwrap();
        let c = Converter::spawn(cache.path().to_path_buf(), params(), 60.0, 30, 1 << 30);
        let v = fixtures().join("fake.mp4");
        c.request(v.clone());
        assert!(wait_for(|| c.failed(&v)));
        assert!(!c.is_ready(&v));
    }
}
