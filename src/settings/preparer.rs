//! Converts the chosen example clip in the background for the preview. Only the
//! newest request is worked on; older queued requests are replaced.

use crate::cache::VideoGrids;
use crate::grid::GridParams;
use crate::video::convert_video;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub type Prepared = (u64, Result<VideoGrids, String>);

#[derive(Default)]
struct State {
    next_gen: u64,
    queued: Option<(u64, PathBuf, GridParams, u32)>,
    done: Option<Prepared>,
}

pub struct Preparer {
    shared: Arc<(Mutex<State>, Condvar)>,
}

impl Preparer {
    pub fn spawn() -> Preparer {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let worker = Arc::clone(&shared);
        std::thread::spawn(move || loop {
            let (generation, clip, p, fps) = {
                let (lock, cv) = &*worker;
                let mut st = lock.lock().unwrap();
                loop {
                    // Exit once the Preparer (the only other owner) is gone.
                    if Arc::strong_count(&worker) == 1 {
                        return;
                    }
                    if let Some(job) = st.queued.take() {
                        break job;
                    }
                    st = cv.wait_timeout(st, Duration::from_millis(500)).unwrap().0;
                }
            };
            let result = convert_video(&clip, &p, 60.0, fps);
            let mut st = worker.0.lock().unwrap();
            if st.done.as_ref().is_none_or(|d| d.0 < generation) {
                st.done = Some((generation, result));
            }
        });
        Preparer { shared }
    }

    /// Queue a conversion of `clip` with these params; returns its generation number.
    pub fn request(&self, clip: PathBuf, p: GridParams, fps: u32) -> u64 {
        let (lock, cv) = &*self.shared;
        let mut st = lock.lock().unwrap();
        st.next_gen += 1;
        let generation = st.next_gen;
        st.queued = Some((generation, clip, p, fps));
        cv.notify_one();
        generation
    }

    /// The newest finished result, if one arrived since the last poll.
    pub fn poll(&self) -> Option<Prepared> {
        self.shared.0.lock().unwrap().done.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::tests::{fixtures, params};
    use std::time::{Duration, Instant};

    fn wait(p: &Preparer, until_gen: u64) -> Vec<Prepared> {
        let mut got = Vec::new();
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(30) {
            if let Some(r) = p.poll() {
                let g = r.0;
                got.push(r);
                if g == until_gen {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        got
    }

    #[test]
    fn delivers_result() {
        let p = Preparer::spawn();
        let g = p.request(fixtures().join("small.mp4"), params(), 30);
        let got = wait(&p, g);
        let last = got.last().expect("a result");
        assert_eq!(last.0, g);
        assert!(last.1.as_ref().unwrap().len() > 0);
    }

    #[test]
    fn coalesces_rapid_requests() {
        let p = Preparer::spawn();
        let mut g = 0;
        for i in 0..10 {
            let mut q = params();
            q.threshold = 0.05 + i as f32 * 0.01;
            g = p.request(fixtures().join("small.mp4"), q, 30);
        }
        let got = wait(&p, g);
        assert_eq!(got.last().unwrap().0, g);
        assert!(got.len() <= 2, "{} results", got.len());
    }

    #[test]
    fn reports_error() {
        let p = Preparer::spawn();
        let g = p.request(fixtures().join("fake.mp4"), params(), 30);
        assert!(wait(&p, g).last().unwrap().1.is_err());
    }

    #[test]
    fn empty_example_reports_error() {
        let p = Preparer::spawn();
        let g = p.request(fixtures().join("black.mp4"), params(), 30);
        assert!(wait(&p, g).last().unwrap().1.is_err());
    }

    #[test]
    fn switches_clip() {
        let p = Preparer::spawn();
        let g = p.request(fixtures().join("small.mp4"), params(), 30);
        assert!(wait(&p, g).last().unwrap().1.is_ok());
        let g = p.request(fixtures().join("fake.mp4"), params(), 30);
        assert!(wait(&p, g).last().unwrap().1.is_err());
    }
}
