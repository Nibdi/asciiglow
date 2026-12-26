//! Colour styles: draw every letter in one colour instead of the clip's own.

/// The single colour for a style, or None to keep the clip's own colours.
pub fn base(style: &str, custom: [u8; 3]) -> Option<[f32; 3]> {
    match style {
        "green" => Some([0.35, 1.0, 0.55]),
        "amber" => Some([1.0, 0.70, 0.16]),
        "white" => Some([0.92, 0.94, 1.0]),
        "custom" => Some(custom.map(|v| v as f32 / 255.0)),
        _ => None,
    }
}

/// Tint a letter with `base`, keeping its brightness. Cells below the draw
/// threshold are never drawn, so the 0.22 floor only lifts dim letters.
pub fn apply(base: [f32; 3], [r, g, b]: [u8; 3]) -> [u8; 3] {
    let v = r.max(g).max(b) as f32 / 255.0;
    base.map(|c| (c * (0.22 + 0.78 * v) * 255.0).round() as u8)
}

/// Recolour a director's instances for the configured style (no-op for clip).
/// Pass only the director's instances, never message text. Shared by the
/// saver and the settings preview so they cannot drift apart.
pub fn recolour(cfg: &crate::config::Config, instances: &mut [crate::anim::Instance]) {
    if let Some(base) = base(&cfg.colour_style, cfg.custom_colour) {
        let table: Vec<[u8; 3]> = (0..=255).map(|v| apply(base, [v; 3])).collect();
        for i in instances {
            let [r, g, b, _] = i.rgb;
            i.rgb[..3].copy_from_slice(&table[r.max(g).max(b) as usize]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Instance;
    use crate::config::Config;

    fn inst(rgb: [u8; 3], alpha: f32) -> Instance {
        Instance::new([0.0, 0.0], rgb, alpha, 65)
    }

    #[test]
    fn recolour_follows_style() {
        let orig = [inst([51, 230, 102], 0.5), inst([26, 26, 26], 1.0)];
        let mut clip = orig;
        recolour(&Config::default(), &mut clip);
        assert_eq!(clip[0].rgb, orig[0].rgb);
        assert_eq!(clip[1].rgb, orig[1].rgb);
        let mut cfg = Config::default();
        cfg.colour_style = "green".into();
        let mut green = orig;
        recolour(&cfg, &mut green);
        for (g, o) in green.iter().zip(&orig) {
            let [r, gr, b, _] = o.rgb;
            assert_eq!(g.rgb[..3], apply(base("green", [0; 3]).unwrap(), [r, gr, b]));
            assert_eq!(g.alpha, o.alpha);
        }
    }

    #[test]
    fn clip_is_none() {
        assert_eq!(base("clip", [1, 2, 3]), None);
        assert_eq!(base("nonsense", [1, 2, 3]), None);
    }

    #[test]
    fn styles_have_a_base() {
        assert_eq!(base("green", [0; 3]), Some([0.35, 1.0, 0.55]));
        assert_eq!(base("amber", [0; 3]), Some([1.0, 0.70, 0.16]));
        assert_eq!(base("white", [0; 3]), Some([0.92, 0.94, 1.0]));
        assert_eq!(base("custom", [255, 0, 51]), Some([1.0, 0.0, 0.2]));
    }

    #[test]
    fn apply_keeps_order() {
        let b = base("green", [0; 3]).unwrap();
        let (dim, bright) = (apply(b, [51, 77, 26]), apply(b, [230, 128, 179]));
        assert!(bright[1] > dim[1] && bright[0] > dim[0]);
        assert_eq!(apply(b, [255; 3]), b.map(|c| (c * 255.0).round() as u8));
    }
}
