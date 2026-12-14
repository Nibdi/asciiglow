//! The screen sizes the settings window can preview, and its layout numbers.

use crate::config::Config;
use crate::monitor::Monitor;

/// Preview size used when no monitor can be listed.
pub const FALLBACK: (u32, u32) = (3440, 1440);

/// Largest preview texture side, in pixels (wgpu's default texture limit).
pub const MAX_PREVIEW_SIDE: u32 = 8192;

/// Smallest the settings window may be, in points.
pub const MIN_WINDOW: (f64, f64) = (1060.0, 560.0);

/// Size the settings window opens at, in points.
pub const WINDOW: (f64, f64) = (1500.0, 900.0);

/// Height kept free for the title bar and the taskbar, in points.
const BARS: f64 = 90.0;

/// How to open the window on a monitor of `w` x `h` points: its size, the
/// smallest size allowed, and whether to start maximized ([`WINDOW`] does
/// not fit).
pub fn window_fit(w: f64, h: f64) -> ((f64, f64), (f64, f64), bool) {
    let fit = |size: (f64, f64)| (size.0.min(w), size.1.min(h - BARS));
    (fit(WINDOW), fit(MIN_WINDOW), fit(WINDOW) != WINDOW)
}

/// Ratios offered a friendly name, as (name, width, height).
const RATIOS: [(&str, f32, f32); 7] = [
    ("21:9", 21.0, 9.0),
    ("32:9", 32.0, 9.0),
    ("16:9", 16.0, 9.0),
    ("16:10", 16.0, 10.0),
    ("3:2", 3.0, 2.0),
    ("4:3", 4.0, 3.0),
    ("5:4", 5.0, 4.0),
];

/// Distinct monitor sizes in listing order, skipping zero sizes and sizes
/// with a side above [`MAX_PREVIEW_SIDE`].
/// Falls back to [`FALLBACK`] when the listing failed or left nothing.
pub fn screens(monitors: &Result<Vec<Monitor>, String>) -> Vec<(u32, u32)> {
    let mut list: Vec<(u32, u32)> = Vec::new();
    if let Ok(ms) = monitors {
        for m in ms {
            let size = (m.width, m.height);
            let fits = m.width <= MAX_PREVIEW_SIDE && m.height <= MAX_PREVIEW_SIDE;
            if m.width != 0 && m.height != 0 && fits && !list.contains(&size) {
                list.push(size);
            }
        }
    }
    if list.is_empty() {
        list.push(FALLBACK);
    }
    list
}

/// Index in `list` of the first monitor that shows the animation, 0 if none.
pub fn default_index(list: &[(u32, u32)], monitors: &Result<Vec<Monitor>, String>, c: &Config) -> usize {
    let Ok(ms) = monitors else { return 0 };
    ms.iter()
        .find(|m| c.animates(&m.id))
        .and_then(|m| list.iter().position(|&s| s == (m.width, m.height)))
        .unwrap_or(0)
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// "<ratio> <w>x<h>", with the ratio named when within 3% of a common one.
pub fn label(w: u32, h: u32) -> String {
    let actual = w as f32 / h as f32;
    let nearest = RATIOS
        .iter()
        .map(|&(name, rw, rh)| (name, (actual / (rw / rh) - 1.0).abs()))
        .filter(|&(_, err)| err <= 0.03)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let ratio = match nearest {
        Some((name, _)) => name.to_string(),
        None => {
            let g = gcd(w, h).max(1);
            format!("{}:{}", w / g, h / g)
        }
    };
    format!("{ratio} {w}x{h}")
}

/// Width of the preview column for a window this wide.
pub fn preview_width(window_w: f32) -> f32 {
    (window_w - 220.0 - 520.0).clamp(300.0, 640.0)
}

/// Size in points of the preview image: as wide as the panel allows, but
/// short enough that `below` points of rows under it still fit in `avail_h`.
/// `aspect` is height over width. Never narrower than 100.
pub fn preview_image_size(avail_w: f32, avail_h: f32, aspect: f32, below: f32) -> (f32, f32) {
    let w = avail_w.min((avail_h - below) / aspect).max(100.0);
    (w, w * aspect)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(id: &str, w: u32, h: u32) -> Monitor {
        Monitor { id: id.into(), connector: String::new(), width: w, height: h }
    }

    fn sample() -> Result<Vec<Monitor>, String> {
        Ok(vec![
            mon("A", 1920, 1080),
            mon("B", 1920, 1080),
            mon("C", 3440, 1440),
            mon("D", 0, 0),
        ])
    }

    #[test]
    fn labels() {
        assert_eq!(label(3440, 1440), "21:9 3440x1440");
        assert_eq!(label(2560, 1080), "21:9 2560x1080");
        assert_eq!(label(1920, 1080), "16:9 1920x1080");
        assert_eq!(label(3840, 2160), "16:9 3840x2160");
        assert_eq!(label(1920, 1200), "16:10 1920x1200");
        assert_eq!(label(5120, 1440), "32:9 5120x1440");
        assert_eq!(label(1280, 1024), "5:4 1280x1024");
        assert_eq!(label(1000, 700), "10:7 1000x700");
    }

    #[test]
    fn screens_dedup_skip_zero_and_fallback() {
        assert_eq!(screens(&sample()), vec![(1920, 1080), (3440, 1440)]);
        assert_eq!(screens(&Err("no compositor".to_string())), vec![FALLBACK]);
        assert_eq!(screens(&Ok(vec![])), vec![FALLBACK]);
        // Only zero-sized monitors leave nothing, so the fallback applies.
        assert_eq!(screens(&Ok(vec![mon("D", 0, 0), mon("E", 1920, 0)])), vec![FALLBACK]);
        // Sides above the texture limit are skipped; the limit itself is kept.
        assert_eq!(screens(&Ok(vec![mon("F", 10240, 1440), mon("A", 1920, 1080)])), vec![(1920, 1080)]);
        assert_eq!(screens(&Ok(vec![mon("F", 10240, 1440), mon("G", 1440, 10240)])), vec![FALLBACK]);
        assert_eq!(screens(&Ok(vec![mon("H", 7680, 4320)])), vec![(7680, 4320)]);
        assert_eq!(screens(&Ok(vec![mon("I", 8192, 8192)])), vec![(8192, 8192)]);
    }

    #[test]
    fn preview_image_fits_height() {
        // Wide screen with plenty of height: full panel width.
        let (w, h) = preview_image_size(640.0, 2000.0, 9.0 / 21.0, 100.0);
        assert_eq!(w, 640.0);
        assert!((h - 640.0 * 9.0 / 21.0).abs() < 1e-3);
        // 5:4 with 300 points left for the image: height 300, width 375.
        let (w, h) = preview_image_size(640.0, 400.0, 0.8, 100.0);
        assert!((w - 375.0).abs() < 1e-3 && (h - 300.0).abs() < 1e-3);
        // Tiny height: width never drops below 100.
        let (w, _) = preview_image_size(640.0, 50.0, 0.8, 100.0);
        assert_eq!(w, 100.0);
    }

    #[test]
    fn default_is_first_ticked_monitor() {
        let m = sample();
        let list = screens(&m);
        let mut c = Config::default();
        // Empty saver_outputs: every monitor animates, so the first one wins.
        assert_eq!(default_index(&list, &m, &c), 0);
        // Only the 3440 monitor ticked.
        c.saver_outputs = vec!["C".into()];
        assert_eq!(default_index(&list, &m, &c), 1);
        // Ticked monitor is a duplicate size: index of its size in the list.
        c.saver_outputs = vec!["B".into()];
        assert_eq!(default_index(&list, &m, &c), 0);
        // Nothing ticked matches: 0.
        c.saver_outputs = vec!["nope".into()];
        assert_eq!(default_index(&list, &m, &c), 0);
        // Monitor query failed: 0.
        assert_eq!(default_index(&[FALLBACK], &Err("x".to_string()), &c), 0);
    }

    #[test]
    fn preview_width_clamps() {
        assert_eq!(preview_width(1500.0), 640.0);
        assert_eq!(preview_width(1200.0), 460.0);
        assert_eq!(preview_width(1000.0), 300.0);
    }

    #[test]
    fn window_fits_the_monitor() {
        // 1920x1080 at 100%.
        assert_eq!(window_fit(1920.0, 1080.0), (WINDOW, MIN_WINDOW, false));
        // A 1920x1080 laptop at 150%.
        assert_eq!(window_fit(1280.0, 720.0), ((1280.0, 630.0), MIN_WINDOW, true));
        // 1280x800 at 160%: even the smallest size is too big.
        assert_eq!(window_fit(800.0, 500.0), ((800.0, 410.0), (800.0, 410.0), true));
        // 1920x1080 at 125%: wide enough, but not tall enough with the bars.
        assert_eq!(window_fit(1536.0, 864.0), ((1500.0, 774.0), MIN_WINDOW, true));
    }
}
