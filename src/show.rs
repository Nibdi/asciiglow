//! Playback shared by the window and the screensaver: picks items from the
//! media folder, feeds the director, and lays the grid out on a w x h target.

use crate::anim::{Content, Director, Instance};
use crate::cache;
use crate::colour;
use crate::config::{self, Config};
use crate::grid::{convert_image, GridParams};
use crate::media::{self, MediaKind};
use crate::scene::{Scene, SceneKind};
use crate::video::Converter;
use rand::seq::SliceRandom;
use rand::RngExt;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RESCAN: Duration = Duration::from_secs(1);

/// One entry of the rotation: a file from the media folder or a built-in scene.
enum Item<'a> {
    Media(&'a media::MediaItem),
    Scene(SceneKind),
}

impl Item<'_> {
    /// Stable key, so the same item is not picked twice in a row.
    fn key(&self) -> PathBuf {
        match self {
            Item::Media(m) => m.path.clone(),
            Item::Scene(k) => PathBuf::from(format!("scene:{}", k.id())),
        }
    }
}

/// Identifies a playable item: the file path, or `scene:<id>`.
pub type ItemKey = PathBuf;

/// What each screen is showing right now, shared by every screen of one
/// process so monitors avoid showing the same item at the same time.
#[derive(Clone, Default)]
pub struct Showing(Arc<Mutex<HashMap<usize, ItemKey>>>);

impl Showing {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<usize, ItemKey>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Record `key` as what `screen` shows now, replacing its previous item.
    fn set(&self, screen: usize, key: ItemKey) {
        self.map().insert(screen, key);
    }

    /// Forget `screen` (its Show is gone).
    fn clear(&self, screen: usize) {
        self.map().remove(&screen);
    }

    /// Items other screens are showing.
    fn taken_by_others(&self, screen: usize) -> HashSet<ItemKey> {
        self.map().iter().filter(|(s, _)| **s != screen).map(|(_, k)| k.clone()).collect()
    }

    #[cfg(test)]
    fn current(&self, screen: usize) -> Option<ItemKey> {
        self.map().get(&screen).cloned()
    }
}

/// The scenes ticked in the config, each once, in the config's order.
fn enabled_scenes(cfg: &Config) -> Vec<SceneKind> {
    let mut out = Vec::new();
    for k in cfg.scenes.iter().filter_map(|id| SceneKind::from_id(id)) {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// Everything that depends on the target size.
struct Stage {
    params: GridParams,
    director: Director,
    converter: Converter,
}

pub struct Show {
    stage: Stage,
    width: u32,
    height: u32,
    /// Show the "preparing" / "drop pictures" text (window only).
    messages: bool,
    last_item: Option<PathBuf>,
    /// Shown when nothing is playable; None while something plays.
    message: Option<String>,
    last_scan: Option<Instant>,
    /// Paths already reported, so each problem is logged once per run.
    reported: HashSet<PathBuf>,
    rng: rand::rngs::ThreadRng,
    showing: Showing,
    /// Unique among the live screens sharing `showing`.
    screen: usize,
}

impl Drop for Show {
    fn drop(&mut self) {
        // A gone screen must not keep an item blocked for the others.
        self.showing.clear(self.screen);
    }
}

impl Show {
    pub fn new(cfg: &Config, w: u32, h: u32, messages: bool, showing: Showing, screen: usize) -> Show {
        let params = GridParams::from_config(cfg, w, h);
        eprintln!("target {w}x{h}: grid {}x{}", params.cols, params.rows);
        let director = Director::new(
            cfg.cell_width as f32,
            cfg.cell_height as f32,
            params.cols,
            params.rows,
            cfg.timings(),
            rand::random(),
        );
        let converter = Converter::spawn(
            config::prepared_dir(),
            params.clone(),
            cfg.max_video_secs,
            cfg.video_fps,
            cfg.cache_max_mb * 1024 * 1024,
        );
        Show {
            stage: Stage { params, director, converter },
            width: w,
            height: h,
            messages,
            last_item: None,
            message: None,
            last_scan: None,
            reported: HashSet::new(),
            rng: rand::rng(),
            showing,
            screen,
        }
    }

    pub fn params(&self) -> &GridParams {
        &self.stage.params
    }

    /// Skip to the next item (window's Space key).
    pub fn skip(&mut self) {
        self.stage.director.skip();
    }

    /// Advance by `dt`, fill `out`, and return the draw offset (centring plus drift).
    pub fn frame(&mut self, cfg: &Config, dt: f32, t: f32, out: &mut Vec<Instance>) -> [f32; 2] {
        if self.stage.director.wants_next() {
            self.pick_next(cfg);
        }
        self.stage.director.update(dt);
        let first = out.len();
        self.stage.director.instances(out);
        colour::recolour(cfg, &mut out[first..]);
        if self.messages {
            self.push_message(cfg, out);
        }
        let used_w = (self.stage.params.cols * cfg.cell_width) as f32;
        let used_h = (self.stage.params.rows * cfg.cell_height) as f32;
        [
            (self.width as f32 - used_w) / 2.0 + cfg.drift_px * (t / 170.0).sin(),
            (self.height as f32 - used_h) / 2.0 + cfg.drift_px * (t / 230.0).sin(),
        ]
    }

    /// Pick and load the next playable item, or set the waiting message.
    fn pick_next(&mut self, cfg: &Config) {
        if self.message.is_some() && self.last_scan.is_some_and(|t| t.elapsed() < RESCAN) {
            return;
        }
        self.last_scan = Some(Instant::now());
        let stage = &mut self.stage;
        let mut items = media::scan(&cfg.folder);
        // The screensaver (no messages) plays the bundled examples (and the
        // scenes) rather than sitting on a black screen; the window plays the
        // scenes, or shows its "drop pictures" hint when none are ticked.
        if items.is_empty() && !self.messages {
            let examples = crate::example::ensure_examples(&config::examples_dir());
            if self.reported.insert(cfg.folder.clone()) {
                eprintln!("media folder {} is missing or empty: playing the built-in examples", cfg.folder.display());
            }
            items = media::with_fallback(items, &examples);
        }
        let videos: Vec<&media::MediaItem> = items.iter().filter(|i| i.kind == MediaKind::Video).collect();
        for v in &videos {
            stage.converter.request(v.path.clone());
        }
        let mut playable: Vec<Item> = items
            .iter()
            .filter(|i| match i.kind {
                MediaKind::Image => !self.reported.contains(&i.path),
                MediaKind::Video => stage.converter.is_ready(&i.path),
            })
            .map(Item::Media)
            .chain(enabled_scenes(cfg).into_iter().map(Item::Scene))
            .collect();
        playable.shuffle(&mut self.rng);
        // Best first: items no other monitor shows, then this screen's own
        // last item (a repeat on the same monitor beats a duplicate across
        // monitors). Used only when nothing else plays, so a short list never
        // stalls (stable sort keeps the shuffle).
        let taken = self.showing.taken_by_others(self.screen);
        let last = self.last_item.clone();
        playable.sort_by_key(|i| {
            let k = i.key();
            (taken.contains(&k), last.as_ref() == Some(&k))
        });

        let p_hash = cache::params_hash(&stage.params, cfg.max_video_secs, cfg.video_fps);
        for entry in playable {
            let item = match entry {
                Item::Media(m) => m,
                Item::Scene(kind) => {
                    stage.director.set_next(Content::Scene(Scene::new(kind, &stage.params, self.rng.random())));
                    if !stage.director.wants_next() {
                        let key = entry.key();
                        self.showing.set(self.screen, key.clone());
                        self.last_item = Some(key);
                        self.message = None;
                        return;
                    }
                    continue;
                }
            };
            let content = match item.kind {
                MediaKind::Image => match media::load_image(&item.path) {
                    Ok(img) => {
                        let (grid, too_big) = convert_image(&img, &stage.params);
                        if too_big && self.reported.insert(item.path.with_extension("too-big")) {
                            eprintln!("too big, scaled with edge fade: {}", item.path.display());
                        }
                        if grid.is_empty() {
                            if self.reported.insert(item.path.clone()) {
                                eprintln!("skipping {}: nothing above the brightness threshold", item.path.display());
                            }
                            continue;
                        }
                        Content::Still(grid)
                    }
                    Err(e) => {
                        if self.reported.insert(item.path.clone()) {
                            eprintln!("skipping image {}: {}", item.path.display(), e);
                        }
                        continue;
                    }
                },
                MediaKind::Video => {
                    let loaded = cache::key_for_file(&item.path, p_hash)
                        .ok()
                        .and_then(|k| cache::load(&config::prepared_dir(), &k));
                    match loaded {
                        Some(v) => {
                            if v.too_big && self.reported.insert(item.path.with_extension("too-big")) {
                                eprintln!("too big, scaled with edge fade: {}", item.path.display());
                            }
                            if v.zoomed && self.reported.insert(item.path.with_extension("zoomed")) {
                                eprintln!("zoomed to fill: {}", item.path.display());
                            }
                            Content::Video(v)
                        }
                        None => {
                            // Cache entry gone (evicted or corrupt): convert again.
                            stage.converter.invalidate(&item.path);
                            continue;
                        }
                    }
                }
            };
            stage.director.set_next(content);
            if !stage.director.wants_next() {
                self.showing.set(self.screen, item.path.clone());
                self.last_item = Some(item.path.clone());
                self.message = None;
                return;
            }
        }

        let pending = videos
            .iter()
            .filter(|v| !stage.converter.is_ready(&v.path) && !stage.converter.failed(&v.path))
            .count();
        self.message = Some(if pending > 0 {
            format!("preparing videos: {} of {} ready", videos.len() - pending, videos.len())
        } else {
            format!("drop pictures or videos in {}", cfg.folder.display())
        });
    }

    fn push_message(&self, cfg: &Config, out: &mut Vec<Instance>) {
        let (Some(msg), stage) = (&self.message, &self.stage) else { return };
        let (cols, rows) = (stage.params.cols as usize, stage.params.rows);
        let text: Vec<u8> = msg.bytes().take(cols).collect();
        let col0 = (cols - text.len()) / 2;
        let y = (rows / 2) as f32 * cfg.cell_height as f32;
        for (i, ch) in text.into_iter().enumerate() {
            out.push(Instance {
                pos: [(col0 + i) as f32 * cfg.cell_width as f32, y],
                color: [0.55, 0.55, 0.55, 1.0],
                glyph: ch as u32,
                _pad: [0; 3],
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_for(dir: &std::path::Path) -> Config {
        let mut c = Config::default();
        c.folder = dir.to_path_buf();
        c.fade_secs = 0.2;
        // Media tests: no built-in scenes unless a test ticks them.
        c.scenes.clear();
        c
    }

    fn run(show: &mut Show, cfg: &Config, frames: usize) -> Vec<Instance> {
        let mut out = Vec::new();
        for i in 0..frames {
            out.clear();
            show.frame(cfg, 0.25, i as f32 * 0.25, &mut out);
        }
        out
    }

    #[test]
    fn no_message_when_disabled() {
        let d = tempfile::tempdir().unwrap();
        let cfg = cfg_for(d.path());
        let mut s = Show::new(&cfg, 640, 400, false, Showing::default(), 0);
        assert!(run(&mut s, &cfg, 3).is_empty());
    }

    #[test]
    fn message_when_enabled() {
        let d = tempfile::tempdir().unwrap();
        let cfg = cfg_for(d.path());
        let mut s = Show::new(&cfg, 640, 400, true, Showing::default(), 0);
        assert!(!run(&mut s, &cfg, 3).is_empty());
    }

    fn is_message(out: &[Instance]) -> bool {
        !out.is_empty() && out.iter().all(|i| i.color == [0.55, 0.55, 0.55, 1.0])
    }

    #[test]
    fn scenes_play_with_empty_folder() {
        let d = tempfile::tempdir().unwrap();
        let mut cfg = cfg_for(d.path());
        cfg.scenes = vec!["plasma".into()];
        let mut s = Show::new(&cfg, 640, 400, false, Showing::default(), 0);
        assert!(!run(&mut s, &cfg, 4).is_empty());
        // The window plays it too, instead of the "drop pictures" hint.
        let mut w = Show::new(&cfg, 640, 400, true, Showing::default(), 0);
        let out = run(&mut w, &cfg, 4);
        assert!(!out.is_empty() && !is_message(&out));
    }

    #[test]
    fn no_scenes_when_disabled() {
        let d = tempfile::tempdir().unwrap();
        let mut cfg = cfg_for(d.path());
        cfg.scenes = Vec::new();
        let mut w = Show::new(&cfg, 640, 400, true, Showing::default(), 0);
        assert!(is_message(&run(&mut w, &cfg, 4)));
    }

    #[test]
    fn clip_style_leaves_colours_and_green_recolours_director_only() {
        let d = tempfile::tempdir().unwrap();
        image::RgbImage::from_pixel(64, 64, image::Rgb([255, 80, 20])).save(d.path().join("w.png")).unwrap();
        let clip = cfg_for(d.path());
        let mut green = clip.clone();
        green.colour_style = "green".into();
        // Same show, same moment (dt 0): only the style differs between the two frames.
        let mut show = Show::new(&clip, 640, 400, false, Showing::default(), 0);
        run(&mut show, &clip, 6);
        // The director reshuffles order and flicker alpha on every update, so
        // line the frames up by cell position and compare the colour only.
        let mut frame = |cfg: &Config| {
            let mut v = Vec::new();
            show.frame(cfg, 0.0, 1.25, &mut v);
            v.sort_by(|p, q| p.pos.partial_cmp(&q.pos).unwrap());
            v
        };
        let b = frame(&green);
        let a = frame(&clip);
        assert!(!a.is_empty() && a.len() == b.len());
        let base = colour::base("green", [0; 3]).unwrap();
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.pos, y.pos);
            let mut want = x.color;
            colour::apply(base, &mut want);
            assert_eq!(y.color[..3], want[..3]);
        }
        assert!(a.iter().any(|i| i.color[0] > i.color[1]), "clip keeps the image's own colour");
        // The waiting message stays grey whatever the style.
        let empty = tempfile::tempdir().unwrap();
        let mut cfg = cfg_for(empty.path());
        cfg.colour_style = "green".into();
        let msg = run(&mut Show::new(&cfg, 640, 400, true, Showing::default(), 0), &cfg, 3);
        assert!(!msg.is_empty() && msg.iter().all(|i| i.color == [0.55, 0.55, 0.55, 1.0]));
    }

    #[test]
    fn plays_an_image() {
        let d = tempfile::tempdir().unwrap();
        image::RgbImage::from_pixel(64, 64, image::Rgb([255, 255, 255])).save(d.path().join("w.png")).unwrap();
        let cfg = cfg_for(d.path());
        let mut s = Show::new(&cfg, 640, 400, false, Showing::default(), 0);
        assert!(!run(&mut s, &cfg, 4).is_empty());
    }

    fn three_images() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for n in ["a", "b", "c"] {
            image::RgbImage::from_pixel(64, 64, image::Rgb([255, 255, 255])).save(d.path().join(format!("{n}.png"))).unwrap();
        }
        d
    }

    #[test]
    fn two_screens_pick_different_items() {
        let d = three_images();
        let cfg = cfg_for(d.path());
        for _ in 0..20 {
            let showing = Showing::default();
            let mut a = Show::new(&cfg, 640, 400, false, showing.clone(), 0);
            let mut b = Show::new(&cfg, 640, 400, false, showing.clone(), 1);
            run(&mut a, &cfg, 1);
            run(&mut b, &cfg, 1);
            let (ka, kb) = (showing.current(0).expect("a picked"), showing.current(1).expect("b picked"));
            assert_ne!(ka, kb);
        }
    }

    #[test]
    fn two_items_two_screens_never_duplicate() {
        let d = tempfile::tempdir().unwrap();
        for n in ["a", "b"] {
            image::RgbImage::from_pixel(64, 64, image::Rgb([255, 255, 255])).save(d.path().join(format!("{n}.png"))).unwrap();
        }
        let cfg = cfg_for(d.path());
        let showing = Showing::default();
        let mut a = Show::new(&cfg, 640, 400, false, showing.clone(), 0);
        let mut b = Show::new(&cfg, 640, 400, false, showing.clone(), 1);
        run(&mut a, &cfg, 1);
        run(&mut b, &cfg, 1);
        for round in 0..20 {
            for (show, name) in [(&mut a, "a"), (&mut b, "b")] {
                show.skip();
                run(show, &cfg, 40);
                let (ka, kb) = (showing.current(0).unwrap(), showing.current(1).unwrap());
                assert_ne!(ka, kb, "round {round}: after {name} switched, both show {ka:?}");
            }
        }
    }

    #[test]
    fn duplicates_allowed_when_items_run_out() {
        let d = tempfile::tempdir().unwrap();
        image::RgbImage::from_pixel(64, 64, image::Rgb([255, 255, 255])).save(d.path().join("only.png")).unwrap();
        let cfg = cfg_for(d.path());
        let showing = Showing::default();
        let mut a = Show::new(&cfg, 640, 400, false, showing.clone(), 0);
        let mut b = Show::new(&cfg, 640, 400, false, showing.clone(), 1);
        assert!(!run(&mut a, &cfg, 4).is_empty());
        assert!(!run(&mut b, &cfg, 4).is_empty());
        assert_eq!(showing.current(0), showing.current(1));
    }

    #[test]
    fn dropped_show_frees_its_item() {
        let d = three_images();
        let cfg = cfg_for(d.path());
        let showing = Showing::default();
        let mut a = Show::new(&cfg, 640, 400, false, showing.clone(), 0);
        run(&mut a, &cfg, 1);
        assert!(showing.current(0).is_some());
        drop(a);
        assert!(showing.current(0).is_none());
    }
}
