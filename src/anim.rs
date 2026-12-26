//! Animation director: particles assemble an item, show it, scatter, and the
//! lingering ones become start positions for the next item.

use crate::cache::{Unpacker, VideoGrids};
use crate::grid::{Cell, Grid};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Instance {
    /// Cell top-left in pixels.
    pub pos: [f32; 2],
    /// Red, green, blue; the fourth is unused.
    pub rgb: [u8; 4],
    /// ASCII code or braille pattern.
    pub glyph: u16,
    /// 0 to 65535.
    pub alpha: u16,
}

impl Instance {
    pub fn new(pos: [f32; 2], [r, g, b]: [u8; 3], alpha: f32, glyph: u16) -> Instance {
        Instance { pos, rgb: [r, g, b, 0], glyph, alpha: (alpha.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16 }
    }
}

pub enum Content {
    Still(Grid),
    Video(VideoGrids),
    /// A built-in scene, rendered live each frame and played like a video.
    Scene(crate::scene::Scene),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Assemble,
    Show,
    Scatter,
    Idle,
}

#[derive(Clone, Copy, Debug)]
pub struct Timings {
    pub assemble: f32,
    pub scatter: f32,
    pub hold: f32,
    /// Some(secs): fade in and out in place instead of swarming.
    pub fade: Option<f32>,
    /// Minimum seconds a video cell keeps its letter before it may change.
    pub glyph_hold: f32,
    /// Each cell's hold is drawn from glyph_hold * (1 +- glyph_jitter).
    pub glyph_jitter: f32,
}

#[derive(Clone, Copy, Debug)]
struct Particle {
    pos: [f32; 2],
    start: [f32; 2],
    target: [f32; 2],
    vel: [f32; 2],
    glyph: u16,
    rgb: [u8; 3],
    alpha: f32,
    delay: f32,
    linger: bool,
    /// Seconds left of a shimmer dip.
    flicker: f32,
}

/// Seconds a video cell takes to fade in or out.
const CELL_FADE: f32 = 0.1;
/// Share of scattered particles that linger into the next assemble.
const LINGER_SHARE: f64 = 0.15;
const LINGER_ALPHA: f32 = 0.3;

/// A hold time within glyph_hold * (1 +- glyph_jitter).
fn draw_hold(rng: &mut StdRng, t: &Timings) -> f32 {
    let j = t.glyph_jitter.clamp(0.0, 1.0);
    let k = if j > 0.0 { rng.random_range(-j..=j) } else { 0.0 };
    t.glyph_hold * (1.0 + k)
}

fn ease_out_cubic(u: f32) -> f32 {
    1.0 - (1.0 - u).powi(3)
}

pub struct Director {
    cell_w: f32,
    cell_h: f32,
    cols: u32,
    timings: Timings,
    rng: StdRng,
    phase: Phase,
    /// Time in the current phase.
    t: f32,
    content: Option<Content>,
    /// The video frame shown now, unpacked, and its number.
    frame: Option<(usize, Grid)>,
    unpacker: Unpacker,
    particles: Vec<Particle>,
    leftovers: Vec<Particle>,
    /// Per-cell alpha while a video plays.
    cell_alpha: Vec<f32>,
    /// Last occupied content of each cell, so fading-out cells keep their look.
    cell_last: Vec<Option<Cell>>,
    /// Letter currently shown per video cell (0 = none yet) and when it last changed.
    cell_glyph: Vec<u16>,
    cell_changed: Vec<f32>,
    /// This cell's current hold time, redrawn within the jitter range on each change.
    cell_hold: Vec<f32>,
    size: [f32; 2],
    /// Show-phase time at which the item ends (hold time or video length).
    show_end: f32,
}

impl Director {
    pub fn new(cell_w: f32, cell_h: f32, cols: u32, rows: u32, timings: Timings, seed: u64) -> Director {
        Director {
            cell_w,
            cell_h,
            cols,
            timings,
            rng: StdRng::seed_from_u64(seed),
            phase: Phase::Idle,
            t: 0.0,
            content: None,
            frame: None,
            unpacker: Unpacker::default(),
            particles: Vec::new(),
            leftovers: Vec::new(),
            cell_alpha: Vec::new(),
            cell_last: Vec::new(),
            cell_glyph: Vec::new(),
            cell_changed: Vec::new(),
            cell_hold: Vec::new(),
            show_end: 0.0,
            size: [cols as f32 * cell_w, rows as f32 * cell_h],
        }
    }

    fn cell_pos(&self, idx: usize) -> [f32; 2] {
        let c = idx as u32 % self.cols;
        let r = idx as u32 / self.cols;
        [c as f32 * self.cell_w, r as f32 * self.cell_h]
    }

    fn first_frame(c: &Content) -> Option<Grid> {
        match c {
            Content::Still(g) => Some(g.clone()),
            Content::Video(v) => {
                let mut g = Grid { cols: 0, rows: 0, cells: Vec::new() };
                Unpacker::default().unpack(v, 0, &mut g).then_some(g)
            }
            Content::Scene(s) => Some(s.grid().clone()),
        }
    }

    /// Start assembling `c`. Content whose first frame is empty is ignored.
    pub fn set_next(&mut self, c: Content) {
        let Some(first) = Self::first_frame(&c) else { return };
        if first.is_empty() {
            return;
        }
        let mut recycled = std::mem::take(&mut self.leftovers).into_iter();
        let mut particles = Vec::new();
        for (idx, cell) in first.cells.iter().enumerate() {
            let Some(cell) = cell else { continue };
            let start = match recycled.next() {
                Some(p) => p.pos,
                None => [
                    self.rng.random_range(0.0..self.size[0].max(1.0)),
                    self.rng.random_range(0.0..self.size[1].max(1.0)),
                ],
            };
            particles.push(Particle {
                pos: start,
                start,
                target: self.cell_pos(idx),
                vel: [0.0, 0.0],
                glyph: cell.glyph,
                rgb: cell.rgb,
                alpha: 0.0,
                delay: self.rng.random_range(0.0..=0.4 * self.timings.assemble),
                linger: false,
                flicker: 0.0,
            });
        }
        self.cell_alpha = first.cells.iter().map(|c| if c.is_some() { 1.0 } else { 0.0 }).collect();
        self.cell_last = first.cells.clone();
        self.cell_glyph = first.cells.iter().map(|c| c.map_or(0, |c| c.glyph)).collect();
        self.cell_changed = vec![0.0; first.cells.len()];
        self.cell_hold = (0..first.cells.len()).map(|_| draw_hold(&mut self.rng, &self.timings)).collect();
        self.show_end = match &c {
            Content::Still(_) | Content::Scene(_) => self.timings.hold,
            Content::Video(v) => v.len() as f32 / v.fps.max(1) as f32,
        };
        if self.timings.fade.is_some() {
            for p in &mut particles {
                p.pos = p.target;
                p.alpha = 1.0;
            }
            self.phase = Phase::Show;
        } else {
            self.phase = Phase::Assemble;
        }
        self.particles = particles;
        self.frame = matches!(c, Content::Video(_)).then_some((0, first));
        self.content = Some(c);
        self.t = 0.0;
    }

    pub fn wants_next(&self) -> bool {
        self.phase == Phase::Idle
    }

    pub fn skip(&mut self) {
        match (self.timings.fade, self.phase) {
            (Some(f), Phase::Show) => self.show_end = self.show_end.min(self.t + f),
            (None, Phase::Assemble | Phase::Show) => self.begin_scatter(),
            _ => {}
        }
    }

    /// Fade-mode brightness envelope: ramps in from 0 and out to 0 at show_end.
    fn envelope(&self) -> f32 {
        match (self.timings.fade, self.phase) {
            (Some(f), Phase::Show) => {
                let f = f.max(1e-3);
                (self.t / f).min((self.show_end - self.t) / f).clamp(0.0, 1.0)
            }
            _ => 1.0,
        }
    }

    fn end_item(&mut self) {
        self.particles.clear();
        self.content = None;
        self.phase = Phase::Idle;
        self.t = 0.0;
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Whether the content changes while it shows (a video or a scene).
    fn animated(&self) -> bool {
        matches!(self.content, Some(Content::Video(_) | Content::Scene(_)))
    }

    /// Unpack the video frame for the current time. A damaged one leaves the last shown.
    fn seek(&mut self) {
        let Some(Content::Video(v)) = &self.content else { return };
        let i = ((self.t * v.fps as f32) as usize).min(v.len().saturating_sub(1));
        if let Some((shown, g)) = &mut self.frame
            && *shown != i
            && self.unpacker.unpack(v, i, g)
        {
            *shown = i;
        }
    }

    /// The video frame `seek` found, or the scene's last rendered frame.
    fn video_frame(&self) -> Option<&Grid> {
        match &self.content {
            Some(Content::Video(_)) => self.frame.as_ref().map(|(_, g)| g),
            Some(Content::Scene(s)) => Some(s.grid()),
            _ => None,
        }
    }

    fn begin_scatter(&mut self) {
        // A video's particles are rebuilt from the frame currently shown.
        self.seek();
        if let Some(frame) = self.video_frame().cloned() {
            self.particles = frame
                .cells
                .iter()
                .enumerate()
                .filter_map(|(idx, c)| c.map(|c| (idx, c)))
                .map(|(idx, c)| {
                    let pos = self.cell_pos(idx);
                    Particle {
                        pos,
                        start: pos,
                        target: pos,
                        vel: [0.0, 0.0],
                        glyph: c.glyph,
                        rgb: c.rgb,
                        alpha: self.cell_alpha.get(idx).copied().unwrap_or(1.0),
                        delay: 0.0,
                        linger: false,
                        flicker: 0.0,
                    }
                })
                .collect();
        }
        for p in &mut self.particles {
            p.vel = [self.rng.random_range(-60.0..=60.0), -self.rng.random_range(20.0..=80.0)];
            p.linger = self.rng.random_bool(LINGER_SHARE);
            p.flicker = 0.0;
        }
        self.phase = Phase::Scatter;
        self.t = 0.0;
    }

    pub fn update(&mut self, dt: f32) {
        self.t += dt;
        for p in &mut self.leftovers {
            p.pos[0] += p.vel[0] * dt;
            p.pos[1] += p.vel[1] * dt;
        }
        match self.phase {
            Phase::Idle => {}
            Phase::Assemble => {
                let total = self.timings.assemble;
                if self.t >= total {
                    for p in &mut self.particles {
                        p.pos = p.target;
                        p.alpha = 1.0;
                    }
                    self.phase = Phase::Show;
                    self.t = 0.0;
                    return;
                }
                for p in &mut self.particles {
                    let u = ((self.t - p.delay) / (total - p.delay).max(1e-3)).clamp(0.0, 1.0);
                    let e = ease_out_cubic(u);
                    p.pos = [
                        p.start[0] + (p.target[0] - p.start[0]) * e,
                        p.start[1] + (p.target[1] - p.start[1]) * e,
                    ];
                    p.alpha = u;
                }
            }
            Phase::Show => {
                if self.t >= self.show_end {
                    if self.timings.fade.is_some() {
                        self.end_item();
                    } else {
                        self.begin_scatter();
                    }
                    return;
                }
                if self.animated() {
                    if let Some(Content::Scene(s)) = &mut self.content {
                        s.frame(self.t);
                    }
                    self.seek();
                    let step = (dt / CELL_FADE).min(1.0);
                    let t = self.t;
                    let cells = match (&self.content, &self.frame) {
                        (Some(Content::Scene(s)), _) => &s.grid().cells,
                        (_, Some((_, g))) => &g.cells,
                        _ => return,
                    };
                    let state = self.cell_alpha.iter_mut().zip(&mut self.cell_last).zip(&mut self.cell_glyph);
                    let holds = self.cell_changed.iter_mut().zip(&mut self.cell_hold);
                    for ((cell, ((a, last), shown)), (changed, hold)) in cells.iter().zip(state).zip(holds) {
                        let Some(c) = cell else {
                            *a = (*a - step).max(0.0);
                            continue;
                        };
                        *a = (*a + step).min(1.0);
                        *last = *cell;
                        if c.glyph != *shown && (*shown == 0 || t - *changed >= *hold) {
                            *shown = c.glyph;
                            *changed = t;
                            *hold = draw_hold(&mut self.rng, &self.timings);
                        }
                    }
                } else {
                    for p in &mut self.particles {
                        p.flicker = (p.flicker - dt).max(0.0);
                        if self.rng.random_bool(0.002) {
                            p.flicker = 0.15;
                        }
                    }
                }
            }
            Phase::Scatter => {
                let total = self.timings.scatter;
                for p in &mut self.particles {
                    p.pos[0] += p.vel[0] * dt;
                    p.pos[1] += p.vel[1] * dt;
                    let fade = (1.0 - self.t / total).max(0.0);
                    p.alpha = if p.linger { fade.max(LINGER_ALPHA).min(p.alpha) } else { fade.min(p.alpha) };
                }
                if self.t >= total {
                    let mut kept: Vec<Particle> = std::mem::take(&mut self.particles)
                        .into_iter()
                        .filter(|p| p.linger)
                        .map(|mut p| {
                            p.alpha = LINGER_ALPHA;
                            p.vel = [p.vel[0] * 0.2, p.vel[1] * 0.2];
                            p
                        })
                        .collect();
                    self.leftovers.append(&mut kept);
                    self.content = None;
                    self.phase = Phase::Idle;
                    self.t = 0.0;
                }
            }
        }
    }

    /// Append this frame's glyph instances to `out`.
    pub fn instances(&self, out: &mut Vec<Instance>) {
        let particle = |p: &Particle, a: f32| Instance::new(p.pos, p.rgb, a, p.glyph);
        out.extend(self.leftovers.iter().map(|p| particle(p, p.alpha)));
        match self.phase {
            Phase::Idle => {}
            Phase::Show if self.animated() => {
                let env = self.envelope();
                let cols = self.cols.max(1) as usize;
                let rows = self.cell_alpha.chunks(cols).zip(self.cell_last.chunks(cols)).zip(self.cell_glyph.chunks(cols));
                for (r, ((alphas, lasts), glyphs)) in rows.enumerate() {
                    let y = r as f32 * self.cell_h;
                    out.extend(alphas.iter().zip(lasts).zip(glyphs).enumerate().filter_map(|(i, ((a, last), glyph))| {
                        let a = a * env;
                        // A cell that was ever lit has a letter in `glyph`.
                        last.filter(|_| a > 0.001).map(|c| Instance::new([i as f32 * self.cell_w, y], c.rgb, a, *glyph))
                    }));
                }
            }
            Phase::Show => {
                let breathe = 0.95 + 0.05 * (self.t * 0.8).cos();
                let env = self.envelope();
                if env <= 0.001 {
                    return;
                }
                for p in &self.particles {
                    let a = if p.flicker > 0.0 { 0.5 } else { breathe };
                    out.push(particle(p, a * env));
                }
            }
            Phase::Assemble | Phase::Scatter => {
                out.extend(self.particles.iter().filter(|p| p.alpha > 0.001).map(|p| particle(p, p.alpha)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Timings = Timings { assemble: 3.0, scatter: 2.5, hold: 12.0, fade: None, glyph_hold: 0.0, glyph_jitter: 0.0 };
    const F: Timings = Timings { assemble: 3.0, scatter: 2.5, hold: 12.0, fade: Some(0.5), glyph_hold: 0.0, glyph_jitter: 0.0 };

    /// 3 s video where cell (1,1) flips between '@' and '#' every frame.
    fn flicker_video() -> VideoGrids {
        let frames = (0..30)
            .map(|i| {
                let mut g = grid_with(&[(1, 1)]);
                g.cells[11] = Some(Cell { glyph: if i % 2 == 0 { b'@' as u16 } else { b'#' as u16 }, rgb: [255, 128, 0] });
                g
            })
            .collect::<Vec<_>>();
        VideoGrids::pack(10, &frames)
    }

    fn glyphs_seen(t: Timings, steps: usize) -> std::collections::HashSet<u16> {
        let mut d = Director::new(CW, CH, 10, 5, t, 42);
        d.set_next(Content::Video(flicker_video()));
        let mut seen = std::collections::HashSet::new();
        for _ in 0..steps {
            d.update(0.05);
            for i in collect(&d) {
                seen.insert(i.glyph);
            }
        }
        seen
    }

    #[test]
    fn scene_animates_for_hold_time() {
        use crate::scene::{Scene, SceneKind};
        let cfg = crate::config::Config::default();
        let p = crate::grid::GridParams::from_config(&cfg, 40 * cfg.cell_width, 12 * cfg.cell_height);
        let mut d = Director::new(CW, CH, p.cols, p.rows, F, 1);
        d.set_next(Content::Scene(Scene::new(SceneKind::Plasma, &p, 1)));
        assert_eq!(d.phase(), Phase::Show);
        d.update(1.0);
        let a: Vec<[u8; 4]> = collect(&d).iter().map(|i| i.rgb).collect();
        d.update(1.0);
        let b: Vec<[u8; 4]> = collect(&d).iter().map(|i| i.rgb).collect();
        assert!(!a.is_empty() && a != b, "the scene moves while it shows");
        for _ in 0..9 {
            d.update(1.0);
        }
        assert!(!d.wants_next(), "still showing before the hold time");
        d.update(1.5);
        assert!(d.wants_next(), "done after the hold time");
    }

    #[test]
    fn glyph_hold_locks_letters() {
        let held = Timings { glyph_hold: 0.5, ..F };
        assert_eq!(glyphs_seen(held, 9).len(), 1);
        assert_eq!(glyphs_seen(held, 14).len(), 2);
    }

    /// First letter-change time of every cell, all cells flipping each frame at 40 fps.
    fn first_changes(t: Timings) -> Vec<f32> {
        let frames = (0..120)
            .map(|i| Grid {
                cols: 10,
                rows: 5,
                cells: vec![Some(Cell { glyph: if i % 2 == 0 { b'@' as u16 } else { b'#' as u16 }, rgb: [255, 255, 255] }); 50],
            })
            .collect::<Vec<_>>();
        let mut d = Director::new(CW, CH, 10, 5, t, 7);
        d.set_next(Content::Video(VideoGrids::pack(40, &frames)));
        let mut first = vec![None; 50];
        let mut now = 0.0;
        for _ in 0..100 {
            d.update(0.01);
            now += 0.01;
            for (k, i) in collect(&d).iter().enumerate() {
                if i.glyph != b'@' as u16 && first[k].is_none() {
                    first[k] = Some(now);
                }
            }
        }
        first.into_iter().map(|f| f.expect("every cell changes")).collect()
    }

    #[test]
    fn glyph_hold_jitter_spreads_changes() {
        let times = first_changes(Timings { glyph_hold: 0.5, glyph_jitter: 0.25, ..F });
        let lo = times.iter().cloned().fold(f32::MAX, f32::min);
        let hi = times.iter().cloned().fold(0.0, f32::max);
        assert!(lo >= 0.37 && hi <= 0.68, "range {lo}..{hi}");
        assert!(hi - lo > 0.12, "not spread: {lo}..{hi}");
    }

    #[test]
    fn glyph_hold_no_jitter_changes_together() {
        let times = first_changes(Timings { glyph_hold: 0.5, glyph_jitter: 0.0, ..F });
        let lo = times.iter().cloned().fold(f32::MAX, f32::min);
        let hi = times.iter().cloned().fold(0.0, f32::max);
        assert!(hi - lo < 0.02, "{lo}..{hi}");
    }

    #[test]
    fn glyph_hold_zero_follows_every_frame() {
        assert_eq!(glyphs_seen(F, 9).len(), 2);
    }

    fn alphas(d: &Director) -> Vec<f32> {
        collect(d).iter().map(|i| i.alpha()).collect()
    }

    #[test]
    fn fade_mode_fades_in_place() {
        let mut d = Director::new(CW, CH, 10, 5, F, 42);
        d.set_next(Content::Still(grid_with(&SEVEN)));
        assert_eq!(d.phase(), Phase::Show);
        d.update(0.25);
        let inst = collect(&d);
        let mut got: Vec<[f32; 2]> = inst.iter().map(|i| i.pos).collect();
        got.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(got, positions(&SEVEN));
        assert!(inst.iter().all(|i| (i.alpha() - 0.5).abs() < 0.06), "{:?}", alphas(&d));
    }

    #[test]
    fn fade_mode_fades_out_then_requests_next() {
        let mut d = Director::new(CW, CH, 10, 5, F, 42);
        d.set_next(Content::Still(grid_with(&SEVEN)));
        d.update(1.0);
        d.update(F.hold - 1.0 - 0.1);
        assert!(alphas(&d).iter().all(|a| *a < 0.25 && *a > 0.1), "{:?}", alphas(&d));
        d.update(0.11);
        assert!(d.wants_next());
        assert!(collect(&d).is_empty());
    }

    #[test]
    fn fade_mode_video_fades_while_playing() {
        let a = grid_with(&[(1, 1)]);
        let b = grid_with(&[(5, 3)]);
        // 2 s video: frames 0..9 = a, 10..19 = b
        let mut frames = vec![a; 10];
        frames.extend(vec![b; 10]);
        let v = VideoGrids::pack(10, &frames);
        let mut d = Director::new(CW, CH, 10, 5, F, 42);
        d.set_next(Content::Video(v));
        d.update(0.1);
        d.update(1.75);
        let inst = collect(&d);
        assert_eq!(inst.len(), 1);
        assert_eq!(inst[0].pos, [5.0 * CW, 3.0 * CH]);
        assert!((inst[0].alpha() - 0.3).abs() < 0.06, "{}", inst[0].alpha());
        d.update(0.2);
        assert!(d.wants_next());
    }

    #[test]
    fn fade_mode_skip_fades_out_quickly() {
        let mut d = Director::new(CW, CH, 10, 5, F, 42);
        d.set_next(Content::Still(grid_with(&SEVEN)));
        d.update(2.0);
        d.skip();
        d.update(0.25);
        assert!(alphas(&d).iter().all(|a| *a < 0.6));
        d.update(0.3);
        assert!(d.wants_next());
    }
    impl Instance {
        fn alpha(&self) -> f32 {
            self.alpha as f32 / 65535.0
        }
    }

    const CW: f32 = 12.0;
    const CH: f32 = 20.0;

    fn grid_with(cells: &[(u32, u32)]) -> Grid {
        let mut g = Grid { cols: 10, rows: 5, cells: vec![None; 50] };
        for &(c, r) in cells {
            g.cells[(r * 10 + c) as usize] = Some(Cell { glyph: b'@' as u16, rgb: [255, 128, 0] });
        }
        g
    }

    fn director() -> Director {
        Director::new(CW, CH, 10, 5, T, 42)
    }

    fn collect(d: &Director) -> Vec<Instance> {
        let mut v = Vec::new();
        d.instances(&mut v);
        v
    }

    fn positions(cells: &[(u32, u32)]) -> Vec<[f32; 2]> {
        let mut v: Vec<[f32; 2]> = cells.iter().map(|&(c, r)| [c as f32 * CW, r as f32 * CH]).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v
    }

    const SEVEN: [(u32, u32); 7] = [(1, 1), (2, 1), (3, 1), (4, 2), (5, 2), (6, 3), (7, 4)];

    #[test]
    fn assemble_reaches_targets() {
        let mut d = director();
        d.set_next(Content::Still(grid_with(&SEVEN)));
        assert_eq!(d.phase(), Phase::Assemble);
        d.update(T.assemble + 0.01);
        assert_eq!(d.phase(), Phase::Show);
        let inst = collect(&d);
        let mut got: Vec<[f32; 2]> = inst.iter().map(|i| i.pos).collect();
        got.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let want = positions(&SEVEN);
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(&want) {
            assert!((g[0] - w[0]).abs() < 0.5 && (g[1] - w[1]).abs() < 0.5, "{g:?} vs {w:?}");
        }
        assert!(inst.iter().all(|i| i.alpha() > 0.95));
    }

    #[test]
    fn still_holds_then_scatters() {
        let mut d = director();
        d.set_next(Content::Still(grid_with(&SEVEN)));
        d.update(T.assemble + 0.01);
        d.update(T.hold + 0.01);
        assert_eq!(d.phase(), Phase::Scatter);
    }

    #[test]
    fn scatter_fades_and_requests_next() {
        let mut d = director();
        d.set_next(Content::Still(grid_with(&SEVEN)));
        d.update(T.assemble + 0.01);
        d.update(T.hold + 0.01);
        assert!(!d.wants_next());
        d.update(T.scatter + 0.01);
        assert!(d.wants_next());
        assert!(collect(&d).iter().all(|i| i.alpha() <= 0.31));
    }

    #[test]
    fn video_plays_frames_by_time() {
        let a = grid_with(&[(1, 1), (2, 2)]);
        let b = grid_with(&[(5, 3), (6, 4), (7, 4)]);
        let v = VideoGrids::pack(10, &[a.clone(), a, b.clone(), b]);
        let mut d = director();
        d.set_next(Content::Video(v));
        d.update(T.assemble + 0.01);
        assert_eq!(d.phase(), Phase::Show);
        d.update(0.35);
        assert_eq!(d.phase(), Phase::Show);
        let mut got: Vec<[f32; 2]> = collect(&d).iter().filter(|i| i.alpha() > 0.01).map(|i| i.pos).collect();
        got.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(got, positions(&[(5, 3), (6, 4), (7, 4)]));
    }

    #[test]
    fn empty_content_is_skipped() {
        let mut d = director();
        d.set_next(Content::Still(grid_with(&[])));
        assert!(d.wants_next());
        assert!(collect(&d).is_empty());
    }

    #[test]
    fn skip_jumps_to_scatter() {
        let mut d = director();
        d.set_next(Content::Still(grid_with(&SEVEN)));
        d.update(T.assemble + 0.01);
        d.skip();
        assert_eq!(d.phase(), Phase::Scatter);
    }

    #[test]
    fn instance_count_matches_cells() {
        let mut d = director();
        d.set_next(Content::Still(grid_with(&SEVEN)));
        d.update(T.assemble + 0.01);
        assert_eq!(collect(&d).len(), 7);
    }
}
