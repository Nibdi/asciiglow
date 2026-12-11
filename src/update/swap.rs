//! Windows install swap: replaces `asciiglow.scr` and `asciiglow.exe` in the install
//! folder with a staged new binary, undoes on failure and recovers an interrupted swap.
//! Plain file operations on a folder, so it is tested on Linux with temp folders.

use std::io;
use std::path::Path;

const SCR: &str = "asciiglow.scr";
const EXE: &str = "asciiglow.exe";
const SCR_NEW: &str = "asciiglow.scr.new";
const SCR_OLD: &str = "asciiglow.scr.old";
const EXE_OLD: &str = "asciiglow.exe.old";

/// Copies the new binary to `asciiglow.scr.new` and flushes it to disk, so a power
/// loss after the renames cannot leave an empty file behind.
pub fn stage(new_binary: &Path, dir: &Path) -> io::Result<()> {
    let target = dir.join(SCR_NEW);
    std::fs::copy(new_binary, &target)?;
    std::fs::OpenOptions::new().write(true).open(&target)?.sync_all()
}

fn rename_file(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

/// Makes `exe` a hard link to `scr`, or a copy when linking is not possible.
fn link_or_copy(scr: &Path, exe: &Path) -> io::Result<()> {
    if std::fs::hard_link(scr, exe).is_ok() {
        return Ok(());
    }
    std::fs::copy(scr, exe).map(|_| ())
}

/// Puts the staged binary in place of both names. On failure everything done so far
/// is undone and the message names the step that failed.
pub fn swap(dir: &Path) -> Result<(), String> {
    swap_with(dir, pause_after_rename, rename_file, link_or_copy)
}

/// Debug builds only: with ASCIIGLOW_UPDATE_PAUSE_AFTER_RENAME set, wait 20 seconds
/// once the old files are moved aside, so a test can kill the process in the window
/// where `asciiglow.scr` is missing. Release builds have no such pause.
#[cfg(debug_assertions)]
fn pause_after_rename() {
    if std::env::var_os("ASCIIGLOW_UPDATE_PAUSE_AFTER_RENAME").is_some() {
        eprintln!("swap: paused 20 s after the renames (ASCIIGLOW_UPDATE_PAUSE_AFTER_RENAME)");
        std::thread::sleep(std::time::Duration::from_secs(20));
    }
}

#[cfg(not(debug_assertions))]
fn pause_after_rename() {}

/// `swap` with a hook that runs once the old files are moved aside, the step that
/// moves `.new` into place and the step that creates `asciiglow.exe` passed in, so a
/// test can watch the window in the middle or make either step fail.
fn swap_with(
    dir: &Path,
    after_renames: impl Fn(),
    place_new: impl Fn(&Path, &Path) -> io::Result<()>,
    make_exe: impl Fn(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    let p = |name: &str| dir.join(name);
    let rename = |from: &str, to: &str| std::fs::rename(p(from), p(to));

    if !p(SCR_NEW).exists() {
        return Err(format!("the staged file {SCR_NEW} is missing"));
    }
    // Without the installed file the `.old` files may be the only copy: touch nothing.
    if !p(SCR).exists() {
        return Err(format!("the installed {SCR} is missing"));
    }
    // Leftovers of an earlier update; a locked one makes the rename below fail instead.
    let _ = std::fs::remove_file(p(SCR_OLD));
    let _ = std::fs::remove_file(p(EXE_OLD));

    rename(SCR, SCR_OLD).map_err(|e| format!("could not move {SCR} aside: {e}"))?;

    // A missing exe is fine: skip it and do not restore it either.
    let exe_moved = p(EXE).exists();
    if exe_moved && let Err(e) = rename(EXE, EXE_OLD) {
        let msg = format!("could not move {EXE} aside: {e}");
        return Err(undo(dir, false, false, msg));
    }
    after_renames();

    if let Err(e) = place_new(&p(SCR_NEW), &p(SCR)) {
        let msg = format!("could not put the new {SCR} in place: {e}");
        return Err(undo(dir, exe_moved, false, msg));
    }

    if let Err(e) = make_exe(&p(SCR), &p(EXE)) {
        let _ = std::fs::remove_file(p(EXE));
        let msg = format!("could not create {EXE}: {e}");
        return Err(undo(dir, exe_moved, true, msg));
    }
    Ok(())
}

/// Reverses the completed swap steps, newest first, and returns the message to report.
/// The new binary goes back to `.new` and the old files to their names, so nothing is lost.
fn undo(dir: &Path, exe_moved: bool, new_placed: bool, msg: String) -> String {
    let p = |name: &str| dir.join(name);
    let mut failed = Vec::new();
    let mut back = |from: &str, to: &str| {
        if let Err(e) = std::fs::rename(p(from), p(to)) {
            failed.push(format!("{to}: {e}"));
        }
    };
    if new_placed {
        back(SCR, SCR_NEW);
    }
    if exe_moved {
        back(EXE_OLD, EXE);
    }
    back(SCR_OLD, SCR);
    if failed.is_empty() {
        msg
    } else {
        format!("{msg} (and could not restore {})", failed.join(", "))
    }
}

/// Finishes or reverts a swap that was interrupted, so the install is usable again.
pub fn recover(dir: &Path) {
    let p = |name: &str| dir.join(name);
    if !p(SCR).exists() && p(SCR_OLD).exists() {
        let _ = std::fs::rename(p(SCR_OLD), p(SCR));
        if p(EXE_OLD).exists() && !p(EXE).exists() {
            let _ = std::fs::rename(p(EXE_OLD), p(EXE));
        }
    }
    // Interrupted between the new scr going in place and the exe being created.
    if p(SCR).exists() && !p(EXE).exists() {
        let _ = link_or_copy(&p(SCR), &p(EXE));
    }
}

/// Deletes leftovers of a finished swap, only when `asciiglow.scr` is there. Errors are
/// ignored: a running old screensaver may still hold a `.old` file on Windows.
pub fn cleanup(dir: &Path) {
    if !dir.join(SCR).exists() {
        return;
    }
    for name in [SCR_OLD, EXE_OLD, SCR_NEW] {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(dir: &Path, name: &str, bytes: &str) {
        fs::write(dir.join(name), bytes).unwrap();
    }
    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap()
    }
    fn exists(dir: &Path, name: &str) -> bool {
        dir.join(name).exists()
    }

    /// An installed folder: scr and exe hold "old".
    fn installed() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), SCR, "old");
        fs::hard_link(d.path().join(SCR), d.path().join(EXE)).unwrap();
        d
    }

    #[test]
    fn stage_copies_new_binary_over_leftover() {
        let d = installed();
        write(d.path(), SCR_NEW, "leftover");
        let src = d.path().join("download.bin");
        fs::write(&src, "new").unwrap();
        stage(&src, d.path()).unwrap();
        assert_eq!(read(d.path(), SCR_NEW), "new");
        assert_eq!(read(d.path(), SCR), "old");
    }

    #[test]
    fn swap_replaces_both_names() {
        let d = installed();
        write(d.path(), SCR_NEW, "new");
        swap(d.path()).unwrap();
        assert_eq!(read(d.path(), SCR), "new");
        assert_eq!(read(d.path(), EXE), "new");
        assert_eq!(read(d.path(), SCR_OLD), "old");
        assert_eq!(read(d.path(), EXE_OLD), "old");
        assert!(!exists(d.path(), SCR_NEW));
    }

    #[test]
    fn swap_without_exe_still_works() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), SCR, "old");
        write(d.path(), SCR_NEW, "new");
        swap(d.path()).unwrap();
        assert_eq!(read(d.path(), SCR), "new");
        assert_eq!(read(d.path(), EXE), "new");
        assert_eq!(read(d.path(), SCR_OLD), "old");
        assert!(!exists(d.path(), EXE_OLD));
    }

    #[test]
    fn swap_removes_stale_old_files_first() {
        let d = installed();
        write(d.path(), SCR_OLD, "ancient");
        write(d.path(), EXE_OLD, "ancient");
        write(d.path(), SCR_NEW, "new");
        swap(d.path()).unwrap();
        assert_eq!(read(d.path(), SCR_OLD), "old");
        assert_eq!(read(d.path(), EXE_OLD), "old");
    }

    #[test]
    fn swap_undoes_on_failure() {
        let d = installed();
        assert!(swap(d.path()).is_err());
        assert_eq!(read(d.path(), SCR), "old");
        assert_eq!(read(d.path(), EXE), "old");
        assert!(!exists(d.path(), SCR_OLD));
        assert!(!exists(d.path(), EXE_OLD));
    }

    #[test]
    fn missing_new_does_not_delete_stale_old_files() {
        let d = installed();
        write(d.path(), SCR_OLD, "keep");
        assert!(swap(d.path()).is_err());
        assert_eq!(read(d.path(), SCR_OLD), "keep");
    }

    #[test]
    fn hook_runs_after_the_old_files_are_aside_and_before_the_new_one_goes_in() {
        let d = installed();
        write(d.path(), SCR_NEW, "new");
        let seen = std::cell::Cell::new(false);
        swap_with(
            d.path(),
            || {
                seen.set(true);
                assert!(!exists(d.path(), SCR));
                assert!(!exists(d.path(), EXE));
                assert_eq!(read(d.path(), SCR_OLD), "old");
                assert_eq!(read(d.path(), EXE_OLD), "old");
                assert_eq!(read(d.path(), SCR_NEW), "new");
                // A process killed here is put right by the next start.
                recover(d.path());
                assert_eq!(read(d.path(), SCR), "old");
                assert_eq!(read(d.path(), EXE), "old");
                // Put the window back for the swap to carry on.
                fs::rename(d.path().join(SCR), d.path().join(SCR_OLD)).unwrap();
                fs::rename(d.path().join(EXE), d.path().join(EXE_OLD)).unwrap();
            },
            rename_file,
            link_or_copy,
        )
        .unwrap();
        assert!(seen.get());
        assert_eq!(read(d.path(), SCR), "new");
    }

    #[test]
    fn swap_failing_at_exe_step_restores_old_install() {
        let d = installed();
        write(d.path(), SCR_NEW, "new");
        let err = swap_with(d.path(), || {}, rename_file, |_, _| Err(io::Error::other("boom"))).unwrap_err();
        assert!(err.contains("asciiglow.exe"), "{err}");
        assert_eq!(read(d.path(), SCR), "old");
        assert_eq!(read(d.path(), EXE), "old");
        // The staged file is kept, so nothing is lost and a retry is possible.
        assert_eq!(read(d.path(), SCR_NEW), "new");
        assert!(!exists(d.path(), SCR_OLD));
        assert!(!exists(d.path(), EXE_OLD));
    }

    #[test]
    fn swap_failing_at_placing_new_restores_both_names() {
        let d = installed();
        write(d.path(), SCR_NEW, "new");
        let err = swap_with(d.path(), || {}, |_, _| Err(io::Error::other("boom")), link_or_copy)
            .unwrap_err();
        assert!(err.contains("new asciiglow.scr"), "{err}");
        assert_eq!(read(d.path(), SCR), "old");
        assert_eq!(read(d.path(), EXE), "old");
        assert_eq!(read(d.path(), SCR_NEW), "new");
        assert!(!exists(d.path(), SCR_OLD));
        assert!(!exists(d.path(), EXE_OLD));
    }

    #[test]
    fn swap_with_only_old_files_fails_and_keeps_them() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), SCR_OLD, "old");
        write(d.path(), EXE_OLD, "old");
        write(d.path(), SCR_NEW, "new");
        assert!(swap(d.path()).is_err());
        assert_eq!(read(d.path(), SCR_OLD), "old");
        assert_eq!(read(d.path(), EXE_OLD), "old");
        assert_eq!(read(d.path(), SCR_NEW), "new");
        assert!(!exists(d.path(), SCR));
    }

    #[test]
    fn recover_after_interrupted_swap() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), SCR_OLD, "old");
        write(d.path(), EXE_OLD, "old");
        write(d.path(), SCR_NEW, "new");
        recover(d.path());
        assert_eq!(read(d.path(), SCR), "old");
        assert_eq!(read(d.path(), EXE), "old");
        assert!(!exists(d.path(), SCR_OLD));
        assert!(!exists(d.path(), EXE_OLD));
    }

    #[test]
    fn recover_noop_when_installed() {
        let d = installed();
        write(d.path(), SCR_OLD, "older");
        write(d.path(), EXE_OLD, "older");
        recover(d.path());
        assert_eq!(read(d.path(), SCR), "old");
        assert_eq!(read(d.path(), SCR_OLD), "older");
        assert_eq!(read(d.path(), EXE_OLD), "older");
    }

    #[test]
    fn recover_recreates_missing_exe() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), SCR, "new");
        write(d.path(), SCR_OLD, "old");
        write(d.path(), EXE_OLD, "old");
        recover(d.path());
        assert_eq!(read(d.path(), SCR), "new");
        assert_eq!(read(d.path(), EXE), "new");
        assert_eq!(read(d.path(), SCR_OLD), "old");
    }

    #[test]
    fn recover_does_not_overwrite_existing_exe() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), SCR_OLD, "old");
        write(d.path(), EXE_OLD, "old");
        write(d.path(), EXE, "kept");
        recover(d.path());
        assert_eq!(read(d.path(), SCR), "old");
        assert_eq!(read(d.path(), EXE), "kept");
        assert!(exists(d.path(), EXE_OLD));
    }

    #[test]
    fn cleanup_removes_leftovers() {
        let d = installed();
        write(d.path(), SCR_OLD, "old");
        write(d.path(), EXE_OLD, "old");
        write(d.path(), SCR_NEW, "new");
        cleanup(d.path());
        assert!(!exists(d.path(), SCR_OLD));
        assert!(!exists(d.path(), EXE_OLD));
        assert!(!exists(d.path(), SCR_NEW));
        assert_eq!(read(d.path(), SCR), "old");
        assert_eq!(read(d.path(), EXE), "old");
    }

    #[test]
    fn cleanup_keeps_old_files_when_scr_missing() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), SCR_OLD, "old");
        write(d.path(), EXE_OLD, "old");
        cleanup(d.path());
        assert!(exists(d.path(), SCR_OLD));
        assert!(exists(d.path(), EXE_OLD));
    }
}
