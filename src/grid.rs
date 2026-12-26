//! RGB frame to a grid of ASCII cells: letterbox, scale, threshold, ramp,
//! coverage and the too-big edge fade.

use crate::config::Config;
use image::RgbImage;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// ASCII code of the ramp character, or a braille pattern U+2800..=U+28FF.
    pub glyph: u16,
    pub rgb: [u8; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub cols: u32,
    pub rows: u32,
    /// Row-major, len cols * rows.
    pub cells: Vec<Option<Cell>>,
}

impl Grid {
    /// Occupied cells / total cells; 0.0 for a zero-sized grid.
    pub fn coverage(&self) -> f32 {
        if self.cells.is_empty() {
            return 0.0;
        }
        self.cells.iter().filter(|c| c.is_some()).count() as f32 / self.cells.len() as f32
    }

    pub fn is_empty(&self) -> bool {
        self.cells.iter().all(|c| c.is_none())
    }
}

/// A grid laid out flat, so a playing video or scene can be handled several
/// cells at a time. Row-major.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    /// The letter of each cell; 0 where nothing is drawn.
    pub glyphs: Vec<u16>,
    /// Its colour; the fourth byte is unused.
    pub rgb: Vec<[u8; 4]>,
}

impl Frame {
    pub fn set(&mut self, g: &Grid) {
        self.glyphs.clear();
        self.glyphs.extend(g.cells.iter().map(|c| c.map_or(0, |c| c.glyph)));
        self.rgb.clear();
        self.rgb.extend(g.cells.iter().map(|c| c.map_or([0; 4], |Cell { rgb: [r, g, b], .. }| [r, g, b, 0])));
    }

    /// The drawn cells: index, letter and colour.
    pub fn lit(&self) -> impl Iterator<Item = (usize, u16, [u8; 3])> {
        let all = self.glyphs.iter().zip(&self.rgb).enumerate();
        all.filter(|(_, (g, _))| **g != 0).map(|(i, (g, [r, gr, b, _]))| (i, *g, [*r, *gr, *b]))
    }
}

/// How videos narrower than the screen are fitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zoom {
    /// Always fit whole (side bars on a wider screen).
    Off,
    /// Zoom to fill the width when content touches the video's side edges.
    Auto,
    /// Always zoom to fill the screen.
    Always,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GridParams {
    pub cols: u32,
    pub rows: u32,
    pub box_w: u32,
    pub box_h: u32,
    pub threshold: f32,
    pub ramp: Vec<u8>,
    pub coverage_limit: f32,
    pub too_big_scale: f32,
    pub edge_margin: f32,
    pub fade_width: f32,
    pub zoom: Zoom,
    /// Auto zoom when this share of a side edge is covered by content.
    pub zoom_edge: f32,
    /// Draw each cell as a 2x4 braille dot pattern instead of a ramp letter.
    pub braille: bool,
}

fn even_at_least_2(v: u32) -> u32 {
    (v & !1).max(2)
}

impl GridParams {
    /// Grid and sampling box for a window. The box has the window's pixel
    /// aspect at a third of its resolution, so a box pixel maps to a fixed
    /// screen spot.
    pub fn from_config(cfg: &Config, win_w: u32, win_h: u32) -> GridParams {
        let cols = (win_w / cfg.cell_width).max(1);
        let rows = (win_h / cfg.cell_height).max(1);
        GridParams {
            cols,
            rows,
            box_w: even_at_least_2(cols * cfg.cell_width / 3),
            box_h: even_at_least_2(rows * cfg.cell_height / 3),
            threshold: cfg.threshold,
            ramp: cfg.ramp.as_bytes().to_vec(),
            coverage_limit: cfg.coverage_limit,
            too_big_scale: cfg.too_big_scale,
            edge_margin: cfg.edge_margin,
            fade_width: cfg.fade_width,
            zoom: match cfg.zoom_fill.to_ascii_lowercase().as_str() {
                "off" => Zoom::Off,
                "always" => Zoom::Always,
                _ => Zoom::Auto,
            },
            zoom_edge: cfg.zoom_edge.clamp(0.0, 1.0),
            braille: cfg.braille,
        }
    }
}

/// Fit `src` inside a `box_w` x `box_h` black frame, keeping its aspect,
/// shrunk by `scale`, centred.
pub fn letterbox(src: &RgbImage, box_w: u32, box_h: u32, scale: f32) -> RgbImage {
    let mut out = RgbImage::new(box_w, box_h);
    let (sw, sh) = (src.width().max(1) as f32, src.height().max(1) as f32);
    let fit = (box_w as f32 / sw).min(box_h as f32 / sh) * scale;
    let w = ((sw * fit).round() as u32).clamp(1, box_w);
    let h = ((sh * fit).round() as u32).clamp(1, box_h);
    let resized = image::imageops::resize(src, w, h, image::imageops::FilterType::Triangle);
    let x = (box_w - w) / 2;
    let y = (box_h - h) / 2;
    image::imageops::replace(&mut out, &resized, x as i64, y as i64);
    out
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Brightness factor near the screen edges: 0 at or inside the margin,
/// rising smoothly to 1 over `fade_width`.
fn edge_factor(x: f32, y: f32, margin: f32, fade_width: f32) -> f32 {
    let d = x.min(1.0 - x).min(y).min(1.0 - y);
    if d <= margin {
        return 0.0;
    }
    smoothstep(0.0, 1.0, (d - margin) / fade_width.max(1e-6))
}

/// Ordered-dither levels (out of 8) for the 2x4 braille sub-blocks, [dy][dx].
const BRAILLE_DITHER: [[u8; 2]; 4] = [[0, 4], [6, 2], [1, 5], [7, 3]];
/// Braille dot bit for sub-block [dy][dx].
const BRAILLE_BITS: [[u16; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

/// Dot bits for the cell spanning x0..x1, y0..y1: each of its 2x4 sub-blocks
/// lights its dot when its luminance (times the edge factor `f`) is above the
/// threshold and its ordered-dither level.
fn braille_bits(frame: &RgbImage, x0: u32, x1: u32, y0: u32, y1: u32, t: f32, f: f32) -> u16 {
    let mut bits = 0;
    for (dy, row) in BRAILLE_DITHER.iter().enumerate() {
        let dy = dy as u32;
        let sy0 = (y0 + dy * (y1 - y0) / 4).min(y1 - 1);
        let sy1 = (y0 + (dy + 1) * (y1 - y0) / 4).max(sy0 + 1).min(y1);
        for (dx, level) in row.iter().enumerate() {
            let sx0 = (x0 + dx as u32 * (x1 - x0) / 2).min(x1 - 1);
            let sx1 = (x0 + (dx as u32 + 1) * (x1 - x0) / 2).max(sx0 + 1).min(x1);
            let mut sum = 0.0;
            for y in sy0..sy1 {
                for x in sx0..sx1 {
                    let px = frame.get_pixel(x, y).0;
                    sum += 0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32;
                }
            }
            let lum = sum / ((sy1 - sy0) * (sx1 - sx0)) as f32 / 255.0 * f;
            let dither = t + (1.0 - t) * (*level as f32 + 0.5) / 8.0;
            if lum > t && lum > dither {
                bits |= BRAILLE_BITS[dy as usize][dx];
            }
        }
    }
    bits
}

/// Convert a box-sized frame into cells. Each cell averages the box pixels it
/// covers; dark cells are empty, others get a ramp glyph by luminance. With
/// `p.braille` each cell gets a braille dot pattern instead (none lit = empty).
pub fn to_grid(frame: &RgbImage, p: &GridParams, fade: bool) -> Grid {
    let mut g = Grid { cols: p.cols, rows: p.rows, cells: Vec::new() };
    to_grid_into(frame, p, fade, &mut g);
    g
}

/// `to_grid` into an existing grid, reusing its cell buffer.
pub fn to_grid_into(frame: &RgbImage, p: &GridParams, fade: bool, out: &mut Grid) {
    let (fw, fh) = (frame.width(), frame.height());
    let ramp_len = p.ramp.len().max(2);
    let t = p.threshold.clamp(0.0, 0.999);
    out.cols = p.cols;
    out.rows = p.rows;
    let cells = &mut out.cells;
    cells.clear();
    cells.reserve((p.cols * p.rows) as usize);
    for r in 0..p.rows {
        let y0 = (r * fh / p.rows).min(fh.saturating_sub(1));
        let y1 = ((r + 1) * fh / p.rows).max(y0 + 1).min(fh);
        for c in 0..p.cols {
            let x0 = (c * fw / p.cols).min(fw.saturating_sub(1));
            let x1 = ((c + 1) * fw / p.cols).max(x0 + 1).min(fw);
            let mut sum = [0u64; 3];
            let mut n = 0u64;
            for y in y0..y1 {
                for x in x0..x1 {
                    let px = frame.get_pixel(x, y).0;
                    sum[0] += px[0] as u64;
                    sum[1] += px[1] as u64;
                    sum[2] += px[2] as u64;
                    n += 1;
                }
            }
            if n == 0 {
                cells.push(None);
                continue;
            }
            let mut rgb = [
                sum[0] as f32 / n as f32 / 255.0,
                sum[1] as f32 / n as f32 / 255.0,
                sum[2] as f32 / n as f32 / 255.0,
            ];
            if fade {
                let cx = (c as f32 + 0.5) / p.cols as f32;
                let cy = (r as f32 + 0.5) / p.rows as f32;
                let f = edge_factor(cx, cy, p.edge_margin, p.fade_width);
                rgb = [rgb[0] * f, rgb[1] * f, rgb[2] * f];
            }
            if p.braille {
                let f = if fade {
                    let cx = (c as f32 + 0.5) / p.cols as f32;
                    let cy = (r as f32 + 0.5) / p.rows as f32;
                    edge_factor(cx, cy, p.edge_margin, p.fade_width)
                } else {
                    1.0
                };
                let bits = braille_bits(frame, x0, x1, y0, y1, t, f);
                cells.push((bits != 0).then(|| Cell {
                    glyph: 0x2800 + bits,
                    rgb: [
                        (rgb[0] * 255.0).round() as u8,
                        (rgb[1] * 255.0).round() as u8,
                        (rgb[2] * 255.0).round() as u8,
                    ],
                }));
                continue;
            }
            let lum = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            if lum < t || lum <= 0.0 {
                cells.push(None);
                continue;
            }
            let idx = 1 + ((lum - t) / (1.0 - t) * (ramp_len - 1) as f32).floor() as usize;
            let idx = idx.min(ramp_len - 1);
            cells.push(Some(Cell {
                glyph: p.ramp.get(idx).copied().unwrap_or(b'@') as u16,
                rgb: [
                    (rgb[0] * 255.0).round() as u8,
                    (rgb[1] * 255.0).round() as u8,
                    (rgb[2] * 255.0).round() as u8,
                ],
            }));
        }
    }
}

/// Letterbox and convert a picture. If it covers more than the coverage limit
/// it is redone smaller with the edge fade; the bool says so.
pub fn convert_image(src: &RgbImage, p: &GridParams) -> (Grid, bool) {
    let g = to_grid(&letterbox(src, p.box_w, p.box_h, 1.0), p, false);
    if g.coverage() > p.coverage_limit {
        let small = letterbox(src, p.box_w, p.box_h, p.too_big_scale);
        (to_grid(&small, p, true), true)
    } else {
        (g, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_RAMP;
    use image::Rgb;

    fn params() -> GridParams {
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

    fn cell(g: &Grid, c: u32, r: u32) -> Option<Cell> {
        g.cells[(r * g.cols + c) as usize]
    }

    /// 160x80 black frame with a 40x40 square of `color` in the centre.
    fn centre_square(color: [u8; 3]) -> RgbImage {
        RgbImage::from_fn(160, 80, |x, y| {
            if (60..100).contains(&x) && (20..60).contains(&y) {
                Rgb(color)
            } else {
                Rgb([0, 0, 0])
            }
        })
    }

    fn occupied_span(g: &Grid) -> (u32, u32) {
        let (mut cs, mut rs) = (Vec::new(), Vec::new());
        for r in 0..g.rows {
            for c in 0..g.cols {
                if cell(g, c, r).is_some() {
                    cs.push(c);
                    rs.push(r);
                }
            }
        }
        if cs.is_empty() {
            return (0, 0);
        }
        let w = cs.iter().max().unwrap() - cs.iter().min().unwrap() + 1;
        let h = rs.iter().max().unwrap() - rs.iter().min().unwrap() + 1;
        (w, h)
    }

    fn braille_params() -> GridParams {
        GridParams { braille: true, ..params() }
    }

    #[test]
    fn braille_full_white_is_all_dots() {
        let g = to_grid(&RgbImage::from_pixel(160, 80, Rgb([255, 255, 255])), &braille_params(), false);
        assert!(g.cells.iter().all(|c| c.map(|c| c.glyph) == Some(0x28FF)));
    }

    #[test]
    fn braille_left_half() {
        // Cells are 4x4 box pixels: the left two columns of each are white.
        let frame = RgbImage::from_fn(160, 80, |x, _| if x % 4 < 2 { Rgb([255, 255, 255]) } else { Rgb([0, 0, 0]) });
        let g = to_grid(&frame, &braille_params(), false);
        let want = 0x2800 | 0x01 | 0x02 | 0x04 | 0x40;
        assert!(g.cells.iter().all(|c| c.map(|c| c.glyph) == Some(want)), "{:?}", g.cells[0]);
    }

    #[test]
    fn braille_black_is_empty() {
        let g = to_grid(&RgbImage::new(160, 80), &braille_params(), false);
        assert!(g.is_empty());
    }

    #[test]
    fn black_image_gives_empty_grid() {
        let (g, _) = convert_image(&RgbImage::new(100, 100), &params());
        assert!(g.is_empty());
        assert_eq!(g.coverage(), 0.0);
    }

    #[test]
    fn white_center_square_maps_to_densest() {
        let g = to_grid(&centre_square([255, 255, 255]), &params(), false);
        assert_eq!(cell(&g, 20, 10).unwrap().glyph, b'@' as u16);
        assert_eq!(cell(&g, 0, 0), None);
    }

    #[test]
    fn colour_is_carried() {
        let g = to_grid(&centre_square([255, 0, 0]), &params(), false);
        assert_eq!(cell(&g, 20, 10).unwrap().rgb, [255, 0, 0]);
    }

    #[test]
    fn mid_grey_maps_mid_ramp() {
        let g = to_grid(&RgbImage::from_pixel(160, 80, Rgb([128, 128, 128])), &params(), false);
        let glyph = cell(&g, 20, 10).unwrap().glyph;
        assert!(b"=+*".map(u16::from).contains(&glyph), "got {glyph}");
    }

    #[test]
    fn letterbox_keeps_aspect() {
        let (g, too_big) = convert_image(&RgbImage::from_pixel(100, 100, Rgb([255, 255, 255])), &params());
        assert!(!too_big);
        assert_eq!(occupied_span(&g), (20, 20));
    }

    #[test]
    fn too_big_scales_and_fades() {
        let p = params();
        let (g, too_big) = convert_image(&RgbImage::from_pixel(160, 80, Rgb([255, 255, 255])), &p);
        assert!(too_big);
        for r in 0..g.rows {
            for c in 0..g.cols {
                let x = (c as f32 + 0.5) / g.cols as f32;
                let y = (r as f32 + 0.5) / g.rows as f32;
                let d = x.min(1.0 - x).min(y).min(1.0 - y);
                if d <= p.edge_margin {
                    assert_eq!(cell(&g, c, r), None, "cell {c},{r} inside margin");
                }
            }
        }
        assert!(cell(&g, 20, 10).is_some());
    }

    #[test]
    fn zero_margin_and_fade_leave_edges_drawn() {
        let mut p = params();
        p.edge_margin = 0.0;
        p.fade_width = 0.0;
        let g = to_grid(&RgbImage::from_pixel(160, 80, Rgb([255, 255, 255])), &p, true);
        assert_eq!(cell(&g, 0, 0).unwrap().glyph, b'@' as u16);
        assert_eq!(g.coverage(), 1.0);
    }

    #[test]
    fn zoom_setting_from_config() {
        let mut cfg = Config::default();
        let z = |cfg: &Config| GridParams::from_config(cfg, 3440, 1440).zoom;
        assert_eq!(z(&cfg), Zoom::Auto);
        cfg.zoom_fill = "off".into();
        assert_eq!(z(&cfg), Zoom::Off);
        cfg.zoom_fill = "ALWAYS".into();
        assert_eq!(z(&cfg), Zoom::Always);
        cfg.zoom_fill = "banana".into();
        assert_eq!(z(&cfg), Zoom::Auto);
        cfg.zoom_edge = 0.4;
        assert_eq!(GridParams::from_config(&cfg, 3440, 1440).zoom_edge, 0.4);
    }

    #[test]
    fn small_item_not_too_big() {
        let (_, too_big) = convert_image(&centre_square([255, 255, 255]), &params());
        assert!(!too_big);
    }

    #[test]
    fn one_pixel_image_ok() {
        let (g, _) = convert_image(&RgbImage::from_pixel(1, 1, Rgb([255, 255, 255])), &params());
        assert_eq!(g.cells.len(), 800);
    }

    #[test]
    fn panorama_image_ok() {
        let (g, _) = convert_image(&RgbImage::from_pixel(10000, 100, Rgb([255, 255, 255])), &params());
        assert!(occupied_span(&g).1 <= 2);
    }

    #[test]
    fn portrait_into_ultrawide() {
        let p = GridParams::from_config(&Config::default(), 3440, 1440);
        assert_eq!((p.cols, p.rows, p.box_w, p.box_h), (286, 72, 1144, 480));
        let (g, _) = convert_image(&RgbImage::from_pixel(1080, 1920, Rgb([255, 255, 255])), &p);
        let (w, _) = occupied_span(&g);
        assert!(w > 0 && w < p.cols / 2, "span {w}");
    }
}
