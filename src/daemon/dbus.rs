//! D-Bus inhibitors: `busctl --user monitor` (systemd) prints matching bus
//! messages as JSON lines; Inhibit calls, their replies (which carry the
//! cookie), UnInhibit calls and departed senders are turned into
//! `Inhibitors` updates.

/// One message the watcher cares about.
#[derive(Debug, PartialEq)]
pub enum BusEvent {
    /// `serial` is the call's own serial, which its reply names.
    Inhibit { sender: String, serial: u64, app: String },
    /// A reply from the screensaver service to a call from `dest`; `cookie`
    /// is its first value if that is a number (an Inhibit reply).
    Reply { dest: String, reply_serial: u64, cookie: Option<u32> },
    UnInhibit { cookie: u32 },
    NameLost { name: String },
}

/// Parse one `busctl --json=short monitor` line.
pub fn parse_line(line: &str) -> Option<BusEvent> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let data = v.get("payload")?.get("data")?.as_array()?;
    let text = |i: usize| data.get(i).and_then(|d| d.as_str()).map(str::to_string);
    let field = |k: &str| v.get(k).and_then(|s| s.as_str()).map(str::to_string);
    let number = |k: &str| v.get(k).and_then(|n| n.as_u64());
    let kind = v.get("type")?.as_str()?;
    if kind == "method_return" || kind == "error" {
        let cookie = if kind == "error" { None } else { data.first().and_then(|d| d.as_u64()).and_then(|c| u32::try_from(c).ok()) };
        return Some(BusEvent::Reply { dest: field("destination")?, reply_serial: number("reply_cookie")?, cookie });
    }
    match (kind, v.get("member")?.as_str()?) {
        ("method_call", "Inhibit") => {
            Some(BusEvent::Inhibit { sender: field("sender")?, serial: number("cookie")?, app: text(0).unwrap_or_default() })
        }
        ("method_call", "UnInhibit") => Some(BusEvent::UnInhibit { cookie: u32::try_from(data.first()?.as_u64()?).ok()? }),
        // [name, old_owner, new_owner]: an empty new owner means the name is gone.
        ("signal", "NameOwnerChanged") if text(2)?.is_empty() => Some(BusEvent::NameLost { name: text(0)? }),
        _ => None,
    }
}

fn busctl() -> std::process::Command {
    let mut c = std::process::Command::new("busctl");
    c.args([
        "--user",
        "monitor",
        "--json=short",
        "--match=interface='org.freedesktop.ScreenSaver'",
        // Replies carry no interface: match them by the service that sends them.
        "--match=type='method_return',sender='org.freedesktop.ScreenSaver'",
        "--match=type='error',sender='org.freedesktop.ScreenSaver'",
        "--match=type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged'",
    ]);
    c
}

/// Watch D-Bus inhibitors in a thread; sends `true`/`false` whenever the
/// "some app is inhibiting" state flips.
pub fn spawn_watch(tx: std::sync::mpsc::Sender<bool>) {
    std::thread::spawn(move || watch_loop(busctl, tx, std::time::Duration::from_secs(2), None));
}

/// Run the monitor command again and again (with `backoff`, doubling up to a
/// minute) so a dying busctl never leaves the saver held off. `max_runs`
/// limits the runs for tests.
fn watch_loop(
    make: impl Fn() -> std::process::Command,
    tx: std::sync::mpsc::Sender<bool>,
    backoff: std::time::Duration,
    max_runs: Option<usize>,
) {
    use std::io::BufRead;
    let mut wait = backoff;
    let mut runs = 0;
    loop {
        runs += 1;
        let mut cmd = make();
        cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
        match cmd.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Not installed: retrying would only fill the log.
                eprintln!("daemon: busctl not found; D-Bus inhibitors (games, some video players) are not watched, only Wayland ones");
                return;
            }
            Err(e) => eprintln!("daemon: cannot watch D-Bus inhibitors (busctl: {e}); only Wayland inhibitors count for now"),
            Ok(mut child) => {
                eprintln!("daemon: watching D-Bus inhibitors");
                let started = std::time::Instant::now();
                // A fresh run knows nothing of earlier inhibitors.
                let mut inhibitors = super::inhibit::Inhibitors::default();
                let mut was = false;
                if let Some(out) = child.stdout.take() {
                    for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                        match parse_line(&line) {
                            Some(BusEvent::Inhibit { sender, serial, app }) => inhibitors.inhibit(&sender, serial, &app),
                            Some(BusEvent::Reply { dest, reply_serial, cookie }) => {
                                inhibitors.reply(&dest, reply_serial, cookie)
                            }
                            Some(BusEvent::UnInhibit { cookie }) => inhibitors.uninhibit(cookie),
                            Some(BusEvent::NameLost { name }) => inhibitors.name_lost(&name),
                            None => continue,
                        }
                        let now = inhibitors.active();
                        if now != was {
                            was = now;
                            if now {
                                eprintln!("daemon: held off by {}", inhibitors.apps().join(", "));
                            } else {
                                eprintln!("daemon: no D-Bus inhibitors");
                            }
                            if tx.send(now).is_err() {
                                let _ = child.kill();
                                return;
                            }
                        }
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
                // The watch ended: release any hold so the saver is not stuck off.
                if was {
                    eprintln!("daemon: D-Bus watch ended while held off; releasing");
                    if tx.send(false).is_err() {
                        return;
                    }
                }
                // A run that lasted a while was healthy: start the backoff over.
                if started.elapsed() > std::time::Duration::from_secs(60) {
                    wait = backoff;
                }
            }
        }
        if max_runs.is_some_and(|m| runs >= m) {
            return;
        }
        eprintln!("daemon: D-Bus watch ended; restarting in {} s", wait.as_secs_f32());
        std::thread::sleep(wait);
        wait = (wait * 2).min(std::time::Duration::from_secs(60));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn fake_busctl(line: &str) -> impl Fn() -> std::process::Command + use<> {
        let line = line.to_string();
        move || {
            let mut c = std::process::Command::new("sh");
            c.arg("-c").arg("printf '%s\\n' \"$LINE\"").env("LINE", &line);
            c
        }
    }

    fn inhibit_line() -> &'static str {
        SAMPLE.lines().find(|l| l.contains("\"Inhibit\"")).unwrap()
    }

    #[test]
    fn restarts_and_releases_when_busctl_ends() {
        let (tx, rx) = std::sync::mpsc::channel();
        watch_loop(fake_busctl(inhibit_line()), tx, Duration::from_millis(10), Some(2));
        let got: Vec<bool> = rx.try_iter().collect();
        assert_eq!(got, vec![true, false, true, false]);
    }

    #[test]
    fn missing_busctl_gives_up_at_once() {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (tx, _rx) = std::sync::mpsc::channel();
            watch_loop(|| std::process::Command::new("/nonexistent/busctl"), tx, Duration::from_millis(10), None);
            let _ = done_tx.send(());
        });
        assert!(done_rx.recv_timeout(Duration::from_secs(2)).is_ok(), "kept retrying a missing busctl");
    }

    #[test]
    fn quiet_end_sends_nothing() {
        let (tx, rx) = std::sync::mpsc::channel();
        watch_loop(fake_busctl("{}"), tx, Duration::from_millis(10), Some(2));
        assert_eq!(rx.try_iter().count(), 0);
    }

    const SAMPLE: &str = include_str!("busctl_sample.jsonl");
    const INHIBIT_SERIAL: u64 = 2;
    const UNINHIBIT_COOKIE: u32 = 59;

    #[test]
    fn parses_captured_inhibit_pair() {
        let ev: Vec<BusEvent> = SAMPLE.lines().filter_map(parse_line).collect();
        assert_eq!(
            ev,
            vec![
                BusEvent::Inhibit { sender: ":1.549".into(), serial: INHIBIT_SERIAL, app: "test-app".into() },
                BusEvent::NameLost { name: ":1.549".into() },
                BusEvent::UnInhibit { cookie: UNINHIBIT_COOKIE },
                BusEvent::NameLost { name: ":1.550".into() },
            ]
        );
    }

    const GAMEMODE: &str = include_str!("busctl_gamemode_sample.jsonl");

    #[test]
    fn parses_gamemode_capture() {
        let ev: Vec<BusEvent> =
            GAMEMODE.lines().filter_map(parse_line).filter(|e| !matches!(e, BusEvent::NameLost { .. })).collect();
        assert_eq!(
            ev,
            vec![
                BusEvent::Inhibit { sender: ":1.647".into(), serial: 2, app: "com.feralinteractive.GameMode".into() },
                BusEvent::Reply { dest: ":1.647".into(), reply_serial: 2, cookie: Some(18) },
                BusEvent::UnInhibit { cookie: 18 },
                BusEvent::Reply { dest: ":1.648".into(), reply_serial: 2, cookie: None },
            ]
        );
    }

    /// The captured gamemoded session (Inhibit and UnInhibit from two
    /// connections that both stay open) must hold the saver off and then
    /// release it.
    #[test]
    fn gamemode_capture_releases() {
        let (tx, rx) = std::sync::mpsc::channel();
        let lines = GAMEMODE.to_string();
        let fake = move || {
            let mut c = std::process::Command::new("sh");
            c.arg("-c").arg("printf '%s\\n' \"$LINES\"").env("LINES", &lines);
            c
        };
        watch_loop(fake, tx, Duration::from_millis(10), Some(1));
        assert_eq!(rx.try_iter().collect::<Vec<bool>>(), vec![true, false]);
    }

    #[test]
    fn ignores_junk() {
        assert_eq!(parse_line("not json"), None);
        assert_eq!(parse_line("{}"), None);
    }
}
