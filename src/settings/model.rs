//! What a settings change requires from the preview.

use crate::config::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    /// Nothing visible in the preview.
    None,
    /// Apply on the next frame (glow, drift, frame rate).
    Instant,
    /// Restart the preview cycle with new timings.
    Restart,
    /// Convert the example again.
    Reprepare,
}

/// The strongest change between two configs.
pub fn classify(old: &Config, new: &Config) -> Change {
    let reprepare = old.cell_width != new.cell_width
        || old.cell_height != new.cell_height
        || old.threshold != new.threshold
        || old.ramp != new.ramp
        || old.coverage_limit != new.coverage_limit
        || old.too_big_scale != new.too_big_scale
        || old.edge_margin != new.edge_margin
        || old.fade_width != new.fade_width
        || old.zoom_fill != new.zoom_fill
        || old.zoom_edge != new.zoom_edge
        || old.video_fps != new.video_fps
        || old.braille != new.braille;
    let restart = old.transition != new.transition
        || old.fade_secs != new.fade_secs
        || old.assemble_secs != new.assemble_secs
        || old.scatter_secs != new.scatter_secs
        || old.glyph_hold_secs != new.glyph_hold_secs
        || old.glyph_hold_jitter != new.glyph_hold_jitter
        || old.scenes != new.scenes;
    let instant = old.bloom_strength != new.bloom_strength
        || old.drift_px != new.drift_px
        || old.fps_cap != new.fps_cap
        || old.colour_style != new.colour_style
        || old.custom_colour != new.custom_colour;
    if reprepare {
        Change::Reprepare
    } else if restart {
        Change::Restart
    } else if instant {
        Change::Instant
    } else {
        Change::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(f: impl Fn(&mut Config)) -> Config {
        let mut c = Config::default();
        f(&mut c);
        c
    }

    #[test]
    fn same_is_none() {
        assert_eq!(classify(&Config::default(), &Config::default()), Change::None);
    }

    #[test]
    fn glow_is_instant() {
        assert_eq!(classify(&Config::default(), &with(|c| c.bloom_strength = 1.5)), Change::Instant);
    }

    #[test]
    fn colour_change_is_instant() {
        assert_eq!(classify(&Config::default(), &with(|c| c.colour_style = "green".into())), Change::Instant);
        assert_eq!(classify(&Config::default(), &with(|c| c.custom_colour = [1, 2, 3])), Change::Instant);
    }

    #[test]
    fn fade_is_restart() {
        assert_eq!(classify(&Config::default(), &with(|c| c.fade_secs = 0.3)), Change::Restart);
    }

    #[test]
    fn scene_list_is_restart() {
        assert_eq!(classify(&Config::default(), &with(|c| c.scenes = vec!["fire".into()])), Change::Restart);
    }

    #[test]
    fn threshold_is_reprepare() {
        assert_eq!(classify(&Config::default(), &with(|c| c.threshold = 0.2)), Change::Reprepare);
    }

    #[test]
    fn braille_change_reprepares() {
        assert_eq!(classify(&Config::default(), &with(|c| c.braille = true)), Change::Reprepare);
    }

    #[test]
    fn folder_is_none() {
        assert_eq!(classify(&Config::default(), &with(|c| c.folder = "/x".into())), Change::None);
    }

    #[test]
    fn screensaver_keys_are_none() {
        let new = with(|c| {
            c.idle_minutes = 10.0;
            c.saver_minutes = 60.0;
            c.lock_on_close = false;
            c.saver_outputs = vec!["X".into()];
            c.blank_other_outputs = false;
        });
        assert_eq!(classify(&Config::default(), &new), Change::None);
    }

    #[test]
    fn strongest_wins() {
        let new = with(|c| {
            c.bloom_strength = 1.5;
            c.ramp = " .@".into();
        });
        assert_eq!(classify(&Config::default(), &new), Change::Reprepare);
    }
}
