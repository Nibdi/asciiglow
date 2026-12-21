//! Linux install: the package manager runs as root through pkexec (the desktop's
//! password dialog), then the idle watcher is restarted on the new binary and
//! Settings is opened again. Linux-only.

use std::fs::{self, OpenOptions};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::download::effective_uid;
use super::kind::{InstallKind, PACKAGE_BINARY};
use super::{InstallOutcome, Release};

/// How long the old idle watcher gets to let go of its lock after SIGTERM.
const DAEMON_STOP_WAIT: Duration = Duration::from_secs(5);
const DAEMON_POLL: Duration = Duration::from_millis(100);

/// What the password dialog and the package manager came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PkexecOutcome {
    Installed,
    /// The dialog was dismissed (pkexec exits 126).
    Cancelled,
    Failed,
}

/// Reads pkexec's exit code. 127 means pkexec could not run the command; any other
/// non-zero code (or none, when a signal ended it) is a failed install.
pub fn pkexec_outcome(manager: &Manager, code: Option<i32>) -> PkexecOutcome {
    match code {
        Some(0) => PkexecOutcome::Installed,
        Some(c) if manager.also_installed.contains(&c) => PkexecOutcome::Installed,
        Some(126) => PkexecOutcome::Cancelled,
        _ => PkexecOutcome::Failed,
    }
}

/// The process ids of this user's `asciiglow --daemon`, found by reading
/// `<proc_root>/<pid>/cmdline`. Settings and the saver are not matched, and
/// `own_pid` (the caller) is never returned.
pub fn daemon_pids(proc_root: &Path, uid: u32, own_pid: i32) -> Vec<i32> {
    let Ok(entries) = fs::read_dir(proc_root) else { return Vec::new() };
    let mut pids: Vec<i32> = entries
        .flatten()
        .filter_map(|e| {
            let pid: i32 = e.file_name().to_str()?.parse().ok()?;
            if pid == own_pid || e.metadata().ok()?.uid() != uid {
                return None;
            }
            let cmdline = fs::read(e.path().join("cmdline")).ok()?;
            is_daemon_cmdline(&cmdline).then_some(pid)
        })
        .collect();
    pids.sort_unstable();
    pids
}

/// True for the contents of a cmdline file (arguments separated by NUL) of
/// `asciiglow --daemon`, however the program was named by path.
fn is_daemon_cmdline(cmdline: &[u8]) -> bool {
    let mut args = cmdline.split(|b| *b == 0).filter(|a| !a.is_empty());
    let program = args.next().and_then(|a| Path::new(std::str::from_utf8(a).ok()?).file_name().map(|n| n.to_os_string()));
    program.is_some_and(|p| p == "asciiglow") && args.any(|a| a == b"--daemon")
}

/// Quotes `s` for a shell only when it needs it, so the printed command can be pasted.
fn shell_word(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._+-:~".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// A program that installs a package file.
#[derive(Debug, PartialEq)]
pub struct Manager {
    /// Its absolute path for pkexec, so a PATH entry cannot swap it.
    path: &'static str,
    /// The short name shown in the terminal hint.
    shown: &'static str,
    install_args: &'static [&'static str],
    /// Exit codes other than 0 that mean "installed".
    also_installed: &'static [i32],
}

const APT: Manager = Manager { path: "/usr/bin/apt-get", shown: "apt", install_args: &["install", "-y"], also_installed: &[] };
const DNF: Manager = Manager { path: "/usr/bin/dnf", shown: "dnf", install_args: &["install", "-y"], also_installed: &[] };
/// openSUSE. 102 and 103: installed, and a reboot or a restart of zypper is advised.
const ZYPPER: Manager = Manager {
    path: "/usr/bin/zypper",
    shown: "zypper",
    install_args: &["--non-interactive", "install", "--allow-unsigned-rpm"],
    also_installed: &[102, 103],
};

/// The package manager for this kind of install. `exists`: whether a program is there.
fn manager_for(kind: InstallKind, exists: impl Fn(&str) -> bool) -> Option<&'static Manager> {
    match kind {
        InstallKind::Deb => Some(&APT),
        InstallKind::Rpm if exists(ZYPPER.path) => Some(&ZYPPER),
        InstallKind::Rpm => Some(&DNF),
        _ => None,
    }
}

/// What went wrong plus the command the user can run by hand instead.
fn failure_message(manager: &Manager, file: &Path, detail: &str) -> String {
    format!("{detail}. Run this in a terminal: sudo {} install {}", manager.shown, shell_word(&file.to_string_lossy()))
}

fn exit_detail(code: Option<i32>) -> String {
    match code {
        Some(127) => "the install could not start (exit code 127)".to_string(),
        Some(c) => format!("the install failed (exit code {c})"),
        None => "the install failed".to_string(),
    }
}

/// Environment the idle watcher needs to reach the desktop, passed on to the
/// transient service because systemd's user manager may not have it.
const DESKTOP_VARS: [&str; 6] =
    ["WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS"];

/// The `systemd-run` arguments that start `asciiglow <mode>` (the idle watcher or Settings)
/// as its own user service, passing on those of `vars` that are set. Its own service, so it
/// is not stopped with this process when this one was itself started as a service.
fn systemd_run_args(vars: &[&str], is_set: impl Fn(&str) -> bool, mode: &str) -> Vec<String> {
    let mut args = vec!["--user".to_string(), "--collect".to_string()];
    args.extend(vars.iter().filter(|v| is_set(v)).map(|v| format!("--setenv={v}")));
    args.push(PACKAGE_BINARY.to_string());
    args.push(mode.to_string());
    args
}

/// Sends `signal` ("TERM" or "KILL") to `pids`. Best effort.
fn signal(pids: &[i32], signal: &str) {
    for pid in pids {
        let _ = Command::new("kill")
            .arg(format!("-{signal}"))
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Waits up to `wait` for nobody to hold `lock_path` (the idle watcher's single-instance lock).
fn wait_for_lock_free(lock_path: &Path, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    loop {
        // Same file the daemon locks; opened without truncating.
        let free = OpenOptions::new().write(true).create(true).truncate(false).open(lock_path).is_ok_and(|f| f.try_lock().is_ok());
        if free {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(DAEMON_POLL);
    }
}

/// Stops the old idle watcher: SIGTERM, a wait for its lock, then SIGKILL if it hangs on.
fn stop_daemons(pids: &[i32]) {
    signal(pids, "TERM");
    if !wait_for_lock_free(&crate::config::cache_dir().join("daemon.lock"), DAEMON_STOP_WAIT) {
        signal(pids, "KILL");
        std::thread::sleep(DAEMON_POLL * 5);
    }
}

/// Starts `program args` detached from this process: `setsid -f`, else a plain spawn.
fn spawn_detached(program: &str, args: &[&str]) -> Result<(), String> {
    let via_setsid = Command::new("setsid")
        .arg("-f")
        .arg(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if via_setsid.is_ok_and(|s| s.success()) {
        return Ok(());
    }
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not start {program}: {e}"))
}

/// Starts `asciiglow <mode>` as a user service so it outlives this window; a detached
/// spawn when systemd-run is missing or refuses.
fn start_as_service(mode: &str) -> Result<(), String> {
    let args = systemd_run_args(&DESKTOP_VARS, |v| std::env::var_os(v).is_some(), mode);
    let ok = Command::new("systemd-run")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok { Ok(()) } else { spawn_detached(PACKAGE_BINARY, &[mode]) }
}

/// Of the entries in the temp folder, the update folders to delete: those of a version this
/// copy already is (or is newer than). Anything not named like an update folder is left alone.
fn stale_work_dirs(names: &[String], current: &str) -> Vec<String> {
    let current = super::parse_version(current);
    names
        .iter()
        .filter(|n| {
            n.strip_prefix("asciiglow-update-")
                .and_then(super::parse_version)
                .is_some_and(|v| Some(v) <= current)
        })
        .cloned()
        .collect()
}

/// Deletes update folders left in the temp folder by a finished update. Only real folders
/// (not links) owned by this user. Best effort.
pub fn clean_work_dirs() {
    let tmp = std::env::temp_dir();
    let Ok(uid) = effective_uid() else { return };
    let Ok(entries) = fs::read_dir(&tmp) else { return };
    let names: Vec<String> = entries.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    for name in stale_work_dirs(&names, super::CURRENT) {
        let path = tmp.join(&name);
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.is_dir() && meta.uid() == uid {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

/// Installs the downloaded package with pkexec, restarts the idle watcher when one was
/// running and opens Settings on the new version. Does not return `Relaunching` until
/// the new Settings was started.
pub fn install(kind: InstallKind, file: &Path, release: &Release) -> Result<InstallOutcome, String> {
    let manager = manager_for(kind, |p| Path::new(p).exists()).ok_or("this copy cannot update itself")?;
    let file: PathBuf = std::path::absolute(file).map_err(|e| format!("bad file path: {e}"))?;
    let status = match Command::new("pkexec")
        .arg(manager.path)
        .args(manager.install_args)
        .arg(&file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(failure_message(manager, &file, "the password dialog (pkexec) is not installed"));
        }
        Err(e) => return Err(failure_message(manager, &file, &format!("could not start pkexec ({e})"))),
    };
    match pkexec_outcome(manager, status.code()) {
        PkexecOutcome::Cancelled => return Ok(InstallOutcome::Cancelled),
        PkexecOutcome::Failed => return Err(failure_message(manager, &file, &exit_detail(status.code()))),
        PkexecOutcome::Installed => {}
    }

    // The new files are in place; what follows is best effort except opening Settings.
    let pids = effective_uid()
        .map(|uid| daemon_pids(Path::new("/proc"), uid, std::process::id() as i32))
        .unwrap_or_default();
    if !pids.is_empty() {
        stop_daemons(&pids);
        let _ = start_as_service("--daemon");
    }
    start_as_service("--settings")
        .map(|()| InstallOutcome::Relaunching)
        .map_err(|_| super::installed_not_reopened(&release.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkexec_codes() {
        assert_eq!(pkexec_outcome(&APT, Some(0)), PkexecOutcome::Installed);
        assert_eq!(pkexec_outcome(&APT, Some(126)), PkexecOutcome::Cancelled);
        assert_eq!(pkexec_outcome(&APT, Some(127)), PkexecOutcome::Failed);
        assert_eq!(pkexec_outcome(&APT, Some(1)), PkexecOutcome::Failed);
        assert_eq!(pkexec_outcome(&APT, None), PkexecOutcome::Failed);
    }

    fn fake_proc(entries: &[(&str, &[u8])]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for (pid, cmdline) in entries {
            let dir = root.path().join(pid);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("cmdline"), cmdline).unwrap();
        }
        root
    }

    #[test]
    fn finds_only_own_daemon() {
        let root = fake_proc(&[
            ("100", b"/usr/bin/asciiglow\0--daemon\0"),
            ("101", b"/usr/bin/asciiglow\0--settings\0"),
            ("102", b"/usr/bin/other\0--daemon\0"),
            ("103", b"asciiglow\0--daemon\0"),
        ]);
        // Entries that are not processes are skipped.
        fs::create_dir(root.path().join("self")).unwrap();
        fs::write(root.path().join("uptime"), "1").unwrap();
        // A process without a readable cmdline (a kernel thread) is skipped.
        fs::create_dir(root.path().join("104")).unwrap();
        let me = effective_uid().unwrap();
        assert_eq!(daemon_pids(root.path(), me, 1), vec![100, 103]);
        // The caller's own pid is left out.
        assert_eq!(daemon_pids(root.path(), me, 100), vec![103]);
        // Someone else's processes are never touched.
        assert_eq!(daemon_pids(root.path(), me + 1, 1), Vec::<i32>::new());
        assert_eq!(daemon_pids(&root.path().join("missing"), me, 1), Vec::<i32>::new());
    }

    #[test]
    fn cmdline_matching() {
        assert!(is_daemon_cmdline(b"/usr/bin/asciiglow\0--daemon\0"));
        assert!(!is_daemon_cmdline(b"/usr/bin/asciiglow\0--settings\0"));
        assert!(!is_daemon_cmdline(b"/usr/bin/asciiglow-other\0--daemon\0"));
        assert!(!is_daemon_cmdline(b"/usr/bin/asciiglow-old\0--daemon\0"));
        assert!(!is_daemon_cmdline(b"vim\0asciiglow\0--daemon\0"));
        assert!(!is_daemon_cmdline(b"--daemon\0"));
        assert!(!is_daemon_cmdline(b""));
    }

    #[test]
    fn failure_text_carries_the_manual_command() {
        let file = Path::new("/tmp/asciiglow-update-0.6.0/asciiglow_0.6.0-1_amd64.deb");
        assert_eq!(
            failure_message(&APT, file, &exit_detail(Some(100))),
            "the install failed (exit code 100). Run this in a terminal: sudo apt install /tmp/asciiglow-update-0.6.0/asciiglow_0.6.0-1_amd64.deb"
        );
        let rpm = Path::new("/tmp/x/asciiglow-0.6.0-1.x86_64.rpm");
        assert_eq!(
            failure_message(&DNF, rpm, &exit_detail(Some(127))),
            "the install could not start (exit code 127). Run this in a terminal: sudo dnf install /tmp/x/asciiglow-0.6.0-1.x86_64.rpm"
        );
        assert_eq!(exit_detail(None), "the install failed");
        // A path with a space stays one word.
        assert_eq!(shell_word("/tmp/a b/c.deb"), "'/tmp/a b/c.deb'");
        assert_eq!(shell_word("/tmp/it's"), r"'/tmp/it'\''s'");
    }

    #[test]
    fn idle_watcher_service_gets_only_the_desktop_vars_that_are_set() {
        let args = systemd_run_args(&DESKTOP_VARS, |v| v == "WAYLAND_DISPLAY" || v == "XDG_RUNTIME_DIR", "--daemon");
        assert_eq!(
            args,
            ["--user", "--collect", "--setenv=WAYLAND_DISPLAY", "--setenv=XDG_RUNTIME_DIR", "/usr/bin/asciiglow", "--daemon"]
        );
        // Settings is reopened the same way, as its own service.
        let args = systemd_run_args(&DESKTOP_VARS, |_| false, "--settings");
        assert_eq!(args, ["--user", "--collect", "/usr/bin/asciiglow", "--settings"]);
    }

    #[test]
    fn stale_work_dirs_are_update_folders_up_to_the_running_version() {
        let names: Vec<String> =
            ["asciiglow-update-0.5.0", "asciiglow-update-0.6.0", "asciiglow-update-0.7.0", "asciiglow-update-junk", "other-0.1.0", "asciiglow-saver"]
                .iter()
                .map(|s| s.to_string())
                .collect();
        assert_eq!(stale_work_dirs(&names, "0.6.0"), ["asciiglow-update-0.5.0", "asciiglow-update-0.6.0"]);
        assert!(stale_work_dirs(&names, "0.4.0").is_empty());
    }

    #[test]
    fn waits_for_a_held_lock_and_sees_a_free_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.lock");
        // No file yet: free.
        assert!(wait_for_lock_free(&path, Duration::from_millis(300)));
        let holder = fs::File::create(&path).unwrap();
        holder.try_lock().unwrap();
        assert!(!wait_for_lock_free(&path, Duration::from_millis(300)));
        drop(holder);
        assert!(wait_for_lock_free(&path, Duration::from_millis(300)));
    }

    #[test]
    fn rpm_systems_use_the_manager_they_have() {
        let with = |have: &'static [&'static str]| move |p: &str| have.contains(&p);
        assert_eq!(manager_for(InstallKind::Rpm, with(&["/usr/bin/dnf"])), Some(&DNF));
        assert_eq!(manager_for(InstallKind::Rpm, with(&["/usr/bin/zypper"])), Some(&ZYPPER));
        // openSUSE with dnf added: its own manager.
        assert_eq!(manager_for(InstallKind::Rpm, with(&["/usr/bin/dnf", "/usr/bin/zypper"])), Some(&ZYPPER));
        assert_eq!(manager_for(InstallKind::Rpm, with(&[])), Some(&DNF));
        assert_eq!(manager_for(InstallKind::Deb, with(&["/usr/bin/zypper"])), Some(&APT));
        assert_eq!(manager_for(InstallKind::LinuxSource, with(&["/usr/bin/dnf"])), None);
        assert_eq!(ZYPPER.install_args, ["--non-interactive", "install", "--allow-unsigned-rpm"]);
        assert_eq!(
            failure_message(&ZYPPER, Path::new("/tmp/x/a.rpm"), "the install failed"),
            "the install failed. Run this in a terminal: sudo zypper install /tmp/x/a.rpm"
        );
    }

    #[test]
    fn zypper_asking_for_a_restart_is_an_installed_package() {
        for code in [102, 103] {
            assert_eq!(pkexec_outcome(&ZYPPER, Some(code)), PkexecOutcome::Installed);
            assert_eq!(pkexec_outcome(&APT, Some(code)), PkexecOutcome::Failed);
        }
        assert_eq!(pkexec_outcome(&ZYPPER, Some(104)), PkexecOutcome::Failed);
    }
}
