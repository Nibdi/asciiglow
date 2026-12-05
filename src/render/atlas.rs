//! Glyph atlas: printable ASCII and the braille patterns rasterised once into
//! an R8 texture.

pub const FIRST: u32 = 32;
pub const LAST: u32 = 126;
pub const ATLAS_COLS: u32 = 16;
pub const BRAILLE_FIRST: u32 = 0x2800;
pub const BRAILLE_LAST: u32 = 0x28FF;
/// Atlas slot of the first braille pattern, right after printable ASCII.
pub const BRAILLE_SLOT: u32 = LAST - FIRST + 1;

/// DejaVu Sans braille patterns only (U+2800..=U+28FF).
pub const BRAILLE_FONT: &[u8] = include_bytes!("../../assets/DejaVuSans-Braille.ttf");

pub struct Atlas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub cell_w: u32,
    pub cell_h: u32,
}

impl Atlas {
    /// Rasterise printable ASCII into a 16-column grid of `cell_w` x `cell_h`
    /// cells, each glyph centred horizontally on a shared baseline, then the
    /// 256 braille patterns, scaled and centred so the full pattern fills the cell.
    pub fn build(font_bytes: &[u8], braille_font: &[u8], cell_w: u32, cell_h: u32) -> Atlas {
        let font = fontdue::Font::from_bytes(font_bytes, fontdue::FontSettings::default())
            .expect("bundled font parses");
        let count = BRAILLE_SLOT + (BRAILLE_LAST - BRAILLE_FIRST + 1);
        let rows = count.div_ceil(ATLAS_COLS);
        let (width, height) = (ATLAS_COLS * cell_w, rows * cell_h);
        let mut pixels = vec![0u8; (width * height) as usize];

        // Largest size whose advance fits the cell width and height fits 85%.
        let mut px = cell_h as f32 * 0.85;
        let adv = font.metrics('M', px).advance_width;
        if adv > cell_w as f32 * 0.95 {
            px *= cell_w as f32 * 0.95 / adv;
        }
        let lm = font.horizontal_line_metrics(px);
        let (ascent, descent) = lm.map(|l| (l.ascent, l.descent)).unwrap_or((px * 0.8, -px * 0.2));
        let baseline = ((cell_h as f32 - (ascent - descent)) / 2.0 + ascent).round() as i32;

        let mut blit = |slot: u32, gx: i32, gy: i32, m: &fontdue::Metrics, bitmap: &[u8]| {
            let ox = ((slot % ATLAS_COLS) * cell_w) as i32;
            let oy = ((slot / ATLAS_COLS) * cell_h) as i32;
            for y in 0..m.height as i32 {
                for x in 0..m.width as i32 {
                    let (cx, cy) = (gx + x, gy + y);
                    if cx < 0 || cy < 0 || cx >= cell_w as i32 || cy >= cell_h as i32 {
                        continue;
                    }
                    let v = bitmap[(y * m.width as i32 + x) as usize];
                    let idx = ((oy + cy) as u32 * width + (ox + cx) as u32) as usize;
                    pixels[idx] = v;
                }
            }
        };

        for code in FIRST..=LAST {
            let ch = char::from_u32(code).unwrap();
            let (m, bitmap) = font.rasterize(ch, px);
            let gx = ((cell_w as f32 - m.advance_width) / 2.0).round() as i32 + m.xmin;
            let gy = baseline - (m.height as i32 + m.ymin);
            blit(code - FIRST, gx, gy, &m, &bitmap);
        }

        // Braille: size so the full pattern (all 8 dots) fills 90% of the cell
        // on its tighter side, then centre that pattern's box; every pattern
        // shares the same origin so the dots line up.
        let bfont = fontdue::Font::from_bytes(braille_font, fontdue::FontSettings::default())
            .expect("bundled braille font parses");
        let full = char::from_u32(BRAILLE_LAST).unwrap();
        let r = bfont.metrics(full, 100.0);
        let bpx = 100.0 * (cell_w as f32 * 0.9 / r.width.max(1) as f32).min(cell_h as f32 * 0.9 / r.height.max(1) as f32);
        let fm = bfont.metrics(full, bpx);
        let origin_x = ((cell_w as f32 - fm.width as f32) / 2.0).round() as i32 - fm.xmin;
        let origin_y = ((cell_h as f32 - fm.height as f32) / 2.0).round() as i32 + fm.height as i32 + fm.ymin;
        for code in BRAILLE_FIRST..=BRAILLE_LAST {
            let ch = char::from_u32(code).unwrap();
            let (m, bitmap) = bfont.rasterize(ch, bpx);
            let gx = origin_x + m.xmin;
            let gy = origin_y - (m.height as i32 + m.ymin);
            blit(BRAILLE_SLOT + code - BRAILLE_FIRST, gx, gy, &m, &bitmap);
        }
        Atlas { width, height, pixels, cell_w, cell_h }
    }

    /// Atlas slot of a glyph: ASCII 32..=126 at 0..95, braille U+2800..=U+28FF
    /// at 95..351, anything else at '?'. text.wgsl does the same.
    pub fn slot(glyph: u32) -> u32 {
        if (FIRST..=LAST).contains(&glyph) {
            glyph - FIRST
        } else if (BRAILLE_FIRST..=BRAILLE_LAST).contains(&glyph) {
            BRAILLE_SLOT + glyph - BRAILLE_FIRST
        } else {
            b'?' as u32 - FIRST
        }
    }

    /// (x0, y0, x1, y1) in 0..1. Glyphs outside ASCII 32..=126 and braille
    /// U+2800..=U+28FF map to '?'.
    pub fn uv(&self, glyph: u32) -> [f32; 4] {
        let i = Atlas::slot(glyph);
        let x0 = ((i % ATLAS_COLS) * self.cell_w) as f32 / self.width as f32;
        let y0 = ((i / ATLAS_COLS) * self.cell_h) as f32 / self.height as f32;
        [x0, y0, x0 + self.cell_w as f32 / self.width as f32, y0 + self.cell_h as f32 / self.height as f32]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const FONT: &[u8] = include_bytes!("../../assets/DejaVuSansMono.ttf");

    fn region_max(a: &Atlas, g: u32) -> u8 {
        let [x0, y0, x1, y1] = a.uv(g);
        let (px0, py0) = ((x0 * a.width as f32) as u32, (y0 * a.height as f32) as u32);
        let (px1, py1) = ((x1 * a.width as f32) as u32, (y1 * a.height as f32) as u32);
        let mut m = 0;
        for y in py0..py1 {
            for x in px0..px1 {
                m = m.max(a.pixels[(y * a.width + x) as usize]);
            }
        }
        m
    }

    #[test]
    fn atlas_has_all_printable_ascii() {
        let a = Atlas::build(FONT, BRAILLE_FONT, 12, 20);
        assert_eq!((a.width, a.height), (16 * 12, 22 * 20));
        assert_ne!(a.uv(b'@' as u32), a.uv(b'#' as u32));
    }

    #[test]
    fn atlas_glyph_has_ink() {
        let a = Atlas::build(FONT, BRAILLE_FONT, 12, 20);
        assert!(region_max(&a, b'@' as u32) > 128);
        assert!(region_max(&a, b' ' as u32) < 10);
    }

    #[test]
    fn atlas_has_braille() {
        let a = Atlas::build(FONT, BRAILLE_FONT, 12, 20);
        assert_ne!(a.uv(0x28FF), a.uv(b'?' as u32));
        assert_ne!(a.uv(0x28FF), a.uv(0x2800));
        assert!(region_max(&a, 0x28FF) > 128);
        assert!(region_max(&a, 0x2800) < 10);
    }

    #[test]
    fn out_of_range_glyph_maps_to_question() {
        let a = Atlas::build(FONT, BRAILLE_FONT, 12, 20);
        assert_eq!(a.uv(7), a.uv(b'?' as u32));
    }
}
