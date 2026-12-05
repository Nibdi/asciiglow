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

#[cfg(test)]
mod tests {
    use super::*;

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
