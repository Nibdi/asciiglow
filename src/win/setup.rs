//! The Windows settings part of asciiglow-setup.exe (packaging/asciiglow-setup.iss):
//! make ASCII Glow the screensaver, and put the old settings back on uninstall.
//! Same rules and same install-state.json as install.ps1 and uninstall.ps1.

use super::power::{Ours, Prev, State};

/// Exit code of `--setup-apply` when the display-off time was raised; setup tells the user.
pub const RAISED: i32 = 10;
/// Wait time when Windows has none, in seconds.
const DEFAULT_WAIT: u32 = 300;
/// How long the screensaver gets before the display turns off, when we have to move that.
const SAVER_SECS: u32 = 1800;

/// What setup asked for on the command line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Job {
    Apply,
    Restore,
}

pub fn parse_args(args: &[String]) -> Option<Job> {
    match args.first().map(String::as_str) {
        Some("--setup-apply") => Some(Job::Apply),
        Some("--setup-restore") => Some(Job::Restore),
        _ => None,
    }
}

/// `--setup-pick-folder <owner window> <result file> <start folder>`: the Browse button.
/// Setup lets us open the folder window, as Inno Setup's dark mode paints white boxes
/// in one that setup itself opens.
#[derive(Debug, PartialEq)]
pub struct PickArgs {
    pub owner: isize,
    pub result: std::path::PathBuf,
    pub start: std::path::PathBuf,
}

pub fn parse_pick_args(args: &[String]) -> Option<PickArgs> {
    match args {
        [flag, owner, result, start] if flag == "--setup-pick-folder" => {
            // Setup ends the folder in `\.` to keep its quotes right; components() drops that.
            let start = std::path::Path::new(start).components().collect();
            Some(PickArgs { owner: owner.parse().ok()?, result: result.into(), start })
        }
        _ => None,
    }
}

/// Windows' screensaver values now; "" = not set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub scrnsave: String,
    pub active: String,
    pub timeout: String,
    pub secure: String,
}

#[derive(Debug, PartialEq)]
pub struct InstallPlan {
    /// The record to save before anything is changed. A change that then fails
    /// leaves a value that is not ours, which uninstall does not touch.
    pub state: State,
    /// Wait time to set, only when Windows has none.
    pub timeout: Option<u32>,
    /// Display-off time to set, only when the display would turn off before the screensaver.
    pub raise_to: Option<u32>,
}

/// `saved`: the record of an earlier install; its first values stay the ones to go
/// back to. `saved_plan_exists`: whether the power plan in it is still there.
pub fn plan_install(saved: Option<State>, now: &Now, scheme: &str, display_off: u32, saved_plan_exists: bool, scr: &str) -> InstallPlan {
    let mut state = saved.unwrap_or_else(|| State {
        version: 1,
        scheme: scheme.to_string(),
        prev: Prev {
            scrnsave: now.scrnsave.clone(),
            active: now.active.clone(),
            timeout: now.timeout.clone(),
            display_off_ac: display_off,
            secure: now.secure.clone(),
        },
        ours: Ours { scrnsave: String::new(), timeout: String::new(), display_off_ac: None, secure: String::new() },
    });
    if !saved_plan_exists {
        state.scheme = scheme.to_string();
        state.prev.display_off_ac = display_off;
        state.ours.display_off_ac = None;
    }
    // Not changed here, but recorded so a later change in Settings can be undone.
    if state.ours.secure.is_empty() {
        state.prev.secure = now.secure.clone();
        state.ours.secure = if now.secure.is_empty() { "0".into() } else { now.secure.clone() };
    }
    state.ours.scrnsave = scr.to_string();
    let (wait, timeout) = match now.timeout.parse::<u32>() {
        Ok(w) if w > 0 => (w, None),
        _ => (DEFAULT_WAIT, Some(DEFAULT_WAIT)),
    };
    if let Some(t) = timeout {
        state.ours.timeout = t.to_string();
    }
    let too_early = display_off != 0 && display_off <= wait && state.scheme.eq_ignore_ascii_case(scheme);
    let raise_to = too_early.then(|| wait.saturating_add(SAVER_SECS));
    if raise_to.is_some() {
        state.ours.display_off_ac = raise_to;
    }
    InstallPlan { state, timeout, raise_to }
}

/// Values to write on uninstall; None = leave as it is, Some("") = delete.
#[derive(Debug, Default, PartialEq)]
pub struct RestorePlan {
    pub scrnsave: Option<String>,
    pub active: Option<String>,
    pub timeout: Option<String>,
    pub secure: Option<String>,
    pub display_off: Option<u32>,
}

/// Puts back what install or Settings changed, unless the user changed it since.
/// `is_us`: Windows' screensaver is the file being removed, however the path is
/// written. `display_off`: the time in the recorded power plan, None when that is gone.
pub fn plan_restore(state: Option<&State>, now: &Now, is_us: bool, display_off: Option<u32>) -> RestorePlan {
    let Some(s) = state else {
        // Nothing known to go back to: do not leave Windows pointing at a deleted file.
        return if is_us { RestorePlan { scrnsave: Some(String::new()), active: Some("0".into()), ..Default::default() } } else { RestorePlan::default() };
    };
    let back = |now: &str, prev: &str, ours: &str| (!ours.is_empty() && now == ours).then(|| prev.to_string());
    let scrnsave = if is_us { Some(s.prev.scrnsave.clone()) } else { back(&now.scrnsave, &s.prev.scrnsave, &s.ours.scrnsave) };
    RestorePlan {
        active: scrnsave.as_ref().filter(|_| !s.prev.active.is_empty()).map(|_| s.prev.active.clone()),
        scrnsave,
        timeout: back(&now.timeout, &s.prev.timeout, &s.ours.timeout),
        secure: back(&now.secure, &s.prev.secure, &s.ours.secure),
        display_off: s.ours.display_off_ac.filter(|ours| display_off == Some(*ours)).map(|_| s.prev.display_off_ac),
    }
}

/// Where Windows' app list keeps the entry of asciiglow-setup.exe (AppId in the .iss).
#[cfg(windows)]
const APP_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\asciiglow_is1";

/// The folder asciiglow-setup.exe installed to, None without such an install.
#[cfg(windows)]
pub fn install_location() -> Option<std::path::PathBuf> {
    super::reg::get(APP_KEY, "InstallLocation").ok().flatten().filter(|s| !s.is_empty()).map(Into::into)
}

/// After an in-app update: show the new version in Windows' app list.
#[cfg(windows)]
pub fn set_listed_version(version: &str) -> Result<(), String> {
    super::reg::set(APP_KEY, "DisplayVersion", version)
}

/// Shows the folder window in front of setup and writes the folder picked to the result
/// file. Exit code 0 = picked, 2 = cancelled, 1 = failed.
#[cfg(windows)]
pub fn pick_folder(args: &PickArgs) -> i32 {
    use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

    struct Owner(std::num::NonZeroIsize);
    impl HasWindowHandle for Owner {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // SAFETY: setup's window stays open while it waits for this process.
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(self.0))) })
        }
    }
    impl HasDisplayHandle for Owner {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::windows())
        }
    }

    // SAFETY: a plain value; without this the window is blurry on a scaled screen.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut dialog = rfd::FileDialog::new().set_title("Where should ASCII Glow be installed?").set_directory(&args.start);
    if let Some(owner) = std::num::NonZeroIsize::new(args.owner) {
        dialog = dialog.set_parent(&Owner(owner));
    }
    let Some(dir) = dialog.pick_folder() else { return 2 };
    // With a BOM, so Inno Setup reads it as UTF-8.
    match std::fs::write(&args.result, format!("\u{feff}{}", dir.display())) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("setup: could not write the folder: {e}");
            1
        }
    }
}

#[cfg(windows)]
pub use apply::run_job;

#[cfg(windows)]
mod apply {
    use super::*;
    use crate::win::power::{parse_ac_index, parse_scheme_guid, parse_state, run};
    use crate::win::reg;
    use std::path::{Path, PathBuf};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const KEY: &str = r"Control Panel\Desktop";

    /// Runs the job and returns the exit code setup reads.
    pub fn run_job(job: Job) -> i32 {
        let result = match job {
            Job::Apply => install(),
            Job::Restore => restore().map(|()| false),
        };
        match result {
            Ok(true) => RAISED,
            Ok(false) => 0,
            Err(e) => {
                eprintln!("setup: {e}");
                1
            }
        }
    }

    fn state_path() -> PathBuf {
        crate::config::cache_dir().join("install-state.json")
    }

    fn our_scr() -> Result<PathBuf, String> {
        Ok(std::env::current_exe().map_err(|e| e.to_string())?.with_extension("scr"))
    }

    fn now() -> Result<Now, String> {
        let get = |name| reg::get(KEY, name).map(Option::unwrap_or_default);
        Ok(Now {
            scrnsave: get("SCRNSAVE.EXE")?,
            active: get("ScreenSaveActive")?,
            timeout: get("ScreenSaveTimeOut")?,
            secure: get("ScreenSaverIsSecure")?,
        })
    }

    /// Tells the running session; the registry alone is only read at sign-in.
    fn tell_session(action: u32, value: u32) {
        // SAFETY: plain value actions; no pointer is read or written.
        unsafe { SystemParametersInfoW(action, value, std::ptr::null_mut(), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) };
    }

    fn display_off(scheme: &str) -> Result<u32, String> {
        parse_ac_index(&run("powercfg", &["/query", scheme, "SUB_VIDEO", "VIDEOIDLE"])?).ok_or("could not read the display-off time".into())
    }

    fn set_display_off(scheme: &str, secs: u32) -> Result<(), String> {
        run("powercfg", &["/setacvalueindex", scheme, "SUB_VIDEO", "VIDEOIDLE", &secs.to_string()])?;
        run("powercfg", &["/setactive", "SCHEME_CURRENT"]).map(|_| ())
    }

    /// The 8.3 path, as Windows' own screensaver dialog writes it.
    fn short_path(p: &Path) -> String {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        let mut buf = [0u16; 1024];
        // SAFETY: both buffers outlive the call and the length matches.
        let n = unsafe { windows_sys::Win32::Storage::FileSystem::GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() { p.display().to_string() } else { String::from_utf16_lossy(&buf[..n]) }
    }

    fn same_file(a: &Path, b: &Path) -> bool {
        matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
    }

    /// The path may be a short one (ASCIIG~1.SCR), so look at the real name.
    fn is_asciiglow(scr: &Path) -> bool {
        scr.canonicalize().is_ok_and(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("asciiglow.scr")))
    }

    /// Makes ASCII Glow the screensaver. Ok(true) = the display-off time was raised.
    fn install() -> Result<bool, String> {
        let active = parse_scheme_guid(&run("powercfg", &["/getactivescheme"])?).ok_or("could not find the active power plan")?;
        let saved = std::fs::read_to_string(state_path()).ok().and_then(|t| parse_state(&t));
        let plan_exists = saved.as_ref().is_none_or(|s| display_off(&s.scheme).is_ok());
        let mut now = now()?;
        // Already ours without a record, here or in the folder setup moves it from:
        // going back to it would point at a deleted file.
        if is_asciiglow(Path::new(&now.scrnsave)) {
            now.scrnsave.clear();
        }
        let plan = plan_install(saved, &now, &active, display_off(&active)?, plan_exists, &short_path(&our_scr()?));

        std::fs::create_dir_all(crate::config::cache_dir()).map_err(|e| e.to_string())?;
        std::fs::write(state_path(), serde_json::to_string_pretty(&plan.state).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;

        reg::set(KEY, "SCRNSAVE.EXE", &plan.state.ours.scrnsave)?;
        reg::set(KEY, "ScreenSaveActive", "1")?;
        if let Some(secs) = plan.timeout {
            reg::set(KEY, "ScreenSaveTimeOut", &secs.to_string())?;
            tell_session(SPI_SETSCREENSAVETIMEOUT, secs);
        }
        tell_session(SPI_SETSCREENSAVEACTIVE, 1);
        if let Some(secs) = plan.raise_to {
            set_display_off(&active, secs)?;
        }
        Ok(plan.raise_to.is_some())
    }

    /// One failed value does not stop the others. The record is only deleted when all worked.
    fn restore() -> Result<(), String> {
        let state = std::fs::read_to_string(state_path()).ok().and_then(|t| parse_state(&t));
        let now = now()?;
        let is_us = !now.scrnsave.is_empty() && same_file(Path::new(&now.scrnsave), &our_scr()?);
        let off = state.as_ref().and_then(|s| display_off(&s.scheme).ok());
        let plan = plan_restore(state.as_ref(), &now, is_us, off);
        let mut errors = Vec::new();
        // Windows writes a value itself when told, so an unset one is deleted last.
        for (name, value, action) in [
            ("ScreenSaveTimeOut", &plan.timeout, Some(SPI_SETSCREENSAVETIMEOUT)),
            ("ScreenSaverIsSecure", &plan.secure, Some(SPI_SETSCREENSAVESECURE)),
            ("ScreenSaveActive", &plan.active, Some(SPI_SETSCREENSAVEACTIVE)),
            ("SCRNSAVE.EXE", &plan.scrnsave, None),
        ] {
            let Some(value) = value else { continue };
            if let Some(action) = action {
                tell_session(action, value.parse().unwrap_or(0));
            }
            let done = if value.is_empty() { reg::delete(KEY, name) } else { reg::set(KEY, name, value) };
            errors.extend(done.err());
        }
        if let (Some(s), Some(secs)) = (&state, plan.display_off) {
            errors.extend(set_display_off(&s.scheme, secs).err());
        }
        if !errors.is_empty() {
            return Err(errors.join("; "));
        }
        match std::fs::remove_file(state_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
    const OTHER: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
    const SCR: &str = r"C:\A\ASCIIG~1.SCR";

    fn now(scrnsave: &str, active: &str, timeout: &str, secure: &str) -> Now {
        Now { scrnsave: scrnsave.into(), active: active.into(), timeout: timeout.into(), secure: secure.into() }
    }

    /// Windows as it is after the plan was carried out.
    fn applied(before: &Now, p: &InstallPlan) -> Now {
        Now {
            scrnsave: p.state.ours.scrnsave.clone(),
            active: "1".into(),
            timeout: p.timeout.map_or(before.timeout.clone(), |t| t.to_string()),
            secure: before.secure.clone(),
        }
    }

    #[test]
    fn args() {
        let a = |s: &str| parse_args(&[s.to_string()]);
        assert_eq!(a("--setup-apply"), Some(Job::Apply));
        assert_eq!(a("--setup-restore"), Some(Job::Restore));
        assert_eq!(a("/c"), None);
        assert_eq!(parse_args(&[]), None);
    }

    #[test]
    fn pick_args() {
        let a = |s: &[&str]| parse_pick_args(&s.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let want = PickArgs { owner: 1234, result: r"C:\T\folder.txt".into(), start: r"C:\Åsa appar".into() };
        assert_eq!(a(&["--setup-pick-folder", "1234", r"C:\T\folder.txt", r"C:\Åsa appar"]), Some(want));
        assert_eq!(a(&["--setup-pick-folder", "1", "r", "/apps/."]).unwrap().start.as_os_str(), "/apps");
        assert_eq!(a(&["--setup-pick-folder", "x", "a", "b"]), None);
        assert_eq!(a(&["--setup-pick-folder", "1234"]), None);
        assert_eq!(a(&["/c"]), None);
    }

    #[test]
    fn install_keeps_a_wait_time_that_is_set() {
        let p = plan_install(None, &now("", "1", "600", "1"), PLAN, 3600, true, SCR);
        assert_eq!((p.timeout, p.raise_to), (None, None));
        assert_eq!(p.state.ours, Ours { scrnsave: SCR.into(), timeout: "".into(), display_off_ac: None, secure: "1".into() });
    }

    #[test]
    fn install_sets_a_missing_wait_and_raises_an_early_display_off() {
        let p = plan_install(None, &now("", "", "", ""), PLAN, 300, true, SCR);
        assert_eq!((p.timeout, p.raise_to), (Some(300), Some(2100)));
        assert_eq!(p.state.ours.display_off_ac, Some(2100));
        // 0 = the display never turns off.
        assert_eq!(plan_install(None, &now("", "", "", ""), PLAN, 0, true, SCR).raise_to, None);
    }

    #[test]
    fn install_then_restore_gives_the_old_values_back() {
        for before in [now("", "", "", ""), now(r"C:\Windows\system32\Mystify.scr", "1", "900", "1"), now("", "0", "0", "0")] {
            let p = plan_install(None, &before, PLAN, 300, true, SCR);
            let r = plan_restore(Some(&p.state), &applied(&before, &p), true, p.raise_to.or(Some(300)));
            assert_eq!(r.scrnsave, Some(before.scrnsave.clone()));
            assert_eq!(r.timeout, p.timeout.map(|_| before.timeout.clone()));
            assert_eq!(r.display_off, p.raise_to.map(|_| 300));
            assert_eq!(r.active, (!before.active.is_empty()).then(|| before.active.clone()));
        }
    }

    #[test]
    fn installing_again_keeps_the_first_values() {
        let before = now("old.scr", "1", "", "");
        let first = plan_install(None, &before, PLAN, 300, true, SCR);
        let again = plan_install(Some(first.state.clone()), &applied(&before, &first), PLAN, 2100, true, r"D:\B\ASCIIG~1.SCR");
        assert_eq!(again.state.prev, first.state.prev);
        assert_eq!(again.state.ours.timeout, "300");
        assert_eq!(again.state.ours.display_off_ac, Some(2100));
        assert_eq!(again.state.ours.scrnsave, r"D:\B\ASCIIG~1.SCR");
    }

    #[test]
    fn install_over_a_deleted_power_plan_starts_over_on_the_active_one() {
        let mut old = plan_install(None, &now("", "", "300", ""), OTHER, 60, true, SCR).state;
        old.prev.display_off_ac = 60;
        let p = plan_install(Some(old), &now(SCR, "1", "300", ""), PLAN, 1200, false, SCR);
        assert_eq!((p.state.scheme.as_str(), p.state.prev.display_off_ac, p.state.ours.display_off_ac), (PLAN, 1200, None));
    }

    #[test]
    fn install_leaves_another_power_plan_alone() {
        let old = plan_install(None, &now("", "", "300", ""), OTHER, 1200, true, SCR).state;
        assert_eq!(plan_install(Some(old), &now(SCR, "1", "300", ""), PLAN, 60, true, SCR).raise_to, None);
    }

    #[test]
    fn a_record_from_before_the_lock_question_learns_the_lock() {
        let mut old = plan_install(None, &now("", "", "300", ""), PLAN, 1200, true, SCR).state;
        old.ours.secure.clear();
        let p = plan_install(Some(old), &now(SCR, "1", "300", "1"), PLAN, 1200, true, SCR);
        assert_eq!((p.state.prev.secure.as_str(), p.state.ours.secure.as_str()), ("1", "1"));
    }

    #[test]
    fn restore_leaves_what_the_user_changed() {
        let p = plan_install(None, &now("old.scr", "1", "", ""), PLAN, 300, true, SCR);
        let r = plan_restore(Some(&p.state), &now("Mystify.scr", "1", "120", "1"), false, Some(60));
        assert_eq!(r, RestorePlan::default());
    }

    #[test]
    fn restore_knows_our_file_by_another_path() {
        let p = plan_install(None, &now("old.scr", "1", "600", ""), PLAN, 3600, true, SCR);
        let r = plan_restore(Some(&p.state), &now(r"C:\A\asciiglow.scr", "1", "600", ""), true, Some(3600));
        assert_eq!(r.scrnsave.as_deref(), Some("old.scr"));
    }

    #[test]
    fn restore_without_a_record_only_removes_our_file() {
        let r = plan_restore(None, &now(SCR, "1", "600", "1"), true, None);
        assert_eq!(r, RestorePlan { scrnsave: Some("".into()), active: Some("0".into()), ..Default::default() });
        assert_eq!(plan_restore(None, &now("Mystify.scr", "1", "600", "1"), false, None), RestorePlan::default());
    }
}
