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
pub fn apply(base: [f32; 3], color: &mut [f32; 4]) {
    let v = color[0].max(color[1]).max(color[2]).clamp(0.0, 1.0);
    for i in 0..3 {
        color[i] = base[i] * (0.22 + 0.78 * v);
    }
}

/// Recolour a director's instances for the configured style (no-op for clip).
/// Pass only the director's instances, never message text. Shared by the
/// saver and the settings preview so they cannot drift apart.
pub fn recolour(cfg: &crate::config::Config, instances: &mut [crate::anim::Instance]) {
    if let Some(base) = base(&cfg.colour_style, cfg.custom_colour) {
        for inst in instances {
            apply(base, &mut inst.color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Instance;
    use crate::config::Config;

    fn inst(color: [f32; 4]) -> Instance {
        Instance { pos: [0.0, 0.0], color, glyph: 65, _pad: [0; 3] }
    }

    #[test]
    fn recolour_follows_style() {
        let orig = [inst([0.2, 0.9, 0.4, 0.5]), inst([0.1, 0.1, 0.1, 1.0])];
        let mut clip = orig;
        recolour(&Config::default(), &mut clip);
        assert_eq!(clip[0].color, orig[0].color);
        assert_eq!(clip[1].color, orig[1].color);
        let mut cfg = Config::default();
        cfg.colour_style = "green".into();
        let mut green = orig;
        recolour(&cfg, &mut green);
        for (g, o) in green.iter().zip(&orig) {
            let mut want = o.color;
            apply(base("green", [0; 3]).unwrap(), &mut want);
            assert_eq!(g.color, want);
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
    fn apply_keeps_alpha_and_order() {
        let b = base("green", [0; 3]).unwrap();
        let mut dim = [0.2, 0.3, 0.1, 0.4];
        let mut bright = [0.9, 0.5, 0.7, 0.8];
        apply(b, &mut dim);
        apply(b, &mut bright);
        assert_eq!((dim[3], bright[3]), (0.4, 0.8));
        assert!(bright[1] > dim[1] && bright[0] > dim[0]);
        let mut full = [1.0, 1.0, 1.0, 1.0];
        apply(b, &mut full);
        assert_eq!(&full[..3], &b);
    }
}
