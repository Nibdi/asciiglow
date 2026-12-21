//! Config file: defaults, loading, creation and path expansion.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_RAMP: &str = " .:-=+*#%@";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub folder: PathBuf,
    pub cell_width: u32,
    pub cell_height: u32,
    pub threshold: f32,
    pub ramp: String,
    pub hold_secs: f32,
    pub assemble_secs: f32,
    pub scatter_secs: f32,
    pub max_video_secs: f32,
    pub video_fps: u32,
    pub fps_cap: u32,
    pub bloom_strength: f32,
    pub drift_px: f32,
    pub coverage_limit: f32,
    pub too_big_scale: f32,
    pub edge_margin: f32,
    pub fade_width: f32,
    pub cache_max_mb: u64,
    /// "fade" (default) or "swarm".
    pub transition: String,
    pub fade_secs: f32,
    /// Seconds a video cell keeps its letter before it may change; 0 = off.
    pub glyph_hold_secs: f32,
    /// Random spread of each cell's hold, as a fraction (0.25 = +-25%).
    pub glyph_hold_jitter: f32,
    /// Videos narrower than the screen: "auto", "always" or "off".
    pub zoom_fill: String,
    /// Auto zoom when this share of a side edge is covered by content.
    pub zoom_edge: f32,
    /// Minutes without input before the screensaver starts.
    pub idle_minutes: f32,
    /// Minutes the screensaver draws before it goes black.
    pub saver_minutes: f32,
    /// Lock the session when the screensaver closes.
    pub lock_on_close: bool,
    /// Monitor ids ("make model") that show the animation; empty = all.
    pub saver_outputs: Vec<String>,
    /// Monitors without the animation show black.
    pub blank_other_outputs: bool,
    /// "clip" (default), "green", "amber", "white" or "custom".
    pub colour_style: String,
    /// The colour used when `colour_style` is "custom".
    pub custom_colour: [u8; 3],
    /// Draw each cell as braille dots instead of a ramp letter.
    pub braille: bool,
    /// Built-in scenes in the rotation: "plasma", "fire", "rain".
    pub scenes: Vec<String>,
}

impl Config {
    /// Whether the monitor with this id shows the animation.
    pub fn animates(&self, id: &str) -> bool {
        self.saver_outputs.is_empty() || self.saver_outputs.iter().any(|o| o.eq_ignore_ascii_case(id))
    }

    /// Screen-off time that leaves the screensaver its full run, in ms.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn screen_off_ms(&self) -> u64 {
        ((self.idle_minutes + self.saver_minutes) * 60_000.0).round() as u64
    }

    /// Animation timings for the director.
    pub fn timings(&self) -> crate::anim::Timings {
        crate::anim::Timings {
            assemble: self.assemble_secs,
            scatter: self.scatter_secs,
            hold: self.hold_secs,
            fade: self.fade(),
            glyph_hold: self.glyph_hold_secs,
            glyph_jitter: self.glyph_hold_jitter,
        }
    }

    /// Fade length when the fade transition is used; None for swarm.
    pub fn fade(&self) -> Option<f32> {
        if self.transition.eq_ignore_ascii_case("swarm") {
            None
        } else {
            Some(self.fade_secs.clamp(0.05, 5.0))
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            folder: PathBuf::from("~/Pictures/Screensaver"),
            cell_width: 12,
            cell_height: 20,
            threshold: 0.08,
            ramp: DEFAULT_RAMP.to_string(),
            hold_secs: 12.0,
            assemble_secs: 3.0,
            scatter_secs: 2.5,
            max_video_secs: 60.0,
            video_fps: 30,
            fps_cap: 60,
            bloom_strength: 0.8,
            drift_px: 6.0,
            coverage_limit: 0.60,
            too_big_scale: 0.85,
            edge_margin: 0.07,
            fade_width: 0.12,
            cache_max_mb: 2048,
            transition: "fade".to_string(),
            fade_secs: 0.6,
            glyph_hold_secs: 0.5,
            glyph_hold_jitter: 0.25,
            zoom_fill: "auto".to_string(),
            zoom_edge: 0.25,
            idle_minutes: 5.0,
            saver_minutes: 30.0,
            lock_on_close: true,
            saver_outputs: Vec::new(),
            blank_other_outputs: true,
            colour_style: "clip".to_string(),
            custom_colour: [127, 216, 255],
            braille: false,
            scenes: vec!["plasma".to_string(), "fire".to_string(), "rain".to_string()],
        }
    }
}

/// Where config, cache and the home folder (for `~`) live on this system.
#[derive(Debug, PartialEq)]
pub struct Paths {
    pub home: PathBuf,
    pub config: PathBuf,
    pub cache: PathBuf,
}

/// Linux: ~/.config and ~/.cache. Windows: %APPDATA% and %LOCALAPPDATA%,
/// falling back to the usual folders under %USERPROFILE%.
pub fn paths_from(env: impl Fn(&str) -> Option<String>, windows: bool) -> Paths {
    if windows {
        let home = PathBuf::from(env("USERPROFILE").unwrap_or_else(|| r"C:\".to_string()));
        let roaming = env("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData").join("Roaming"));
        let local = env("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData").join("Local"));
        Paths { config: roaming.join("asciiglow").join("config.toml"), cache: local.join("asciiglow"), home }
    } else {
        let home = PathBuf::from(env("HOME").unwrap_or_else(|| "/".to_string()));
        Paths { config: home.join(".config/asciiglow/config.toml"), cache: home.join(".cache/asciiglow"), home }
    }
}

fn paths() -> Paths {
    paths_from(|k| std::env::var(k).ok(), cfg!(windows))
}

fn home() -> PathBuf {
    paths().home
}

fn expand_tilde(p: &Path) -> PathBuf {
    match p.strip_prefix("~") {
        Ok(rest) => home().join(rest),
        Err(_) => p.to_path_buf(),
    }
}

/// Fix up values after loading: expand `~`, clamp margin and fade, guard the ramp.
fn normalize(mut c: Config) -> Config {
    c.folder = expand_tilde(&c.folder);
    // 0 = no margin; above 0.4 nothing would be left on screen.
    c.edge_margin = c.edge_margin.clamp(0.0, 0.4);
    c.fade_width = c.fade_width.max(0.0);
    c.glyph_hold_secs = c.glyph_hold_secs.max(0.0);
    // max before min: a "nan" in the file becomes the lower limit.
    let secs = |v: f32, least: f32| v.max(least).min(3600.0);
    c.hold_secs = secs(c.hold_secs, 0.1);
    c.assemble_secs = secs(c.assemble_secs, 0.0);
    c.scatter_secs = secs(c.scatter_secs, 0.0);
    c.fade_secs = secs(c.fade_secs, 0.0);
    c.max_video_secs = secs(c.max_video_secs, 1.0);
    c.glyph_hold_jitter = c.glyph_hold_jitter.clamp(0.0, 1.0);
    if c.ramp.chars().count() < 2 || !c.ramp.is_ascii() {
        c.ramp = DEFAULT_RAMP.to_string();
    }
    c.cell_width = c.cell_width.max(1);
    c.cell_height = c.cell_height.max(1);
    c.fps_cap = c.fps_cap.max(1);
    c.video_fps = c.video_fps.max(1);
    c.idle_minutes = c.idle_minutes.clamp(1.0, 600.0);
    c.saver_minutes = c.saver_minutes.clamp(1.0, 600.0);
    c.colour_style = c.colour_style.to_ascii_lowercase();
    if !matches!(c.colour_style.as_str(), "green" | "amber" | "white" | "custom") {
        c.colour_style = "clip".to_string();
    }
    c
}

/// Load the config, writing defaults if the file does not exist.
/// An unparsable file is reported and left untouched; defaults are used.
pub fn load_or_create(path: &Path) -> Config {
    match std::fs::read_to_string(path) {
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(c) => normalize(c),
            Err(e) => {
                eprintln!("config {}: {}; using defaults", path.display(), e);
                normalize(Config::default())
            }
        },
        Err(_) => {
            let c = Config::default();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match toml::to_string_pretty(&c) {
                Ok(text) => {
                    if let Err(e) = std::fs::write(path, text) {
                        eprintln!("config {}: could not write defaults: {}", path.display(), e);
                    }
                }
                Err(e) => eprintln!("config: could not serialize defaults: {}", e),
            }
            normalize(c)
        }
    }
}

/// Load the file as written (no `~` expansion or clamping), for the settings
/// window. A missing file gives defaults; a parse error is returned.
pub fn load_raw(path: &Path) -> Result<Config, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str::<Config>(&text).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.to_string()),
    }
}

/// Write the config as TOML via a temp file and rename.
pub fn save(path: &Path, c: &Config) -> std::io::Result<()> {
    let text = toml::to_string_pretty(c).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// The config as the screensaver would use it (`~` expanded, values clamped).
pub fn normalized(c: &Config) -> Config {
    normalize(c.clone())
}

pub fn default_config_path() -> PathBuf {
    paths().config
}

pub fn cache_dir() -> PathBuf {
    paths().cache
}

/// Where the prepared (converted) videos live.
pub fn prepared_dir() -> PathBuf {
    cache_dir().join("prepared-videos")
}

/// Where the built-in example clips are written.
pub fn examples_dir() -> PathBuf {
    cache_dir().join("examples")
}

/// The one log file (capped, see `logfile::open_log`).
pub fn log_file() -> PathBuf {
    cache_dir().join("asciiglow.log")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn new_keys_default() {
        let c = Config::default();
        assert_eq!((c.idle_minutes, c.saver_minutes), (5.0, 30.0));
        assert!(c.lock_on_close && c.blank_other_outputs && c.saver_outputs.is_empty());
    }

    #[test]
    fn animates_all_when_empty() {
        assert!(Config::default().animates("PNP(BNQ) BenQ G2450H"));
    }

    #[test]
    fn animates_only_listed() {
        let mut c = Config::default();
        c.saver_outputs = vec!["Microstep MAG 341C OLED".into()];
        assert!(c.animates("microstep mag 341c oled"));
        assert!(!c.animates("PNP(BNQ) BenQ G2450H"));
    }

    #[test]
    fn screen_off_is_sum() {
        assert_eq!(Config::default().screen_off_ms(), 2_100_000);
    }

    #[test]
    fn old_config_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.toml");
        fs::write(&p, "threshold = 0.1\nzoom_fill = \"off\"\n").unwrap();
        let c = load_raw(&p).unwrap();
        assert_eq!(c.idle_minutes, 5.0);
        assert!(c.lock_on_close);
    }

    #[test]
    fn old_config_keeps_look() {
        let c: Config = toml::from_str("idle_minutes = 5.0\n").unwrap();
        assert_eq!(c.colour_style, "clip");
        assert_eq!(c.custom_colour, [127, 216, 255]);
        assert!(!c.braille);
        assert_eq!(c.scenes, ["plasma", "fire", "rain"]);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, "colour_style = \"rainbow\"\n").unwrap();
        assert_eq!(load_or_create(&p).colour_style, "clip");
        fs::write(&p, "colour_style = \"Amber\"\n").unwrap();
        assert_eq!(load_or_create(&p).colour_style, "amber");
    }

    #[test]
    fn missing_file_creates_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub/config.toml");
        let c = load_or_create(&p);
        assert_eq!(c.threshold, 0.08);
        assert!(p.exists());
    }

    #[test]
    fn partial_file_fills_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, "hold_secs = 5.0\n").unwrap();
        let c = load_or_create(&p);
        assert_eq!(c.hold_secs, 5.0);
        assert_eq!(c.ramp, " .:-=+*#%@");
    }

    #[test]
    fn bad_toml_returns_defaults_and_keeps_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, "not = = toml").unwrap();
        let c = load_or_create(&p);
        assert_eq!(c.hold_secs, 12.0);
        assert_eq!(fs::read_to_string(&p).unwrap(), "not = = toml");
    }

    #[test]
    fn edge_margin_and_fade_allow_zero() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, "edge_margin = 0.0\nfade_width = 0.0\n").unwrap();
        let c = load_or_create(&p);
        assert_eq!((c.edge_margin, c.fade_width), (0.0, 0.0));
        fs::write(&p, "edge_margin = 0.9\nfade_width = -1.0\n").unwrap();
        let c = load_or_create(&p);
        assert_eq!((c.edge_margin, c.fade_width), (0.4, 0.0));
    }

    #[test]
    fn transition_defaults_to_fade() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, "hold_secs = 5.0\n").unwrap();
        let c = load_or_create(&p);
        assert_eq!(c.fade(), Some(0.6));
        fs::write(&p, "transition = \"swarm\"\n").unwrap();
        assert_eq!(load_or_create(&p).fade(), None);
        fs::write(&p, "transition = \"sparkle\"\nfade_secs = 0.3\n").unwrap();
        assert_eq!(load_or_create(&p).fade(), Some(0.3));
    }

    #[test]
    fn glyph_hold_default_and_floor() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, "hold_secs = 5.0\n").unwrap();
        assert_eq!(load_or_create(&p).glyph_hold_secs, 0.5);
        fs::write(&p, "glyph_hold_secs = -2.0\n").unwrap();
        assert_eq!(load_or_create(&p).glyph_hold_secs, 0.0);
    }

    #[test]
    fn glyph_jitter_default_and_clamp() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, "hold_secs = 5.0\n").unwrap();
        assert_eq!(load_or_create(&p).glyph_hold_jitter, 0.25);
        fs::write(&p, "glyph_hold_jitter = 3.0\n").unwrap();
        assert_eq!(load_or_create(&p).glyph_hold_jitter, 1.0);
        fs::write(&p, "glyph_hold_jitter = -1.0\n").unwrap();
        assert_eq!(load_or_create(&p).glyph_hold_jitter, 0.0);
    }

    #[test]
    fn raw_keeps_tilde() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.toml");
        save(&p, &Config::default()).unwrap();
        assert_eq!(load_raw(&p).unwrap().folder, PathBuf::from("~/Pictures/Screensaver"));
    }

    #[test]
    fn raw_reports_broken() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.toml");
        fs::write(&p, "x = = y").unwrap();
        let e = load_raw(&p).unwrap_err();
        assert!(e.contains("line"), "{e}");
    }

    #[test]
    fn raw_missing_is_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_raw(&dir.path().join("none.toml")).unwrap().hold_secs, 12.0);
    }

    #[test]
    fn save_roundtrip_all_fields() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub/c.toml");
        let mut c = Config::default();
        c.ramp = " .'`^\",:;\\/@".to_string();
        c.bloom_strength = 1.7;
        c.zoom_fill = "off".to_string();
        save(&p, &c).unwrap();
        let back = load_raw(&p).unwrap();
        assert_eq!(toml::to_string(&back).unwrap(), toml::to_string(&c).unwrap());
        assert!(!dir.path().join("sub/c.toml.tmp").exists());
    }

    fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn linux_paths_unchanged() {
        let p = paths_from(env_of(&[("HOME", "/h")]), false);
        assert_eq!(p.home, PathBuf::from("/h"));
        assert_eq!(p.config, PathBuf::from("/h/.config/asciiglow/config.toml"));
        assert_eq!(p.cache, PathBuf::from("/h/.cache/asciiglow"));
    }

    #[test]
    fn windows_paths() {
        let p = paths_from(
            env_of(&[("APPDATA", r"C:\U\A\Roaming"), ("LOCALAPPDATA", r"C:\U\A\Local"), ("USERPROFILE", r"C:\U")]),
            true,
        );
        assert_eq!(p.home, PathBuf::from(r"C:\U"));
        assert_eq!(p.config, PathBuf::from(r"C:\U\A\Roaming").join("asciiglow").join("config.toml"));
        assert_eq!(p.cache, PathBuf::from(r"C:\U\A\Local").join("asciiglow"));
    }

    #[test]
    fn windows_missing_env_falls_back_to_userprofile() {
        let p = paths_from(env_of(&[("USERPROFILE", r"C:\U")]), true);
        let home = PathBuf::from(r"C:\U");
        assert_eq!(p.config, home.join("AppData").join("Roaming").join("asciiglow").join("config.toml"));
        assert_eq!(p.cache, home.join("AppData").join("Local").join("asciiglow"));
    }

    #[test]
    fn tilde_folder_expands() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, "folder = \"~/X\"\n").unwrap();
        let home = std::env::var("HOME").unwrap();
        assert_eq!(load_or_create(&p).folder, PathBuf::from(home).join("X"));
    }

    #[test]
    fn times_that_make_no_sense_are_corrected() {
        for bad in ["-1.0", "nan", "inf", "-inf"] {
            let text = format!("hold_secs = {bad}\nassemble_secs = {bad}\nscatter_secs = {bad}\nfade_secs = {bad}\nmax_video_secs = {bad}\n");
            let c = normalized(&toml::from_str(&text).unwrap());
            for v in [c.hold_secs, c.assemble_secs, c.scatter_secs, c.fade_secs, c.max_video_secs] {
                assert!((0.0..=3600.0).contains(&v), "{bad} gave {v}");
            }
            assert!(c.hold_secs > 0.0 && c.max_video_secs > 0.0, "{bad}");
        }
        // Everything Settings can choose stays as it is.
        let c = Config { hold_secs: 60.0, assemble_secs: 10.0, scatter_secs: 0.5, fade_secs: 0.05, max_video_secs: 300.0, ..Config::default() };
        let n = normalized(&c);
        assert_eq!((n.hold_secs, n.assemble_secs, n.scatter_secs, n.fade_secs, n.max_video_secs), (60.0, 10.0, 0.5, 0.05, 300.0));
    }
}
