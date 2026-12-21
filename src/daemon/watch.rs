//! The watcher's decisions, free of Wayland, D-Bus and processes.

use std::time::{Duration, Instant};

/// Exit code of a saver that closed normally on input.
pub const NORMAL_CLOSE: i32 = 0;
/// Exit code of a saver that found no usable GPU (adapter or device) and gave up.
pub const EXIT_NO_GPU: i32 = 3;
/// The line a saver writes to its stdout for `Event::InputIgnored`.
pub const INPUT_IGNORED: &str = "input ignored";
/// How long a saver may keep running after the compositor reports activity.
const KILL_AFTER: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    Idle,
    Active,
    InhibitChanged(bool),
    SaverExited { normal: bool },
    /// The saver exited with `EXIT_NO_GPU`: not a crash, so no lock, and no
    /// new try until the next idle period.
    SaverNoGpu,
    /// The saver saw the input and is staying up on purpose (a small mouse bump).
    InputIgnored,
    Tick,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    StartSaver,
    /// Ask the saver to close (SIGTERM), for desktops where it gets no input.
    StopSaver,
    KillSaver,
    Lock,
}

pub struct Watch {
    lock_on_close: bool,
    /// Close the saver ourselves when the compositor reports activity.
    stop_on_active: bool,
    idle: bool,
    inhibited: bool,
    running: bool,
    /// When the compositor reported activity while the saver was running.
    active_since: Option<Instant>,
    /// The saver found no GPU during this idle period.
    no_gpu: bool,
}

impl Watch {
    pub fn new(lock_on_close: bool, stop_on_active: bool) -> Watch {
        Watch { lock_on_close, stop_on_active, idle: false, inhibited: false, running: false, active_since: None, no_gpu: false }
    }

    pub fn set_lock(&mut self, on: bool) {
        self.lock_on_close = on;
    }

    fn try_start(&mut self) -> Vec<Action> {
        if self.idle && !self.inhibited && !self.running && !self.no_gpu {
            self.running = true;
            vec![Action::StartSaver]
        } else {
            vec![]
        }
    }

    pub fn handle(&mut self, now: Instant, ev: Event) -> Vec<Action> {
        match ev {
            Event::Idle => {
                self.idle = true;
                self.try_start()
            }
            Event::Active => {
                self.idle = false;
                self.no_gpu = false;
                if !self.running {
                    return vec![];
                }
                self.active_since = Some(now);
                match (self.stop_on_active, self.lock_on_close) {
                    (true, true) => vec![Action::StopSaver, Action::Lock],
                    (true, false) => vec![Action::StopSaver],
                    (false, _) => vec![],
                }
            }
            Event::InhibitChanged(on) => {
                self.inhibited = on;
                self.try_start()
            }
            Event::SaverExited { normal } => {
                self.running = false;
                self.active_since = None;
                if !normal && self.lock_on_close { vec![Action::Lock] } else { vec![] }
            }
            Event::SaverNoGpu => {
                self.running = false;
                self.active_since = None;
                self.no_gpu = true;
                vec![]
            }
            Event::InputIgnored => {
                // A saver we asked to stop has no say in it.
                if !self.stop_on_active {
                    self.active_since = None;
                }
                vec![]
            }
            Event::Tick => match self.active_since {
                Some(t) if self.running && now - t >= KILL_AFTER => {
                    self.active_since = None;
                    vec![Action::KillSaver]
                }
                _ => vec![],
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    #[test]
    fn idle_starts_saver() {
        let t = Instant::now();
        let mut w = Watch::new(false, false);
        assert_eq!(w.handle(t, Event::Idle), vec![Action::StartSaver]);
    }

    #[test]
    fn inhibited_idle_waits_then_starts_on_release() {
        let t = Instant::now();
        let mut w = Watch::new(false, false);
        assert!(w.handle(t, Event::InhibitChanged(true)).is_empty());
        assert!(w.handle(t, Event::Idle).is_empty());
        assert_eq!(w.handle(t, Event::InhibitChanged(false)), vec![Action::StartSaver]);
    }

    #[test]
    fn release_while_active_does_nothing() {
        let t = Instant::now();
        let mut w = Watch::new(false, false);
        w.handle(t, Event::InhibitChanged(true));
        assert!(w.handle(t, Event::InhibitChanged(false)).is_empty());
    }

    #[test]
    fn no_second_saver() {
        let t = Instant::now();
        let mut w = Watch::new(false, false);
        w.handle(t, Event::Idle);
        assert!(w.handle(t, Event::Idle).is_empty());
        w.handle(t, Event::InhibitChanged(true));
        assert!(w.handle(t, Event::InhibitChanged(false)).is_empty());
    }

    #[test]
    fn kills_if_still_running_after_2s() {
        let t = Instant::now();
        let mut w = Watch::new(false, false);
        w.handle(t, Event::Idle);
        assert!(w.handle(at(t, 100), Event::Active).is_empty());
        assert!(w.handle(at(t, 1100), Event::Tick).is_empty());
        assert_eq!(w.handle(at(t, 2200), Event::Tick), vec![Action::KillSaver]);
        assert!(w.handle(at(t, 2500), Event::Tick).is_empty());
    }

    #[test]
    fn exit_before_deadline_no_kill() {
        let t = Instant::now();
        let mut w = Watch::new(false, false);
        w.handle(t, Event::Idle);
        w.handle(at(t, 100), Event::Active);
        w.handle(at(t, 300), Event::SaverExited { normal: true });
        assert!(w.handle(at(t, 3000), Event::Tick).is_empty());
    }

    #[test]
    fn crash_locks_when_enabled() {
        let t = Instant::now();
        let mut w = Watch::new(true, false);
        w.handle(t, Event::Idle);
        assert_eq!(w.handle(t, Event::SaverExited { normal: false }), vec![Action::Lock]);
    }

    #[test]
    fn crash_no_lock_when_disabled() {
        let t = Instant::now();
        let mut w = Watch::new(false, false);
        w.handle(t, Event::Idle);
        assert!(w.handle(t, Event::SaverExited { normal: false }).is_empty());
    }

    #[test]
    fn normal_exit_no_lock() {
        let t = Instant::now();
        let mut w = Watch::new(true, false);
        w.handle(t, Event::Idle);
        assert!(w.handle(t, Event::SaverExited { normal: true }).is_empty());
    }

    #[test]
    fn active_then_idle_again_starts_new() {
        let t = Instant::now();
        let mut w = Watch::new(false, false);
        w.handle(t, Event::Idle);
        w.handle(at(t, 100), Event::Active);
        w.handle(at(t, 200), Event::SaverExited { normal: true });
        assert_eq!(w.handle(at(t, 9000), Event::Idle), vec![Action::StartSaver]);
    }

    #[test]
    fn stop_on_active_with_lock_stops_then_locks() {
        let t = Instant::now();
        let mut w = Watch::new(true, true);
        assert_eq!(w.handle(t, Event::Idle), vec![Action::StartSaver]);
        assert_eq!(w.handle(at(t, 100), Event::Active), vec![Action::StopSaver, Action::Lock]);
    }

    #[test]
    fn stop_on_active_without_lock_only_stops() {
        let t = Instant::now();
        let mut w = Watch::new(false, true);
        assert_eq!(w.handle(t, Event::Idle), vec![Action::StartSaver]);
        assert_eq!(w.handle(at(t, 100), Event::Active), vec![Action::StopSaver]);
    }

    #[test]
    fn stop_on_active_kills_if_still_running_after_2s() {
        let t = Instant::now();
        let mut w = Watch::new(false, true);
        w.handle(t, Event::Idle);
        assert_eq!(w.handle(at(t, 100), Event::Active), vec![Action::StopSaver]);
        assert!(w.handle(at(t, 1100), Event::Tick).is_empty());
        assert_eq!(w.handle(at(t, 2200), Event::Tick), vec![Action::KillSaver]);
        assert!(w.handle(at(t, 2500), Event::Tick).is_empty());
    }

    #[test]
    fn stop_on_active_normal_exit_adds_no_second_lock() {
        let t = Instant::now();
        let mut w = Watch::new(true, true);
        w.handle(t, Event::Idle);
        assert_eq!(w.handle(at(t, 100), Event::Active), vec![Action::StopSaver, Action::Lock]);
        assert!(w.handle(at(t, 300), Event::SaverExited { normal: true }).is_empty());
        assert!(w.handle(at(t, 3000), Event::Tick).is_empty());
    }

    #[test]
    fn stop_on_active_abnormal_exit_still_locks() {
        let t = Instant::now();
        let mut w = Watch::new(true, true);
        w.handle(t, Event::Idle);
        w.handle(at(t, 100), Event::Active);
        assert_eq!(w.handle(at(t, 300), Event::SaverExited { normal: false }), vec![Action::Lock]);
    }

    #[test]
    fn no_gpu_does_not_lock_or_restart_until_next_idle() {
        let t = Instant::now();
        let mut w = Watch::new(true, false);
        assert_eq!(w.handle(t, Event::Idle), vec![Action::StartSaver]);
        assert!(w.handle(at(t, 200), Event::SaverNoGpu).is_empty(), "no lock");
        // Still idle: an inhibitor coming and going must not start it again.
        w.handle(at(t, 300), Event::InhibitChanged(true));
        assert!(w.handle(at(t, 400), Event::InhibitChanged(false)).is_empty());
        assert!(w.handle(at(t, 500), Event::Idle).is_empty());
        assert!(w.handle(at(t, 5000), Event::Tick).is_empty());
        // The user comes back (nothing to stop or lock), then the next idle period tries again.
        assert!(w.handle(at(t, 9000), Event::Active).is_empty());
        assert_eq!(w.handle(at(t, 99_000), Event::Idle), vec![Action::StartSaver]);
    }

    #[test]
    fn stop_on_active_without_saver_does_nothing() {
        let t = Instant::now();
        let mut w = Watch::new(true, true);
        assert!(w.handle(t, Event::Active).is_empty());
    }

    #[test]
    fn without_stop_on_active_active_gives_no_actions() {
        let t = Instant::now();
        for lock in [false, true] {
            let mut w = Watch::new(lock, false);
            w.handle(t, Event::Idle);
            assert!(w.handle(at(t, 100), Event::Active).is_empty());
        }
        let mut w = Watch::new(true, false);
        assert!(w.handle(t, Event::Active).is_empty());
    }

    #[test]
    fn input_the_saver_chose_to_ignore_does_not_kill_it() {
        let t = Instant::now();
        let mut w = Watch::new(true, false);
        w.handle(t, Event::Idle);
        w.handle(at(t, 60_000), Event::Active);
        assert!(w.handle(at(t, 61_100), Event::InputIgnored).is_empty());
        assert!(w.handle(at(t, 62_200), Event::Tick).is_empty());
        // The backup still works for later input the saver misses.
        w.handle(at(t, 300_000), Event::Idle);
        w.handle(at(t, 400_000), Event::Active);
        assert_eq!(w.handle(at(t, 402_100), Event::Tick), vec![Action::KillSaver]);
    }

    #[test]
    fn a_saver_told_to_stop_is_killed_even_if_it_ignored_input() {
        let t = Instant::now();
        let mut w = Watch::new(false, true);
        w.handle(t, Event::Idle);
        assert_eq!(w.handle(at(t, 100), Event::Active), vec![Action::StopSaver]);
        w.handle(at(t, 1100), Event::InputIgnored);
        assert_eq!(w.handle(at(t, 2200), Event::Tick), vec![Action::KillSaver]);
    }
}
