//! Built-in scenes: animations drawn by the program itself (no video files).
//! Each frame is rendered as a small RGB image at the grid's sample size and
//! converted with `to_grid`, so threshold, ramp, braille and colour styles apply.

use crate::grid::{to_grid_into, Grid, GridParams};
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
/// Precomputed terms per column and per row (see `col_terms`).
const TERMS: usize = 5;

pub struct Scene {
    kind: SceneKind,
    params: GridParams,
    /// Sample image: cols x rows, or 2cols x 4rows with braille.
    img: RgbImage,
    grid: Grid,
    seed: u64,
    /// Start time taken from the seed, so each play begins somewhere else.
    t0: f32,
    /// Per-column and per-row terms, `TERMS` per column or row, reused every frame.
    col_terms: Vec<f32>,
    row_terms: Vec<f32>,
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

/// Write a pixel of this hue whose luminance is `val` (0..1), so `to_grid`
/// picks its glyph and threshold from `val`. A colour too dark to reach `val`
/// at full strength is mixed with white, so bright areas still reach the top
/// of the ramp; only those areas lose saturation.
fn put(buf: &mut [u8], k: usize, val: f32, hue: f32) {
    let c = hue_rgb(hue);
    let val = val.clamp(0.0, 1.0);
    let lum = luma(c);
    let (f, white) = if val <= lum { (val / lum, 0.0) } else { (1.0, (val - lum) / (1.0 - lum)) };
    for (o, ch) in buf[k * 3..k * 3 + 3].iter_mut().zip(c) {
        let v = ch * f;
        *o = ((v + white * (1.0 - v)) * 255.0).round() as u8;
    }
}

impl Scene {
    /// A scene for this grid, with frame 0 already rendered.
    pub fn new(kind: SceneKind, params: &GridParams, seed: u64) -> Scene {
        let (sx, sy) = if params.braille { (2, 4) } else { (1, 1) };
        let (w, h) = (params.cols.max(1) * sx, params.rows.max(1) * sy);
        let mut s = Scene {
            kind,
            params: params.clone(),
            img: RgbImage::new(w, h),
            grid: Grid { cols: params.cols, rows: params.rows, cells: Vec::with_capacity((params.cols * params.rows) as usize) },
            seed,
            t0: 0.0,
            col_terms: vec![0.0; w as usize * TERMS],
            row_terms: vec![0.0; h as usize * TERMS],
        };
        s.t0 = h01(s.seed32(), 77, 91) * 100.0;
        s.frame(0.0);
        s
    }

    fn seed32(&self) -> u32 {
        self.seed as u32 ^ (self.seed >> 32) as u32
    }

    /// The last rendered frame.
    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    /// Render the scene `t` seconds in and convert it to cells.
    pub fn frame(&mut self, t: f32) -> &Grid {
        let t = t + self.t0;
        match self.kind {
            SceneKind::Plasma => self.plasma(t),
            SceneKind::Fire => self.fire(t),
            SceneKind::Rain => self.rain(t),
        }
        to_grid_into(&self.img, &self.params, false, &mut self.grid);
        if self.kind == SceneKind::Rain && !self.params.braille {
            let seed = self.seed32();
            let cols = self.grid.cols.max(1);
            for (k, cell) in self.grid.cells.iter_mut().enumerate() {
                let Some(c) = cell else { continue };
                let (i, j) = (k as u32 % cols, k as u32 / cols);
                let bucket = (t * RAIN_GLYPH_RATE + h01(i, j, seed) * 9.0) as u32;
                c.glyph = RAIN_GLYPHS[hash(i, j ^ bucket.wrapping_mul(0x01000193), seed) as usize % RAIN_GLYPHS.len()] as u16;
            }
        }
        &self.grid
    }

    /// Screen aspect (width / height), from the sampling box.
    fn aspect(&self) -> f32 {
        self.params.box_w.max(1) as f32 / self.params.box_h.max(1) as f32
    }

    /// Four sines in blue, violet, rose and gold.
    fn plasma(&mut self, t: f32) {
        let (w, h) = (self.img.width() as usize, self.img.height() as usize);
        let asp = self.aspect();
        for i in 0..w {
            let x = ((i as f32 + 0.5) / w as f32 - 0.5) * asp;
            let a = x * 7.0 + t * 0.7;
            self.col_terms[i * 3..i * 3 + 3].copy_from_slice(&[(x * 9.0 + t).sin(), a.sin(), a.cos()]);
        }
        for j in 0..h {
            let y = (j as f32 + 0.5) / h as f32 - 0.5;
            let b = y * 7.0;
            self.row_terms[j * 3..j * 3 + 3].copy_from_slice(&[(y * 11.0 - t * 1.3).sin(), b.sin(), b.cos()]);
        }
        let buf: &mut [u8] = &mut self.img;
        for j in 0..h {
            let y = (j as f32 + 0.5) / h as f32 - 0.5;
            let r = &self.row_terms[j * 3..j * 3 + 3];
            for i in 0..w {
                let x = ((i as f32 + 0.5) / w as f32 - 0.5) * asp;
                let c = &self.col_terms[i * 3..i * 3 + 3];
                // sin((x + y) * 7 + 0.7t) from the column and row parts.
                let diag = c[1] * r[2] + c[2] * r[1];
                let s = c[0] + r[0] + diag + ((x * x + y * y).sqrt() * 16.0 - t * 2.0).sin();
                // Most of s lies in -2.5..2.5: spread that over the whole ramp.
                let v = ((s + 2.3) / 4.8).clamp(0.0, 1.0);
                // Blue when dim, violet and rose in between, gold at the peaks:
                // gold is bright by itself, so the peaks stay coloured.
                put(buf, j * w + i, v.powf(1.3), 225.0 + v * 175.0);
            }
        }
    }

    /// Tongues of flame rising from the bottom: each column has its own
    /// flickering height, and two slanted wave patterns drift upward through
    /// the flame so it breaks into licks. White and yellow at the base,
    /// orange, then red, fading to black at the tips.
    fn fire(&mut self, t: f32) {
        let (w, h) = (self.img.width() as usize, self.img.height() as usize);
        let asp = self.aspect();
        for i in 0..w {
            let x = (i as f32 + 0.5) / w as f32 * asp;
            // Flame height: sharp peaks where a sine crosses zero, so the
            // tongues are pointed, at two widths plus a quick flicker.
            let big = 1.0 - (x * 4.2 + t * 0.55 + (t * 0.37).sin()).sin().abs();
            let small = 1.0 - (x * 10.3 - t * 0.9).sin().abs();
            let flick = (x * 19.0 + t * 6.0).sin() * (t * 4.3 + x * 5.0).sin();
            let height = 0.3 + 0.38 * big * big + 0.2 * small * small * small + 0.04 * flick;
            let (a, b) = (x * 11.0, -x * 17.0);
            self.col_terms[i * TERMS..i * TERMS + TERMS].copy_from_slice(&[height, a.sin(), a.cos(), b.sin(), b.cos()]);
        }
        for j in 0..h {
            let yy = 1.0 - (j as f32 + 0.5) / h as f32;
            // Both patterns move up the screen over time.
            let (c, d) = ((yy - t * 0.55) * 13.0, (yy - t * 0.8) * 19.0);
            self.row_terms[j * TERMS..j * TERMS + TERMS].copy_from_slice(&[yy, c.sin(), c.cos(), d.sin(), d.cos()]);
        }
        let buf: &mut [u8] = &mut self.img;
        for j in 0..h {
            let r = &self.row_terms[j * TERMS..j * TERMS + TERMS];
            let yy = r[0];
            for i in 0..w {
                let c = &self.col_terms[i * TERMS..i * TERMS + TERMS];
                // sin(a + c) and sin(b + d) from the column and row parts.
                let n1 = c[1] * r[2] + c[2] * r[1];
                let n2 = c[3] * r[4] + c[4] * r[3];
                let rel = yy / c[0];
                // Hot at the base, cooling with height; the waves eat into
                // the flame more the higher up they are.
                let heat = 1.0 - rel * rel.sqrt() + (n1 + n2) * 0.3 * rel.min(1.2) - 0.05;
                let k = (j * w + i) * 3;
                if heat <= 0.0 {
                    buf[k..k + 3].fill(0);
                    continue;
                }
                let heat = heat.min(1.0);
                // Black, red, orange, yellow, white.
                let rgb = [(heat * 2.6).min(1.0), (heat * 2.2 - 0.75).clamp(0.0, 1.0), (heat * 3.0 - 2.3).clamp(0.0, 1.0)];
                for (o, ch) in buf[k..k + 3].iter_mut().zip(rgb) {
                    *o = (ch * 255.0).round() as u8;
                }
            }
        }
    }

    /// Green streams falling at their own speeds, each with a pale head and a fading tail.
    fn rain(&mut self, t: f32) {
        let (w, h) = (self.img.width() as usize, self.img.height() as usize);
        let seed = self.seed32();
        for i in 0..w {
            let speed = 0.22 + h01(i as u32, 1, seed) * 0.45;
            let off = h01(i as u32, 3, seed) * 3.0;
            self.col_terms[i * 3] = (t * speed + off) % 1.7 - 0.2;
        }
        let buf: &mut [u8] = &mut self.img;
        for j in 0..h {
            let v = (j as f32 + 0.5) / h as f32;
            for i in 0..w {
                let d = self.col_terms[i * 3] - v;
                let k = j * w + i;
                if (0.0..RAIN_HEAD).contains(&d) {
                    buf[k * 3..k * 3 + 3].copy_from_slice(&[190, 255, 205]);
                } else if (0.0..RAIN_TAIL).contains(&d) {
                    put(buf, k, (1.0 - d / RAIN_TAIL).powf(1.5), 135.0);
                } else {
                    buf[k * 3..k * 3 + 3].fill(0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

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
                assert!(!s.grid().is_empty(), "{k:?} frame 0 rendered by new");
                let g = s.frame(1.0);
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
            let g = s.frame(t);
            assert!(!g.is_empty());
            for c in g.cells.iter().flatten() {
                assert!(c.glyph < 128 && RAIN_GLYPHS.contains(&(c.glyph as u8)), "{}", c.glyph);
            }
        }
        // Braille keeps its dot patterns.
        let mut s = Scene::new(SceneKind::Rain, &params(true), 3);
        assert!(s.frame(1.0).cells.iter().flatten().all(|c| (0x2800..=0x28ff).contains(&c.glyph)));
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
                let mut buf = [0u8; 3];
                put(&mut buf, 0, val, hue);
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
            let share = top_share(s.frame(t), &p);
            assert!(share > 0.03, "t {t}: top glyph share {share}");
        }
    }

    #[test]
    fn fire_is_hot_at_base_and_dark_at_top() {
        let p = params(false);
        let mut s = Scene::new(SceneKind::Fire, &p, 7);
        for t in [0.0, 3.0] {
            let g = s.frame(t).clone();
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
}
