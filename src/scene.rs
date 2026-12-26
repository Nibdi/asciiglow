//! Built-in scenes: animations drawn by the program itself (no video files).
//! Each frame is rendered as a small RGB image at the grid's sample size and
//! converted with `to_grid`, so threshold, ramp, braille and colour styles apply.

use crate::grid::{to_grid, to_grid_into, Frame, Grid, GridParams};
use image::RgbImage;

/// Glyphs Falling code draws with (when braille is off).
pub const RAIN_GLYPHS: &[u8] = b"01<>[]{}=+*#%&$@ABCDEFXZ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneKind {
    Plasma,
    Fire,
    Rain,
}

impl SceneKind {
    pub const ALL: [SceneKind; 3] = [SceneKind::Plasma, SceneKind::Fire, SceneKind::Rain];

    pub fn from_id(id: &str) -> Option<SceneKind> {
        SceneKind::ALL.into_iter().find(|k| k.id().eq_ignore_ascii_case(id.trim()))
    }

    /// The colour of every level.
    fn colours(self) -> Vec<[u8; 3]> {
        let colour = |v: f32| match self {
            // Blue when dim, violet and rose in between, gold at the peaks:
            // gold is bright by itself, so the peaks stay coloured.
            SceneKind::Plasma => shade(v.powf(1.3), 225.0 + v * 175.0),
            // Black, red, orange, yellow, white.
            SceneKind::Fire => [v * 2.6, v * 2.2 - 0.75, v * 3.0 - 2.3].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8),
            SceneKind::Rain if (1.0 - v) * RAIN_TAIL < RAIN_HEAD => [190, 255, 205],
            SceneKind::Rain => shade(v.powf(1.5), 135.0),
        };
        (0..LEVELS).map(|l| colour(l as f32 / (LEVELS - 1) as f32)).collect()
    }

    /// Name in the config file.
    pub fn id(self) -> &'static str {
        match self {
            SceneKind::Plasma => "plasma",
            SceneKind::Fire => "fire",
            SceneKind::Rain => "rain",
        }
    }

    /// Name in the settings window.
    pub fn label(self) -> &'static str {
        match self {
            SceneKind::Plasma => "Plasma",
            SceneKind::Fire => "Fire",
            SceneKind::Rain => "Falling code",
        }
    }
}

/// Falling code: share of the screen height a tail reaches, and its bright head.
const RAIN_TAIL: f32 = 0.45;
const RAIN_HEAD: f32 = 0.035;
/// Falling code letters change about this many times a second.
const RAIN_GLYPH_RATE: f32 = 5.0;
/// Steps between dark (0) and full (`LEVELS` - 1) of a scene's one value per cell.
/// Finer than the 8 bits a colour channel has, so the steps never show.
const LEVELS: usize = 4096;

/// A value in 0..1 as a level. Adding 2^23 leaves the rounded number in the low
/// bits, which the compiler can do for several cells at once, unlike a cast.
fn level(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * (LEVELS - 1) as f32 + 8_388_608.0).to_bits() as u16
}

pub struct Scene {
    kind: SceneKind,
    params: GridParams,
    /// Samples across and down: cols x rows, or 2cols x 4rows with braille.
    w: usize,
    h: usize,
    /// This frame's level per sample.
    levels: Vec<u16>,
    /// What a level looks like: the finished cell, and its colour for braille.
    cells: Vec<(u16, [u8; 4])>,
    colours: Vec<[u8; 3]>,
    /// Sample image and its cells, only used with braille.
    img: RgbImage,
    grid: Grid,
    /// Per-sample terms that never change (plasma).
    fixed: Vec<[f32; 2]>,
    frame: Frame,
    seed: u64,
    /// Start time taken from the seed, so each play begins somewhere else.
    t0: f32,
}

/// Small integer hash, mixed well enough for picking glyphs and rain speeds.
fn hash(a: u32, b: u32, c: u32) -> u32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77) ^ c.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    h
}

/// `hash` as a number in 0..1.
fn h01(a: u32, b: u32, c: u32) -> f32 {
    (hash(a, b, c) >> 8) as f32 / (1u32 << 24) as f32
}

/// Fully bright colour of this hue (degrees), a little short of full saturation.
fn hue_rgb(hue: f32) -> [f32; 3] {
    let h = hue.rem_euclid(360.0) / 60.0;
    let s = 0.75;
    // The middle channel: full at the sector edge it shares with the next hue.
    let x = 1.0 - s * (h % 2.0 - 1.0).abs();
    let lo = 1.0 - s;
    match h as u32 {
        0 => [1.0, x, lo],
        1 => [x, 1.0, lo],
        2 => [lo, 1.0, x],
        3 => [lo, x, 1.0],
        4 => [x, lo, 1.0],
        _ => [1.0, lo, x],
    }
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The colour of this hue whose luminance is `val` (0..1), so `to_grid`
/// picks its glyph and threshold from `val`. A colour too dark to reach `val`
/// at full strength is mixed with white, so bright areas still reach the top
/// of the ramp; only those areas lose saturation.
fn shade(val: f32, hue: f32) -> [u8; 3] {
    let c = hue_rgb(hue);
    let val = val.clamp(0.0, 1.0);
    let lum = luma(c);
    let (f, white) = if val <= lum { (val / lum, 0.0) } else { (1.0, (val - lum) / (1.0 - lum)) };
    c.map(|ch| {
        let v = ch * f;
        ((v + white * (1.0 - v)) * 255.0).round() as u8
    })
}

impl Scene {
    /// A scene for this grid, with frame 0 already rendered.
    pub fn new(kind: SceneKind, params: &GridParams, seed: u64) -> Scene {
        let (sx, sy) = if params.braille { (2, 4) } else { (1, 1) };
        let (w, h) = (params.cols.max(1) * sx, params.rows.max(1) * sy);
        let mut s = Scene {
            kind,
            params: params.clone(),
            w: w as usize,
            h: h as usize,
            levels: vec![0; (w * h) as usize],
            cells: Vec::new(),
            colours: kind.colours(),
            img: if params.braille { RgbImage::new(w, h) } else { RgbImage::default() },
            fixed: Vec::new(),
            grid: Grid { cols: params.cols, rows: params.rows, cells: Vec::new() },
            frame: Frame::default(),
            seed,
            t0: 0.0,
        };
        // One row holding every level, converted like any picture.
        let every = RgbImage::from_fn(LEVELS as u32, 1, |x, _| image::Rgb(s.colours[x as usize]));
        let every = to_grid(&every, &GridParams { cols: LEVELS as u32, rows: 1, braille: false, ..params.clone() }, false);
        s.frame.set(&every);
        s.cells = s.frame.glyphs.iter().copied().zip(s.frame.rgb.iter().copied()).collect();
        s.t0 = h01(s.seed32(), 77, 91) * 100.0;
        s.frame(0.0);
        s
    }

    fn seed32(&self) -> u32 {
        self.seed as u32 ^ (self.seed >> 32) as u32
    }

    /// The last rendered frame.
    pub fn last(&self) -> &Frame {
        &self.frame
    }

    /// Render the scene `t` seconds in and convert it to cells.
    pub fn frame(&mut self, t: f32) -> &Frame {
        let t = t + self.t0;
        match self.kind {
            SceneKind::Plasma => self.plasma(t),
            SceneKind::Fire => self.fire(t),
            SceneKind::Rain => self.rain(t),
        }
        if self.params.braille {
            for (px, l) in self.img.as_chunks_mut().0.iter_mut().zip(&self.levels) {
                *px = self.colours[*l as usize];
            }
            to_grid_into(&self.img, &self.params, false, &mut self.grid);
            self.frame.set(&self.grid);
            return &self.frame;
        }
        self.frame.glyphs.resize(self.levels.len(), 0);
        self.frame.rgb.resize(self.levels.len(), [0; 4]);
        for ((glyph, rgb), l) in self.frame.glyphs.iter_mut().zip(&mut self.frame.rgb).zip(&self.levels) {
            (*glyph, *rgb) = self.cells[*l as usize];
        }
        if self.kind == SceneKind::Rain {
            let seed = self.seed32();
            for (j, row) in self.frame.glyphs.chunks_mut(self.w).enumerate() {
                for (i, glyph) in row.iter_mut().enumerate().filter(|(_, g)| **g != 0) {
                    let (i, j) = (i as u32, j as u32);
                    let bucket = (t * RAIN_GLYPH_RATE + h01(i, j, seed) * 9.0) as u32;
                    *glyph = RAIN_GLYPHS[hash(i, j ^ bucket.wrapping_mul(0x01000193), seed) as usize % RAIN_GLYPHS.len()] as u16;
                }
            }
        }
        &self.frame
    }

    /// Screen aspect (width / height), from the sampling box.
    fn aspect(&self) -> f32 {
        self.params.box_w.max(1) as f32 / self.params.box_h.max(1) as f32
    }

    /// Four sines in blue, violet, rose and gold.
    fn plasma(&mut self, t: f32) {
        let (w, h) = (self.w, self.h);
        let asp = self.aspect();
        if self.fixed.is_empty() {
            // sin and cos of the rings around the centre, which only shift over time.
            let ring = |k: usize| {
                let x = (((k % w) as f32 + 0.5) / w as f32 - 0.5) * asp;
                let y = ((k / w) as f32 + 0.5) / h as f32 - 0.5;
                (x * x + y * y).sqrt() * 16.0
            };
            self.fixed = (0..w * h).map(|k| ring(k).sin_cos()).map(|(s, c)| [s, c]).collect();
        }
        let cols: Vec<[f32; 3]> = (0..w)
            .map(|i| {
                let x = ((i as f32 + 0.5) / w as f32 - 0.5) * asp;
                let a = x * 7.0 + t * 0.7;
                [(x * 9.0 + t).sin(), a.sin(), a.cos()]
            })
            .collect();
        let (ts, tc) = (t * 2.0).sin_cos();
        for (j, (row, ring)) in self.levels.chunks_exact_mut(w).zip(self.fixed.chunks_exact(w)).enumerate() {
            let y = (j as f32 + 0.5) / h as f32 - 0.5;
            let (r0, (rs, rc)) = ((y * 11.0 - t * 1.3).sin(), (y * 7.0).sin_cos());
            for ((l, c), g) in row.iter_mut().zip(&cols).zip(ring) {
                // sin((x + y) * 7 + 0.7t) and sin(ring - 2t) from their parts.
                let s = c[0] + r0 + (c[1] * rc + c[2] * rs) + (g[0] * tc - g[1] * ts);
                // Most of s lies in -2.5..2.5: spread that over the whole ramp.
                *l = level((s + 2.3) / 4.8);
            }
        }
    }

    /// Tongues of flame rising from the bottom: each column has its own
    /// flickering height, and two slanted wave patterns drift upward through
    /// the flame so it breaks into licks. White and yellow at the base,
    /// orange, then red, fading to black at the tips.
    fn fire(&mut self, t: f32) {
        let (w, h) = (self.w, self.h);
        let asp = self.aspect();
        let cols: Vec<[f32; 5]> = (0..w)
            .map(|i| {
                let x = (i as f32 + 0.5) / w as f32 * asp;
                // Flame height: sharp peaks where a sine crosses zero, so the
                // tongues are pointed, at two widths plus a quick flicker.
                let big = 1.0 - (x * 4.2 + t * 0.55 + (t * 0.37).sin()).sin().abs();
                let small = 1.0 - (x * 10.3 - t * 0.9).sin().abs();
                let flick = (x * 19.0 + t * 6.0).sin() * (t * 4.3 + x * 5.0).sin();
                let height = 0.3 + 0.38 * big * big + 0.2 * small * small * small + 0.04 * flick;
                let (a, b) = (x * 11.0, -x * 17.0);
                [1.0 / height, a.sin(), a.cos(), b.sin(), b.cos()]
            })
            .collect();
        for (j, row) in self.levels.chunks_exact_mut(w).enumerate() {
            let yy = 1.0 - (j as f32 + 0.5) / h as f32;
            // Both patterns move up the screen over time.
            let ((cs, cc), (ds, dc)) = (((yy - t * 0.55) * 13.0).sin_cos(), ((yy - t * 0.8) * 19.0).sin_cos());
            for (l, c) in row.iter_mut().zip(&cols) {
                // sin(a + c) and sin(b + d) from the column and row parts.
                let waves = (c[1] * cc + c[2] * cs) + (c[3] * dc + c[4] * ds);
                let rel = yy * c[0];
                // Hot at the base, cooling with height; the waves eat into
                // the flame more the higher up they are.
                *l = level(0.95 - rel * rel.sqrt() + waves * 0.3 * rel.min(1.2));
            }
        }
    }

    /// Green streams falling at their own speeds, each with a pale head and a fading tail.
    fn rain(&mut self, t: f32) {
        let (w, h) = (self.w, self.h);
        let seed = self.seed32();
        let heads: Vec<f32> = (0..w as u32)
            .map(|i| {
                let speed = 0.22 + h01(i, 1, seed) * 0.45;
                let off = h01(i, 3, seed) * 3.0;
                (t * speed + off) % 1.7 - 0.2
            })
            .collect();
        for (j, row) in self.levels.chunks_exact_mut(w).enumerate() {
            let v = (j as f32 + 0.5) / h as f32;
            for (l, head) in row.iter_mut().zip(&heads) {
                let d = head - v;
                // Level 0 (black) below the head; 1 at the tail's end and beyond.
                *l = if d < 0.0 { 0 } else { level(1.0 - d / RAIN_TAIL) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::grid::Cell;

    /// Scene `s` at `t`, as a grid.
    fn grid(s: &mut Scene, t: f32) -> Grid {
        let mut cells = vec![None; (s.params.cols * s.params.rows) as usize];
        for (i, glyph, rgb) in s.frame(t).lit() {
            cells[i] = Some(Cell { glyph, rgb });
        }
        Grid { cols: s.params.cols, rows: s.params.rows, cells }
    }

    fn params(braille: bool) -> GridParams {
        GridParams::from_config(&Config { braille, ..Config::default() }, 640, 400)
    }

    #[test]
    fn ids_round_trip() {
        for k in SceneKind::ALL {
            assert_eq!(SceneKind::from_id(k.id()), Some(k));
        }
        assert_eq!(SceneKind::from_id("rain").map(SceneKind::label), Some("Falling code"));
        assert_eq!(SceneKind::from_id("nope"), None);
    }

    #[test]
    fn frames_change_over_time() {
        for braille in [false, true] {
            for k in SceneKind::ALL {
                let mut s = Scene::new(k, &params(braille), 7);
                let a = s.frame(0.0).clone();
                let b = s.frame(1.0).clone();
                assert_ne!(a, b, "{k:?} braille {braille}");
            }
        }
    }

    #[test]
    fn grid_matches_params() {
        for braille in [false, true] {
            let p = params(braille);
            for k in SceneKind::ALL {
                let mut s = Scene::new(k, &p, 7);
                assert!(s.last().lit().count() > 0, "{k:?} frame 0 rendered by new");
                assert_eq!(s.frame(1.0).rgb.len(), s.frame(1.0).glyphs.len());
                let g = grid(&mut s, 1.0);
                assert_eq!((g.cols, g.rows), (p.cols, p.rows));
                assert_eq!(g.cells.len(), (p.cols * p.rows) as usize);
                assert!(!g.is_empty(), "{k:?} braille {braille}");
            }
        }
    }

    #[test]
    fn rain_uses_code_glyphs() {
        let mut s = Scene::new(SceneKind::Rain, &params(false), 3);
        for t in [0.0, 0.5, 2.0] {
            let g = grid(&mut s, t);
            assert!(!g.is_empty());
            for c in g.cells.iter().flatten() {
                assert!(c.glyph < 128 && RAIN_GLYPHS.contains(&(c.glyph as u8)), "{}", c.glyph);
            }
        }
        // Braille keeps its dot patterns.
        let mut s = Scene::new(SceneKind::Rain, &params(true), 3);
        assert!(grid(&mut s, 1.0).cells.iter().flatten().all(|c| (0x2800..=0x28ff).contains(&c.glyph)));
    }

    #[test]
    fn hues_are_right() {
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
        assert!(near(hue_rgb(0.0), [1.0, 0.25, 0.25]), "{:?}", hue_rgb(0.0));
        assert!(near(hue_rgb(60.0), [1.0, 1.0, 0.25]), "{:?}", hue_rgb(60.0));
        assert!(near(hue_rgb(120.0), [0.25, 1.0, 0.25]), "{:?}", hue_rgb(120.0));
        assert!(near(hue_rgb(240.0), [0.25, 0.25, 1.0]), "{:?}", hue_rgb(240.0));
        // Orange sits between red and yellow.
        let o = hue_rgb(30.0);
        assert!(o[0] > 0.99 && o[1] > 0.55 && o[1] < 0.7 && o[2] < 0.3, "{o:?}");
    }

    #[test]
    fn put_reaches_target_luminance() {
        // Blue is dark at full saturation; a bright blue must still reach the value.
        for hue in [0.0, 60.0, 240.0, 300.0] {
            for val in [0.1, 0.5, 0.95] {
                let buf = shade(val, hue);
                let lum = (0.2126 * buf[0] as f32 + 0.7152 * buf[1] as f32 + 0.0722 * buf[2] as f32) / 255.0;
                assert!((lum - val).abs() < 0.02, "hue {hue} val {val}: {buf:?} lum {lum}");
            }
        }
    }

    /// Share of lit cells whose glyph is the top of the ramp.
    fn top_share(g: &Grid, p: &GridParams) -> f32 {
        let top = *p.ramp.last().unwrap() as u16;
        let lit = g.cells.iter().flatten().count().max(1);
        g.cells.iter().flatten().filter(|c| c.glyph == top).count() as f32 / lit as f32
    }

    #[test]
    fn plasma_reaches_top_of_ramp() {
        let p = params(false);
        for t in [0.0, 3.0] {
            let mut s = Scene::new(SceneKind::Plasma, &p, 7);
            let share = top_share(&grid(&mut s, t), &p);
            assert!(share > 0.03, "t {t}: top glyph share {share}");
        }
    }

    #[test]
    fn fire_is_hot_at_base_and_dark_at_top() {
        let p = params(false);
        let mut s = Scene::new(SceneKind::Fire, &p, 7);
        for t in [0.0, 3.0] {
            let g = grid(&mut s, t);
            let row_lit = |r: u32| (0..g.cols).filter(|&c| g.cells[(r * g.cols + c) as usize].is_some()).count();
            // Bottom row fully lit with yellow/white (green channel high), top rows empty.
            assert_eq!(row_lit(g.rows - 1), g.cols as usize, "t {t}");
            assert_eq!(row_lit(0), 0, "t {t}");
            let bottom = &g.cells[((g.rows - 1) * g.cols) as usize..];
            let warm = bottom.iter().flatten().filter(|c| c.rgb[0] > 200 && c.rgb[1] > 150).count();
            assert!(warm * 10 > g.cols as usize * 8, "t {t}: {warm} warm of {}", g.cols);
            // Flame tongues: lit height differs clearly across the width.
            let heights: Vec<u32> = (0..g.cols)
                .map(|c| (0..g.rows).find(|&r| g.cells[(r * g.cols + c) as usize].is_some()).map_or(0, |r| g.rows - r))
                .collect();
            let (lo, hi) = (*heights.iter().min().unwrap(), *heights.iter().max().unwrap());
            assert!(hi >= lo + g.rows / 4, "t {t}: heights {lo}..{hi} of {}", g.rows);
            // Red tips: some lit cells are red with little green.
            assert!(g.cells.iter().flatten().any(|c| c.rgb[0] > 60 && (c.rgb[1] as u32) * 3 < c.rgb[0] as u32), "t {t}: no red");
        }
    }

    /// The scenes as plain formulas, one sample at a time: what `frame` must look like.
    fn by_formula(kind: SceneKind, p: &GridParams, seed: u32, t: f32) -> RgbImage {
        let (sx, sy) = if p.braille { (2, 4) } else { (1, 1) };
        let (w, h) = (p.cols * sx, p.rows * sy);
        let asp = p.box_w as f32 / p.box_h as f32;
        RgbImage::from_fn(w, h, |i, j| {
            let (u, v) = ((i as f32 + 0.5) / w as f32, (j as f32 + 0.5) / h as f32);
            image::Rgb(match kind {
                SceneKind::Plasma => {
                    let (x, y) = ((u - 0.5) * asp, v - 0.5);
                    let s = (x * 9.0 + t).sin() + (y * 11.0 - t * 1.3).sin() + ((x + y) * 7.0 + t * 0.7).sin() + ((x * x + y * y).sqrt() * 16.0 - t * 2.0).sin();
                    let v = ((s + 2.3) / 4.8).clamp(0.0, 1.0);
                    shade(v.powf(1.3), 225.0 + v * 175.0)
                }
                SceneKind::Fire => {
                    let (x, yy) = (u * asp, 1.0 - v);
                    let big = 1.0 - (x * 4.2 + t * 0.55 + (t * 0.37).sin()).sin().abs();
                    let small = 1.0 - (x * 10.3 - t * 0.9).sin().abs();
                    let flick = (x * 19.0 + t * 6.0).sin() * (t * 4.3 + x * 5.0).sin();
                    let rel = yy / (0.3 + 0.38 * big * big + 0.2 * small * small * small + 0.04 * flick);
                    let waves = (x * 11.0 + (yy - t * 0.55) * 13.0).sin() + ((yy - t * 0.8) * 19.0 - x * 17.0).sin();
                    let heat = (0.95 - rel.powf(1.5) + waves * 0.3 * rel.min(1.2)).clamp(0.0, 1.0);
                    [heat * 2.6, heat * 2.2 - 0.75, heat * 3.0 - 2.3].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
                }
                SceneKind::Rain => {
                    let d = (t * (0.22 + h01(i, 1, seed) * 0.45) + h01(i, 3, seed) * 3.0) % 1.7 - 0.2 - v;
                    if (0.0..RAIN_HEAD).contains(&d) {
                        [190, 255, 205]
                    } else if (0.0..RAIN_TAIL).contains(&d) {
                        shade((1.0 - d / RAIN_TAIL).powf(1.5), 135.0)
                    } else {
                        [0; 3]
                    }
                }
            })
        })
    }

    #[test]
    fn scenes_follow_their_formulas() {
        for braille in [false, true] {
            let p = params(braille);
            for k in SceneKind::ALL {
                let mut s = Scene::new(k, &p, 7);
                for t in [0.0, 1.3, 47.0] {
                    let want = to_grid(&by_formula(k, &p, 7, s.t0 + t), &p, false);
                    let got = grid(&mut s, t);
                    let far = got.cells.iter().zip(&want.cells).filter(|(a, b)| match (a, b) {
                        // Falling code picks its own letters.
                        (Some(a), Some(b)) => a.rgb.iter().zip(b.rgb).any(|(a, b)| a.abs_diff(b) > 2) || (a.glyph != b.glyph && k != SceneKind::Rain),
                        (a, b) => a.is_some() != b.is_some(),
                    });
                    let share = far.count() as f32 / want.cells.len() as f32;
                    assert!(share < 0.01, "{k:?} braille {braille} t {t}: {share} of the cells differ");
                }
            }
        }
    }
}
