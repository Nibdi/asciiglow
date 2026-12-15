//! The parts of the Windows finish-update mode that are plain logic: reading the
//! arguments, picking old work folders, the error file and the error texts. The
//! Windows calls themselves are in `windows.rs`. Tested on every system.

// Only the Windows build (and the tests) call most of this.
#![cfg_attr(not(windows), allow(dead_code))]

use std::io;
use std::path::{Path, PathBuf};

use super::parse_version;

/// Shown when Windows refuses to start the downloaded program.
pub const BLOCKED: &str = "Windows blocked the new version. Smart App Control can do this to unsigned programs.";

/// `--finish-update <pid> [folder]` (program name left out): the pid of the Settings
/// process that started the update and the folder it is installed in. Versions before
/// 0.6.0 do not send the folder. None when the flag is missing or the pid is not a number.
pub fn parse_finish_args(args: &[String]) -> Option<(u32, Option<PathBuf>)> {
    let at = args.iter().position(|a| a == "--finish-update")?;
    Some((args.get(at + 1)?.parse().ok()?, args.get(at + 2).map(PathBuf::from)))
}

/// Windows says "access denied" (5), "blocked by policy" (1260) or "Application
/// Control policy" (4551) when Smart App Control stops an unsigned program.
pub fn is_blocked(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(5 | 1260 | 4551))
}

/// The text for a program that could not be started.
pub fn spawn_failure(e: &io::Error) -> String {
    if is_blocked(e) { BLOCKED.to_string() } else { format!("could not start the new version: {e}") }
}

/// Why a started new version never wrote its marker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoMarker {
    /// It ended on its own, with this exit code (None when it has none).
    Exited(Option<i32>),
    /// It was still there after the wait.
    TimedOut,
}

/// The text for a new version that started but did not say it was running. Smart App
/// Control is named only for an exit code Windows uses when it blocks a program.
pub fn no_marker_message(why: NoMarker) -> String {
    match why {
        NoMarker::TimedOut => "The new version did not start in time.".to_string(),
        NoMarker::Exited(Some(code)) if matches!(code, 5 | 1260 | 4551) => {
            format!("The new version closed right away (exit code {code}). {BLOCKED}")
        }
        NoMarker::Exited(Some(code)) => format!("The new version closed right away (exit code {code})."),
        NoMarker::Exited(None) => "The new version closed right away.".to_string(),
    }
}

/// Of the folders in `update\`, the ones to delete: every version this copy already is
/// (or is newer than), so a finished update leaves nothing behind. Only a newer version,
/// an update still under way, stays. Names that are not versions are junk and go too.
pub fn old_work_folders(names: &[String], current: &str) -> Vec<String> {
    let current = parse_version(current);
    names.iter().filter(|n| parse_version(n).is_none_or(|v| Some(v) <= current)).cloned().collect()
}

/// Where a failed update leaves its reason for Settings to show.
pub fn error_file() -> PathBuf {
    crate::config::cache_dir().join("update-error.txt")
}

pub fn write_error(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, text);
}

/// Reads the reason a last update failed, once: the file is deleted. None when there is none.
pub fn take_error(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok();
    let _ = std::fs::remove_file(path);
    let text = text?.trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn finish_args() {
        assert_eq!(parse_finish_args(&args(&["--finish-update", "1234"])), Some((1234, None)));
        assert_eq!(parse_finish_args(&args(&["--finish-update", "1234", r"D:\My Apps\asciiglow"])), Some((1234, Some(PathBuf::from(r"D:\My Apps\asciiglow")))));
        assert_eq!(parse_finish_args(&args(&["--finish-update"])), None);
        assert_eq!(parse_finish_args(&args(&["--finish-update", "abc"])), None);
        assert_eq!(parse_finish_args(&args(&["--finish-update", "-5"])), None);
        assert_eq!(parse_finish_args(&args(&["--finish-update", ""])), None);
        assert_eq!(parse_finish_args(&args(&["/c"])), None);
        assert_eq!(parse_finish_args(&args(&[])), None);
        // The pid is the word after the flag, wherever the flag is.
        assert_eq!(parse_finish_args(&args(&["x", "--finish-update", "7"])), Some((7, None)));
    }

    #[test]
    fn blocked_errors() {
        assert!(is_blocked(&io::Error::from_raw_os_error(5)));
        assert!(is_blocked(&io::Error::from_raw_os_error(1260)));
        assert!(is_blocked(&io::Error::from_raw_os_error(4551)));
        assert!(is_blocked(&io::Error::from(io::ErrorKind::PermissionDenied)));
        assert!(!is_blocked(&io::Error::from(io::ErrorKind::NotFound)));
        assert_eq!(spawn_failure(&io::Error::from_raw_os_error(4551)), BLOCKED);
        assert!(spawn_failure(&io::Error::other("boom")).ends_with("boom"));
        assert!(!spawn_failure(&io::Error::other("boom")).contains("Smart App Control"));
    }

    #[test]
    fn no_marker_messages() {
        assert_eq!(no_marker_message(NoMarker::TimedOut), "The new version did not start in time.");
        assert_eq!(no_marker_message(NoMarker::Exited(Some(1))), "The new version closed right away (exit code 1).");
        assert_eq!(no_marker_message(NoMarker::Exited(None)), "The new version closed right away.");
        for code in [5, 1260, 4551] {
            let m = no_marker_message(NoMarker::Exited(Some(code)));
            assert!(m.starts_with(&format!("The new version closed right away (exit code {code}).")), "{m}");
            assert!(m.ends_with(BLOCKED), "{m}");
        }
        assert!(!no_marker_message(NoMarker::TimedOut).contains("Smart App Control"));
        assert!(!no_marker_message(NoMarker::Exited(Some(1))).contains("Smart App Control"));
    }

    #[test]
    fn deletes_work_folders_up_to_the_running_version() {
        let names = |a: &[&str]| args(a);
        // Running 0.6.0: older and equal versions go, a newer one (update under way) stays.
        assert_eq!(old_work_folders(&names(&["0.5.1", "0.6.0", "0.10.0"]), "0.6.0"), names(&["0.5.1", "0.6.0"]));
        assert_eq!(old_work_folders(&names(&["0.6.1"]), "0.6.0"), Vec::<String>::new());
        assert_eq!(old_work_folders(&[], "0.6.0"), Vec::<String>::new());
        // Not a version: junk, deleted.
        assert_eq!(old_work_folders(&names(&["junk", "0.7.0"]), "0.6.0"), names(&["junk"]));
    }

    #[test]
    fn the_error_file_is_read_once() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("sub").join("update-error.txt");
        assert_eq!(take_error(&f), None);
        write_error(&f, "could not move asciiglow.scr aside: locked\n");
        assert_eq!(take_error(&f), Some("could not move asciiglow.scr aside: locked".to_string()));
        assert!(!f.exists());
        assert_eq!(take_error(&f), None);
        // An empty file says nothing, and is still removed.
        write_error(&f, "  \n");
        assert_eq!(take_error(&f), None);
        assert!(!f.exists());
    }
}
