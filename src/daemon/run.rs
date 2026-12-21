//! The idle watcher process: idle notice from the compositor (or GNOME's idle
//! monitor), D-Bus inhibitors, and the saver child process.

use super::gnome::{GnomeSample, IdleEdge, InhibitMix};
use super::watch::{Action, Event, Watch, EXIT_NO_GPU, INPUT_IGNORED, NORMAL_CLOSE};
use crate::config::{self, Config};
use crate::wl::Mode;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{self, ExtIdleNotificationV1};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

const TICK: Duration = Duration::from_millis(250);
const RELOAD_EVERY: Duration = Duration::from_secs(30);

#[derive(Default)]
struct State {
    events: Vec<Event>,
}

pub fn run() -> i32 {
    let cache = config::cache_dir();
    let _ = std::fs::create_dir_all(&cache);
    crate::cachedir::tidy_logged(&cache);
    let lock = match std::fs::File::create(cache.join("daemon.lock")) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("daemon: cannot create lock file: {e}");
            return 1;
        }
    };
    if lock.try_lock().is_err() {
        eprintln!("daemon: already running");
        return 0;
    }
    let _ = std::fs::write(cache.join("daemon.pid"), std::process::id().to_string());

    let cfg_path = config::default_config_path();
    let cfg = config::load_or_create(&cfg_path);
    let reload = Reload { mtime: mtime(&cfg_path), path: cfg_path, last: Instant::now() };

    match crate::wl::desktop_mode() {
        Ok(Mode::LayerShell) => {
            first_run_screen_off(&cfg);
            run_layer_shell(cfg, reload)
        }
        Ok(Mode::Gnome) => {
            first_run_screen_off(&cfg);
            run_gnome(cfg, reload)
        }
        Err(e) => {
            eprintln!("daemon: this desktop is not supported: {e}");
            1
        }
    }
}

/// Once per user: take over the desktop's screen-off time and tell them. A
/// package cannot do this at install time, so the watcher does it on first run.
fn first_run_screen_off(cfg: &Config) {
    use crate::screen_off as so;
    match so::setup_once(&so::setup_marker(), || so::install(cfg.screen_off_ms())) {
        None => {}
        Some(Ok((b, o))) => {
            eprintln!("daemon: {}", so::describe_for(b, &o));
            if let Some(text) = so::first_run_notice(b, &o) {
                // At login the notification service may not be up yet, so try for
                // a while in the background; the watcher must not wait for it.
                std::thread::spawn(move || {
                    let sent = send_with_retry(
                        || crate::notify::send("ASCII Glow", &text),
                        NOTIFY_TRIES,
                        NOTIFY_GAP,
                        std::thread::sleep,
                    );
                    if let Err(e) = sent {
                        eprintln!("daemon: could not show the screen-off notice: {e}");
                    }
                });
            }
        }
        Some(Err(e)) => eprintln!("daemon: screen-off setup failed, will retry at next start: {e}"),
    }
}

const NOTIFY_TRIES: u32 = 5;
const NOTIFY_GAP: Duration = Duration::from_secs(3);

/// Call `send` up to `tries` times, sleeping `gap` between attempts. Returns
/// the last error if every attempt failed.
fn send_with_retry(
    mut send: impl FnMut() -> Result<(), String>,
    tries: u32,
    gap: Duration,
    mut sleep: impl FnMut(Duration),
) -> Result<(), String> {
    let mut last = Err("no attempt made".to_string());
    for i in 0..tries {
        if i > 0 {
            sleep(gap);
        }
        last = send();
        if last.is_ok() {
            break;
        }
    }
    last
}

/// Re-reads the config file when it changes, checked every `RELOAD_EVERY`.
struct Reload {
    path: PathBuf,
    mtime: Option<SystemTime>,
    last: Instant,
}

impl Reload {
    fn poll(&mut self, now: Instant) -> Option<Config> {
        if now - self.last < RELOAD_EVERY {
            return None;
        }
        self.last = now;
        let m = mtime(&self.path);
        if m == self.mtime {
            return None;
        }
        self.mtime = m;
        Some(config::load_or_create(&self.path))
    }
}

/// The watch event for a saver that exited with `status`. Ending from our own
/// SIGTERM is a normal close too (a saver stopped before its handler was set
/// up dies of the signal).
fn saver_end(status: std::process::ExitStatus, sent_term: bool) -> Event {
    if status.code() == Some(EXIT_NO_GPU) {
        return Event::SaverNoGpu;
    }
    let normal = status.code() == Some(NORMAL_CLOSE)
        || (sent_term && std::os::unix::process::ExitStatusExt::signal(&status) == Some(SIGTERM));
    Event::SaverExited { normal }
}

/// What both desktops share: the decisions and the saver child process.
struct Core {
    watch: Watch,
    child: Option<Child>,
    /// One message per `INPUT_IGNORED` line of the running saver.
    notes: Option<mpsc::Receiver<()>>,
    /// The daemon sent the running saver SIGTERM.
    sent_term: bool,
}

impl Core {
    /// Feed `events` (plus the saver exiting and a tick) to the watch and carry out its actions.
    fn step(&mut self, mut events: Vec<Event>) {
        let now = Instant::now();
        if let Some(c) = self.child.as_mut() {
            if let Ok(Some(status)) = c.try_wait() {
                let ev = saver_end(status, self.sent_term);
                match ev {
                    Event::SaverNoGpu => eprintln!("daemon: the screensaver could not start (no usable GPU)"),
                    Event::SaverExited { normal: false } => eprintln!("daemon: saver ended abnormally ({status})"),
                    _ => {}
                }
                events.push(ev);
                self.child = None;
                self.sent_term = false;
            }
        }
        if let Some(notes) = &self.notes {
            events.extend(notes.try_iter().map(|()| Event::InputIgnored));
        }
        events.push(Event::Tick);

        for ev in events {
            for action in self.watch.handle(now, ev) {
                match action {
                    Action::StartSaver => match spawn_saver() {
                        Ok(mut c) => {
                            eprintln!("daemon: idle, starting the screensaver");
                            self.notes = c.stdout.take().map(read_notes);
                            self.child = Some(c);
                        }
                        Err(e) => {
                            eprintln!("daemon: cannot start the screensaver: {e}");
                            self.watch.handle(now, Event::SaverExited { normal: true });
                        }
                    },
                    Action::StopSaver => {
                        if let Some(c) = self.child.as_ref() {
                            // Safety: plain syscall on the pid of our own live child.
                            unsafe { kill(c.id() as i32, SIGTERM) };
                            self.sent_term = true;
                        }
                    }
                    Action::KillSaver => {
                        eprintln!("daemon: screensaver did not close on input, killing it");
                        if let Some(c) = self.child.as_mut() {
                            // SIGKILL: counts as abnormal, so the lock backup applies.
                            let _ = c.kill();
                        }
                    }
                    Action::Lock => {
                        eprintln!("daemon: locking the session");
                        if let Err(e) = Command::new("loginctl").arg("lock-session").status() {
                            eprintln!("daemon: loginctl lock-session failed: {e}");
                        }
                    }
                }
            }
        }
    }
}

fn run_layer_shell(mut cfg: Config, mut reload: Reload) -> i32 {
    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("daemon: no Wayland display: {e}");
            return 1;
        }
    };
    let (globals, mut queue) = match registry_queue_init::<State>(&conn) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("daemon: {e}");
            return 1;
        }
    };
    let qh = queue.handle();
    let notifier: ExtIdleNotifierV1 = match globals.bind(&qh, 1..=1, ()) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("daemon: the compositor has no idle notifier: {e}");
            return 1;
        }
    };
    let seat: wl_seat::WlSeat = match globals.bind(&qh, 1..=1, ()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("daemon: no seat: {e}");
            return 1;
        }
    };
    let idle_ms = |c: &Config| (c.idle_minutes * 60_000.0).round() as u32;
    let mut notification = notifier.get_idle_notification(idle_ms(&cfg), &seat, &qh, ());
    eprintln!("daemon: saver starts after {} min idle", cfg.idle_minutes);

    let (tx, rx) = mpsc::channel();
    super::dbus::spawn_watch(tx);

    let mut state = State::default();
    let mut core = Core { watch: Watch::new(cfg.lock_on_close, false), child: None, notes: None, sent_term: false };

    loop {
        // Wayland: flush, wait up to one tick for events, dispatch.
        if let Err(e) = queue.flush() {
            eprintln!("daemon: Wayland error: {e}");
            return 1;
        }
        if let Some(guard) = queue.prepare_read() {
            if wait_readable(&guard, TICK) {
                let _ = guard.read();
            }
        }
        if let Err(e) = queue.dispatch_pending(&mut state) {
            eprintln!("daemon: Wayland error: {e}");
            return 1;
        }

        let mut events = std::mem::take(&mut state.events);
        while let Ok(on) = rx.try_recv() {
            events.push(Event::InhibitChanged(on));
        }
        core.step(events);

        if let Some(new) = reload.poll(Instant::now()) {
            if idle_ms(&new) != idle_ms(&cfg) {
                notification.destroy();
                notification = notifier.get_idle_notification(idle_ms(&new), &seat, &qh, ());
                eprintln!("daemon: saver now starts after {} min idle", new.idle_minutes);
            }
            core.watch.set_lock(new.lock_on_close);
            cfg = new;
        }
    }
}

fn run_gnome(mut cfg: Config, mut reload: Reload) -> i32 {
    let threshold = |c: &Config| (c.idle_minutes * 60_000.0).round() as u64;
    eprintln!("daemon: GNOME mode, saver starts after {} min idle", cfg.idle_minutes);

    let (tx, rx) = mpsc::channel();
    super::dbus::spawn_watch(tx);
    let (stx, srx) = mpsc::channel::<GnomeSample>();
    super::gnome::spawn_poll(stx);

    let mut core = Core { watch: Watch::new(cfg.lock_on_close, true), child: None, notes: None, sent_term: false };
    let mut edge = IdleEdge::default();
    let mut mix = InhibitMix::default();

    loop {
        let mut events = Vec::new();
        // Wait up to one tick for the first sample, then take what else is queued.
        let mut samples = Vec::new();
        match srx.recv_timeout(TICK) {
            Ok(s) => samples.push(s),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                eprintln!("daemon: the GNOME poll thread ended");
                return 1;
            }
        }
        samples.extend(srx.try_iter());

        // Inhibit changes go first so a held-off saver is not started by an idle edge in the same tick.
        while let Ok(on) = rx.try_recv() {
            events.extend(mix.set_freedesktop(on).map(Event::InhibitChanged));
        }
        for s in samples {
            events.extend(mix.set_gnome(s.inhibited).map(Event::InhibitChanged));
            if let Some(ms) = s.idle_ms {
                events.extend(edge.update(ms, threshold(&cfg)));
            }
        }
        core.step(events);

        if let Some(new) = reload.poll(Instant::now()) {
            if threshold(&new) != threshold(&cfg) {
                eprintln!("daemon: saver now starts after {} min idle", new.idle_minutes);
            }
            core.watch.set_lock(new.lock_on_close);
            cfg = new;
        }
    }
}

fn spawn_saver() -> std::io::Result<Child> {
    let mut cmd = Command::new(saver_exe()?);
    // argv[0] "asciiglow", so install.sh and uninstall.sh still find
    // "asciiglow --saver" in its command line to stop it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::arg0(&mut cmd, "asciiglow");
    cmd.args(["--saver", "--from-daemon"]).stdout(std::process::Stdio::piped()).spawn()
}

/// Reads the saver's notes on a thread that ends with the saver.
fn read_notes(out: std::process::ChildStdout) -> mpsc::Receiver<()> {
    use std::io::BufRead;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        // Read to the end even when nobody listens, so the saver never blocks.
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if line == INPUT_IGNORED {
                let _ = tx.send(());
            }
        }
    });
    rx
}

/// The program to start as the saver. A package upgrade replaces the file this
/// watcher runs from, so `current_exe()` would read "/usr/bin/asciiglow (deleted)"
/// and the spawn would fail until the next login. "/proc/self/exe" still runs
/// the old binary, which also keeps watcher and saver at the same version.
fn saver_exe() -> std::io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        Ok(PathBuf::from("/proc/self/exe"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::env::current_exe()
    }
}

fn mtime(p: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Wait until the Wayland socket has data or `timeout` passes.
fn wait_readable(guard: &wayland_client::backend::ReadEventsGuard, timeout: Duration) -> bool {
    use std::os::fd::AsRawFd;
    let mut fds = [libc_pollfd(guard.connection_fd().as_raw_fd())];
    // Safety: one valid pollfd for the duration of the call.
    let n = unsafe { poll(fds.as_mut_ptr(), 1, timeout.as_millis() as i32) };
    n > 0
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

fn libc_pollfd(fd: i32) -> PollFd {
    PollFd { fd, events: 1 /* POLLIN */, revents: 0 }
}

const SIGTERM: i32 = 15;

unsafe extern "C" {
    fn poll(fds: *mut PollFd, nfds: u64, timeout: i32) -> i32;
    fn kill(pid: i32, sig: i32) -> i32;
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ExtIdleNotifierV1, ()> for State {
    fn event(_: &mut Self, _: &ExtIdleNotifierV1, _: <ExtIdleNotifierV1 as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => state.events.push(Event::Idle),
            ext_idle_notification_v1::Event::Resumed => state.events.push(Event::Active),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn saver_exit_codes_map_to_events() {
        let code = |c: i32| std::process::ExitStatus::from_raw(c << 8);
        let signal = std::process::ExitStatus::from_raw;
        assert_eq!(saver_end(code(NORMAL_CLOSE), false), Event::SaverExited { normal: true });
        assert_eq!(saver_end(code(EXIT_NO_GPU), false), Event::SaverNoGpu);
        assert_eq!(saver_end(code(EXIT_NO_GPU), true), Event::SaverNoGpu);
        assert_eq!(saver_end(code(1), false), Event::SaverExited { normal: false });
        assert_eq!(saver_end(signal(SIGTERM), true), Event::SaverExited { normal: true });
        assert_eq!(saver_end(signal(SIGTERM), false), Event::SaverExited { normal: false });
        assert_eq!(saver_end(signal(9), false), Event::SaverExited { normal: false });
        assert_ne!(EXIT_NO_GPU, NORMAL_CLOSE);
        assert_ne!(EXIT_NO_GPU, 1, "1 is every other saver failure");
    }

    #[test]
    fn retry_stops_at_first_success() {
        let calls = Cell::new(0);
        let sleeps = RefCell::new(vec![]);
        let r = send_with_retry(
            || {
                calls.set(calls.get() + 1);
                if calls.get() < 3 { Err("down".into()) } else { Ok(()) }
            },
            5,
            Duration::from_secs(3),
            |d| sleeps.borrow_mut().push(d),
        );
        assert_eq!(r, Ok(()));
        assert_eq!(calls.get(), 3);
        assert_eq!(*sleeps.borrow(), vec![Duration::from_secs(3); 2]);
    }

    #[test]
    fn retry_gives_up_after_all_tries_with_last_error() {
        let calls = Cell::new(0);
        let r = send_with_retry(
            || {
                calls.set(calls.get() + 1);
                Err(format!("fail {}", calls.get()))
            },
            5,
            Duration::ZERO,
            |_| {},
        );
        assert_eq!(r, Err("fail 5".to_string()));
        assert_eq!(calls.get(), 5);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn saver_exe_survives_binary_replacement() {
        assert_eq!(saver_exe().unwrap(), PathBuf::from("/proc/self/exe"));
        assert!(std::fs::metadata(saver_exe().unwrap()).is_ok());
    }

    #[test]
    fn reads_the_savers_notes() {
        let mut child = Command::new("sh")
            .args(["-c", &format!("echo something else; echo '{INPUT_IGNORED}'")])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let notes = read_notes(child.stdout.take().unwrap());
        assert_eq!(notes.recv_timeout(Duration::from_secs(5)), Ok(()));
        // One note, and the reader ends with the saver.
        assert_eq!(notes.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Disconnected));
        let _ = child.wait();
    }
}
