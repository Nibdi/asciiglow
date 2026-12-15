//! Windows install: unpack the download, start its program in `--finish-update` mode
//! and let it replace the files once this window has closed. Windows-only.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

use super::finish;
use super::{InstallOutcome, Release, kind, swap};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// The new program writes this file in the update folder to say it is running.
const MARKER: &str = "started";
const NEW_EXE: &str = "asciiglow-new.exe";
const START_WAIT: Duration = Duration::from_secs(10);
const EXIT_WAIT_MS: u32 = 60_000;

/// The folder this installed copy runs from.
fn install_dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

/// `%LOCALAPPDATA%\Programs\asciiglow`, the only folder versions before 0.6.0 install to.
fn default_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("Programs").join("asciiglow"))
}

/// Windows' own tar (it unpacks zip files). Git's GNU tar on the PATH would read
/// `C:\...` as a host name, so the one in System32 is asked for by path.
fn tar_program() -> PathBuf {
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let path = system.join("System32").join("tar.exe");
    if path.exists() { path } else { PathBuf::from("tar.exe") }
}

/// Unpacks `asciiglow.scr` from `zip` into `work` and copies it to `asciiglow-new.exe`,
/// the program that does the swap. The copy keeps the unpacked file free.
fn unpack(zip: &Path, work: &Path) -> Result<PathBuf, String> {
    let out = Command::new(tar_program())
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(work)
        .arg("asciiglow.scr")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("could not unpack the download: {e}"))?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr);
        let detail = detail.trim();
        return Err(if detail.is_empty() { "could not unpack the download".into() } else { format!("could not unpack the download ({detail})") });
    }
    let new_exe = work.join(NEW_EXE);
    let _ = std::fs::remove_file(&new_exe);
    std::fs::copy(work.join("asciiglow.scr"), &new_exe).map_err(|e| format!("could not prepare the new version: {e}"))?;
    Ok(new_exe)
}

/// Waits up to `START_WAIT` for the marker. A program that exits first, or never
/// answers, is an error (and a hung one is stopped, so it cannot swap files later).
fn wait_for_marker(child: &mut Child, marker: &Path) -> Result<(), String> {
    let end = Instant::now() + START_WAIT;
    loop {
        if marker.exists() {
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            // It may have written the marker just before it ended.
            return if marker.exists() { Ok(()) } else { Err(finish::no_marker_message(finish::NoMarker::Exited(status.code()))) };
        }
        if Instant::now() >= end {
            let _ = child.kill();
            return Err(finish::no_marker_message(finish::NoMarker::TimedOut));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Unpacks the download and starts the new program, which waits for this process to
/// exit, swaps the files and opens Settings again. Returns `Relaunching` only once the
/// new program has said it is running, because the caller exits right after.
pub fn install(file: &Path, _release: &Release) -> Result<InstallOutcome, String> {
    let dir = install_dir().ok_or("could not find the install folder")?;
    let work = file.parent().ok_or("the download has no folder")?;
    let new_exe = unpack(file, work)?;
    let marker = work.join(MARKER);
    let _ = std::fs::remove_file(&marker);
    let mut child = Command::new(&new_exe)
        .arg("--finish-update")
        .arg(std::process::id().to_string())
        .arg(&dir)
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| finish::spawn_failure(&e))?;
    wait_for_marker(&mut child, &marker)?;
    Ok(InstallOutcome::Relaunching)
}

/// Waits until process `pid` has ended, at most `ms` milliseconds. A process that is
/// already gone (or cannot be opened) counts as ended.
fn wait_for_exit(pid: u32, ms: u32) -> bool {
    // SAFETY: OpenProcess and WaitForSingleObject take plain values; the handle is closed below.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return true;
        }
        let done = WaitForSingleObject(handle, ms) == WAIT_OBJECT_0;
        CloseHandle(handle);
        done
    }
}

/// Starts the installed Settings window (`asciiglow.exe /c`).
fn open_settings(dir: &Path) {
    let _ = Command::new(dir.join("asciiglow.exe"))
        .arg("/c")
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// The `--finish-update <pid> [folder]` mode, run as `asciiglow-new.exe` in the update folder:
/// say it is running, wait for the old Settings window (`pid`) to close, replace the
/// installed files, open Settings again. A failure puts the old files back, leaves its
/// reason for Settings to show, and opens the old Settings. Returns the exit code.
pub fn finish_update(pid: u32, dir: Option<PathBuf>) -> i32 {
    let Ok(me) = std::env::current_exe() else { return 1 };
    let Some(work) = me.parent() else { return 1 };
    // The old window is waiting for this file, so write it first of all.
    if std::fs::write(work.join(MARKER), b"started").is_err() {
        return 1;
    }
    let Some(dir) = dir.or_else(default_dir) else {
        finish::write_error(&finish::error_file(), "could not find the install folder");
        return 1;
    };
    let result = if wait_for_exit(pid, EXIT_WAIT_MS) {
        swap::stage(&me, &dir).map_err(|e| format!("could not copy the new version: {e}")).and_then(|()| swap::swap(&dir))
    } else {
        Err("the old window did not close".to_string())
    };
    match result {
        Ok(()) => {
            swap::cleanup(&dir);
            if crate::win::setup::install_location().is_some_and(|d| d.canonicalize().ok() == dir.canonicalize().ok())
                && let Err(e) = crate::win::setup::set_listed_version(super::CURRENT)
            {
                eprintln!("update: {e}");
            }
            open_settings(&dir);
            0
        }
        Err(reason) => {
            eprintln!("update: {reason}");
            swap::recover(&dir);
            swap::cleanup(&dir);
            finish::write_error(&finish::error_file(), &reason);
            open_settings(&dir);
            1
        }
    }
}

/// On every start of an installed copy: put right an interrupted swap, delete its
/// leftovers and the update folders of older versions. Best effort, never fails the start.
pub fn startup_recovery() {
    if kind::install_kind() != kind::InstallKind::Windows {
        return;
    }
    let Some(dir) = install_dir() else { return };
    swap::recover(&dir);
    swap::cleanup(&dir);
    let updates = crate::config::cache_dir().join("update");
    let Ok(entries) = std::fs::read_dir(&updates) else { return };
    let names: Vec<String> = entries.flatten().filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().into_string().ok()).collect();
    for name in finish::old_work_folders(&names, super::CURRENT) {
        let _ = std::fs::remove_dir_all(updates.join(name));
    }
}
