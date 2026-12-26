//! Animation director: particles assemble an item, show it, scatter, and the
//! lingering ones become start positions for the next item.

use crate::cache::{Unpacker, VideoGrids};
use crate::grid::{Frame, Grid};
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

/// A letter at its own place in the grid: cell `i` of the list is grid cell `i`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CellLetter {
    pub rgb: [u8; 4],
    pub glyph: u16,
    /// 0 to 65535; 0 is not drawn.
    pub alpha: u16,
}

/// Everything drawn in one frame.
#[derive(Default)]
pub struct Letters {
    /// Every grid cell, dark ones too, or empty when no video or scene plays.
    pub cells: Vec<CellLetter>,
    /// How many of them make a row.
    pub cols: u32,
    /// Letters anywhere on the screen.
    pub loose: Vec<Instance>,
}

impl Letters {
    pub fn clear(&mut self) {
        self.cells.clear();
        self.loose.clear();
    }
}

/// 0..1 as 0..65535. Adding 2^23 leaves the rounded number in the low bits,
/// which the compiler can do for several letters at once, unlike a cast.
fn alpha16(a: f32) -> u16 {
    (a.clamp(0.0, 1.0) * 65535.0 + 8_388_608.0).to_bits() as u16
}

impl Instance {
    pub fn new(pos: [f32; 2], [r, g, b]: [u8; 3], alpha: f32, glyph: u16) -> Instance {
        Instance { pos, rgb: [r, g, b, 0], glyph, alpha: alpha16(alpha) }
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
/// Cells looked at together for letter changes, at most 32.
const BLOCK: usize = 16;
/// Share of scattered particles that linger into the next assemble.
const LINGER_SHARE: f64 = 0.15;
const LINGER_ALPHA: f32 = 0.3;

/// Whether a cell showing `shown` takes the letter `new` at `t`.
fn letter_changes(new: u16, shown: u16, due: f32, t: f32) -> bool {
    (new != shown) & (new != 0) & (t >= due)
}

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
    frame: Option<(usize, Frame)>,
    unpacker: Unpacker,
    particles: Vec<Particle>,
    leftovers: Vec<Particle>,
    /// Per-cell alpha while a video plays.
    cell_alpha: Vec<f32>,
    /// Last colour of each cell, so fading-out cells keep their look.
    cell_rgb: Vec<[u8; 4]>,
    /// Letter currently shown per video cell (0 = none yet).
    cell_glyph: Vec<u16>,
    /// When it may change next: its hold time is redrawn within the jitter
    /// range on each change.
    cell_due: Vec<f32>,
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
            cell_rgb: Vec::new(),
            cell_glyph: Vec::new(),
            cell_due: Vec::new(),
            show_end: 0.0,
            size: [cols as f32 * cell_w, rows as f32 * cell_h],
        }
    }

    fn cell_pos(&self, idx: usize) -> [f32; 2] {
        let c = idx as u32 % self.cols;
        let r = idx as u32 / self.cols;
        [c as f32 * self.cell_w, r as f32 * self.cell_h]
    }

    /// Start assembling `c`. Content whose first frame is empty is ignored.
    pub fn set_next(&mut self, c: Content) {
        let mut first = Frame::default();
        match &c {
            Content::Still(g) => first.set(g),
            // A damaged one stays empty.
            Content::Video(v) => _ = self.unpacker.unpack(v, 0, &mut first),
            Content::Scene(s) => first = s.last().clone(),
        }
        if first.lit().next().is_none() {
            return;
        }
        let mut recycled = std::mem::take(&mut self.leftovers).into_iter();
        let mut particles = Vec::new();
        for (idx, glyph, rgb) in first.lit() {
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
                glyph,
                rgb,
                alpha: 0.0,
                delay: self.rng.random_range(0.0..=0.4 * self.timings.assemble),
                linger: false,
                flicker: 0.0,
            });
        }
        self.cell_alpha = first.glyphs.iter().map(|g| if *g != 0 { 1.0 } else { 0.0 }).collect();
        self.cell_rgb = first.rgb.clone();
        self.cell_glyph = first.glyphs.clone();
        let mut due = |glyph: &u16| {
            let hold = draw_hold(&mut self.rng, &self.timings);
            // A dark cell takes its first letter at once.
            if *glyph != 0 { hold } else { f32::NEG_INFINITY }
        };
        self.cell_due = first.glyphs.iter().map(&mut due).collect();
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
    fn video_frame(&self) -> Option<&Frame> {
        match &self.content {
            Some(Content::Video(_)) => self.frame.as_ref().map(|(_, g)| g),
            Some(Content::Scene(s)) => Some(s.last()),
            _ => None,
        }
    }

    fn begin_scatter(&mut self) {
        // A video's particles are rebuilt from the frame currently shown.
        self.seek();
        if let Some(frame) = self.video_frame().cloned() {
            self.particles = frame
                .lit()
                .map(|(idx, glyph, rgb)| {
                    let pos = self.cell_pos(idx);
                    Particle {
                        pos,
                        start: pos,
                        target: pos,
                        vel: [0.0, 0.0],
                        glyph,
                        rgb,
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
                    let frame = match (&self.content, &self.frame) {
                        (Some(Content::Scene(s)), _) => s.last(),
                        (_, Some((_, f))) => f,
                        _ => return,
                    };
                    // No branches here, so that several cells are done at once.
                    let state = self.cell_alpha.iter_mut().zip(&mut self.cell_rgb);
                    for ((glyph, rgb), (a, shown)) in frame.glyphs.iter().zip(&frame.rgb).zip(state) {
                        let lit = *glyph != 0;
                        *a = (*a + if lit { step } else { -step }).clamp(0.0, 1.0);
                        let keep = if lit { 0 } else { u32::MAX };
                        *shown = (u32::from_ne_bytes(*rgb) & !keep | u32::from_ne_bytes(*shown) & keep).to_ne_bytes();
                    }
                    let t = self.t;
                    let (new, new_end) = frame.glyphs.as_chunks::<BLOCK>();
                    let (shown, shown_end) = self.cell_glyph.as_chunks_mut::<BLOCK>();
                    let (due, due_end) = self.cell_due.as_chunks_mut::<BLOCK>();
                    let mut hold = || t + draw_hold(&mut self.rng, &self.timings);
                    for ((new, shown), due) in new.iter().zip(shown).zip(due) {
                        // One bit per cell, then straight to the cells that change.
                        let mut changes = 0u32;
                        for i in 0..BLOCK {
                            changes |= u32::from(letter_changes(new[i], shown[i], due[i], t)) << i;
                        }
                        while changes != 0 {
                            let i = changes.trailing_zeros() as usize % BLOCK;
                            changes &= changes - 1;
                            (shown[i], due[i]) = (new[i], hold());
                        }
                    }
                    for ((new, shown), due) in new_end.iter().zip(shown_end).zip(due_end) {
                        if letter_changes(*new, *shown, *due, t) {
                            (*shown, *due) = (*new, hold());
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

    /// Append this frame's letters to `out`.
    pub fn letters(&self, out: &mut Letters) {
        let particle = |p: &Particle, a: f32| Instance::new(p.pos, p.rgb, a, p.glyph);
        out.loose.extend(self.leftovers.iter().map(|p| particle(p, p.alpha)));
        match self.phase {
            Phase::Idle => {}
            Phase::Show if self.animated() => {
                let env = self.envelope();
                out.cols = self.cols;
                let state = self.cell_alpha.iter().zip(&self.cell_rgb).zip(&self.cell_glyph);
                out.cells.extend(state.map(|((a, rgb), glyph)| CellLetter { rgb: *rgb, glyph: *glyph, alpha: alpha16(a * env) }));
            }
            Phase::Show => {
                let breathe = 0.95 + 0.05 * (self.t * 0.8).cos();
                let env = self.envelope();
                if env <= 0.001 {
                    return;
                }
                for p in &self.particles {
                    let a = if p.flicker > 0.0 { 0.5 } else { breathe };
                    out.loose.push(particle(p, a * env));
                }
            }
            Phase::Assemble | Phase::Scatter => {
                out.loose.extend(self.particles.iter().filter(|p| p.alpha > 0.001).map(|p| particle(p, p.alpha)));
            }
        }
    }
}

#[cfg(test)]
impl Letters {
    /// Every letter that is drawn, with its place on the screen.
    pub fn all(&self, cell: [f32; 2]) -> Vec<Instance> {
        let place = |i: usize| [(i as u32 % self.cols) as f32 * cell[0], (i as u32 / self.cols) as f32 * cell[1]];
        let cells = self.cells.iter().enumerate().filter(|(_, c)| c.alpha > 65);
        let cells = cells.map(|(i, c)| Instance { pos: place(i), rgb: c.rgb, glyph: c.glyph, alpha: c.alpha });
        self.loose.iter().copied().chain(cells).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Cell;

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
        let mut v = Letters::default();
        d.letters(&mut v);
        v.all([d.cell_w, d.cell_h])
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
