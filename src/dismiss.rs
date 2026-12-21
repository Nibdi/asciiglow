//! When input should close the screensaver.

use std::time::{Duration, Instant};

/// Input this soon after start is ignored (surfaces get enter events on mapping).
const GRACE: Duration = Duration::from_millis(500);
/// Pointer movement smaller than this (in px) does not count.
const MOVE_PX: f64 = 10.0;
/// How long after ignored input the saver says so. Waiting shows that it still
/// runs, and it is well before the watcher would kill it (2 s).
#[cfg(target_os = "linux")]
const REPORT_AFTER: Duration = Duration::from_secs(1);

/// Input the saver saw but did not close on, to be reported to the watcher,
/// which would otherwise take the saver for stuck.
#[cfg(target_os = "linux")]
#[derive(Default)]
pub struct IgnoredInput {
    since: Option<Instant>,
}

#[cfg(target_os = "linux")]
impl IgnoredInput {
    pub fn saw(&mut self, now: Instant) {
        self.since.get_or_insert(now);
    }

    /// True once per report.
    pub fn due(&mut self, now: Instant) -> bool {
        self.since.take_if(|t| now.duration_since(*t) >= REPORT_AFTER).is_some()
    }
}

pub struct Dismiss {
    start: Instant,
    anchor: Option<(f64, f64)>,
}

impl Dismiss {
    pub fn new(start: Instant) -> Dismiss {
        Dismiss { start, anchor: None }
    }

    fn settled(&self, now: Instant) -> bool {
        now.duration_since(self.start) >= GRACE
    }

    /// Pointer position (surface coordinates). True when it moved far enough.
    pub fn pointer(&mut self, now: Instant, x: f64, y: f64) -> bool {
        if !self.settled(now) {
            return false;
        }
        match self.anchor {
            None => {
                self.anchor = Some((x, y));
                false
            }
            Some((ax, ay)) => ((x - ax).powi(2) + (y - ay).powi(2)).sqrt() > MOVE_PX,
        }
    }

    /// Start over: the next pointer position is the new resting point (used
    /// while windows are still moving into place).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn forget_anchor(&mut self) {
        self.anchor = None;
    }

    /// A key, button or scroll. True after the grace period.
    pub fn press(&mut self, now: Instant) -> bool {
        self.settled(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }

    #[test]
    fn grace_ignores_early_input() {
        let t = Instant::now();
        let mut d = Dismiss::new(t);
        assert!(!d.press(at(t, 100)));
        assert!(!d.pointer(at(t, 100), 0.0, 0.0));
        assert!(!d.pointer(at(t, 200), 500.0, 500.0));
    }

    #[test]
    fn small_moves_ignored() {
        let t = Instant::now();
        let mut d = Dismiss::new(t);
        assert!(!d.pointer(at(t, 600), 100.0, 100.0));
        assert!(!d.pointer(at(t, 700), 106.0, 106.0));
    }

    #[test]
    fn big_move_dismisses() {
        let t = Instant::now();
        let mut d = Dismiss::new(t);
        d.pointer(at(t, 600), 100.0, 100.0);
        assert!(d.pointer(at(t, 700), 112.0, 100.0));
    }

    #[test]
    fn key_after_grace_dismisses() {
        let t = Instant::now();
        let mut d = Dismiss::new(t);
        assert!(d.press(at(t, 600)));
    }

    #[test]
    fn forget_anchor_starts_over() {
        let t = Instant::now();
        let mut d = Dismiss::new(t);
        assert!(!d.pointer(at(t, 600), 0.0, 0.0));
        d.forget_anchor();
        assert!(!d.pointer(at(t, 700), 500.0, 500.0), "first point after forgetting is the new anchor");
        assert!(d.pointer(at(t, 800), 600.0, 500.0));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ignored_input_is_reported_once_after_a_second() {
        let t = Instant::now();
        let mut i = IgnoredInput::default();
        assert!(!i.due(at(t, 5000)), "nothing was ignored");
        i.saw(at(t, 5000));
        // More of the same small movement does not push the report back.
        i.saw(at(t, 5900));
        assert!(!i.due(at(t, 5990)));
        assert!(i.due(at(t, 6000)));
        assert!(!i.due(at(t, 6010)));
        i.saw(at(t, 9000));
        assert!(i.due(at(t, 10_000)));
    }
}
