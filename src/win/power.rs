//! Windows display-off: keep the power plan's "turn off display" time in
//! step with the screensaver, but only while it still holds the value the
//! installer (or a previous Save) set.

use serde::{Deserialize, Serialize};

/// install-state.json, written by setup (`setup.rs`) or install.ps1 and read on uninstall.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct State {
    pub version: u32,
    /// Power scheme GUID whose display-off time was changed.
    pub scheme: String,
    pub prev: Prev,
    pub ours: Ours,
}

/// Values from before the install, restored on uninstall.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Prev {
    pub scrnsave: String,
    pub active: String,
    pub timeout: String,
    pub display_off_ac: u32,
    /// ScreenSaverIsSecure (lock on close); "" = not set. Kept through Save.
    #[serde(default)]
    pub secure: String,
}

/// Values the installer (or the last Save) set.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Ours {
    pub scrnsave: String,
    pub timeout: String,
    /// None when display-off was left as it was at install: not ours to sync.
    pub display_off_ac: Option<u32>,
    #[serde(default)]
    pub secure: String,
}

/// install-state.json text; Windows PowerShell may start it with a BOM.
pub fn parse_state(text: &str) -> Option<State> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

#[derive(Debug, PartialEq)]
pub enum Sync {
    /// Set display-off to this many seconds.
    Write(u32),
    /// Someone changed display-off since we set it: leave it.
    LeaveChanged,
    /// No install record: nothing of ours to keep in step.
    NotInstalled,
}

/// AC display-off seconds from `powercfg /query <scheme> SUB_VIDEO VIDEOIDLE`.
/// Labels are translated, so without the English label the AC value is the
/// second to last hex value (AC comes before DC).
pub fn parse_ac_index(powercfg_query: &str) -> Option<u32> {
    let hex = |line: &str| {
        let v = line.trim().rsplit(' ').next()?;
        u32::from_str_radix(v.strip_prefix("0x")?, 16).ok()
    };
    if let Some(line) = powercfg_query.lines().find(|l| l.contains("Current AC Power Setting Index")) {
        return hex(line);
    }
    let values: Vec<u32> = powercfg_query.lines().filter_map(hex).collect();
    (values.len() >= 2).then(|| values[values.len() - 2])
}

/// The data of value `name` in `reg query` output.
pub fn parse_reg_value(reg_query: &str, name: &str) -> Option<String> {
    reg_query.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix(name)?;
        let rest = rest.trim_start().strip_prefix("REG_")?;
        let (_kind, data) = rest.split_once(char::is_whitespace)?;
        Some(data.trim().to_string())
    })
}

/// The first power scheme GUID in `powercfg /getactivescheme` output.
pub fn parse_scheme_guid(text: &str) -> Option<String> {
    text.split(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
        .find(|w| w.len() == 36 && w.split('-').map(str::len).eq([8, 4, 4, 4, 12]))
        .map(str::to_ascii_lowercase)
}

/// `active_scheme`: the power plan in use now. A different plan than the one
/// install changed is the user's choice: left alone.
pub fn decide_sync(state: Option<&State>, active_scheme: &str, current_ac: u32, target_secs: u32) -> Sync {
    match state {
        None => Sync::NotInstalled,
        Some(s) if s.ours.display_off_ac.is_none() => Sync::NotInstalled,
        Some(s) if !s.scheme.eq_ignore_ascii_case(active_scheme) => Sync::LeaveChanged,
        Some(s) if s.ours.display_off_ac != Some(current_ac) => Sync::LeaveChanged,
        Some(_) => Sync::Write(target_secs),
    }
}

/// The key that holds Windows' own screensaver settings.
const DESKTOP_KEY: &str = r"HKCU\Control Panel\Desktop";

/// Windows' screensaver wait time and lock, as Settings shows them.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SaverValues {
    pub minutes: Option<f32>,
    pub lock: Option<bool>,
}

/// Values to write on Save (registry data, None = already as wanted).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SaverWrite {
    pub timeout: Option<String>,
    pub secure: Option<String>,
}

/// Wait time and lock from `reg query "HKCU\Control Panel\Desktop"` output.
/// A missing wait, or a wait of 0 (never), leaves that setting as it is. A
/// missing lock is off, as Windows treats it.
pub fn parse_saver_values(reg_query: &str) -> SaverValues {
    let minutes = parse_reg_value(reg_query, "ScreenSaveTimeOut")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&secs| secs > 0)
        .map(|secs| secs as f32 / 60.0);
    let lock = match parse_reg_value(reg_query, "ScreenSaverIsSecure").as_deref() {
        None => Some(false),
        Some("1") => Some(true),
        Some("0") => Some(false),
        Some(_) => None,
    };
    SaverValues { minutes, lock }
}

/// Show Windows' own values in Settings, so a change made in Windows' dialog shows up.
pub fn apply_saver_values(cfg: &mut crate::config::Config, v: SaverValues) {
    if let Some(m) = v.minutes {
        cfg.idle_minutes = m;
    }
    if let Some(lock) = v.lock {
        cfg.lock_on_close = lock;
    }
}

/// What Save writes, given the registry's current data: only values that
/// differ, so a value the user set in Windows' own dialog is not claimed as
/// ours. A missing lock already means off, so off is not written over it.
pub fn plan_saver_write(cfg: &crate::config::Config, timeout: Option<&str>, secure: Option<&str>) -> SaverWrite {
    let secs = ((cfg.idle_minutes * 60.0).round() as u32).max(1).to_string();
    let lock = if cfg.lock_on_close { "1" } else { "0" }.to_string();
    let secure_now = secure.unwrap_or("0");
    SaverWrite {
        timeout: (timeout != Some(secs.as_str())).then_some(secs),
        secure: (secure_now != lock.as_str()).then_some(lock),
    }
}

/// `reg` arguments that set a REG_SZ value under the Desktop key.
pub fn reg_add_args(name: &str, data: &str) -> Vec<String> {
    ["add", DESKTOP_KEY, "/v", name, "/t", "REG_SZ", "/d", data, "/f"].map(String::from).to_vec()
}

/// Record written values as ours, so uninstall.ps1 (which only restores a value
/// still equal to ours) puts the user's old values back. The lock is only
/// recorded when install recorded it (ours.secure set), as only then is the
/// old value known.
pub fn record_ours(state: &mut State, w: &SaverWrite) {
    if let Some(t) = &w.timeout {
        state.ours.timeout = t.clone();
    }
    if let Some(sec) = &w.secure
        && !state.ours.secure.is_empty()
    {
        state.ours.secure = sec.clone();
    }
}

/// Windows' current wait time and lock, for Settings to show on open.
#[cfg(windows)]
pub fn read_saver_values() -> SaverValues {
    match run("reg", &["query", DESKTOP_KEY]) {
        Ok(out) => parse_saver_values(&out),
        Err(e) => {
            eprintln!("settings: could not read Windows' screensaver settings: {e}");
            SaverValues::default()
        }
    }
}

/// Write the wait time and lock to the registry and tell the running session,
/// like install.ps1 does. Returns what was written, and the error that
/// stopped it, if any (a value written before the error is still returned).
#[cfg(windows)]
fn write_saver_values(cfg: &crate::config::Config) -> (SaverWrite, Option<String>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETSCREENSAVESECURE, SPI_SETSCREENSAVETIMEOUT,
    };
    let mut done = SaverWrite::default();
    // Unknown current values: write nothing rather than overwrite them blind.
    let now = match run("reg", &["query", DESKTOP_KEY]) {
        Ok(out) => out,
        Err(e) => return (done, Some(e)),
    };
    let timeout = parse_reg_value(&now, "ScreenSaveTimeOut");
    let secure = parse_reg_value(&now, "ScreenSaverIsSecure");
    let w = plan_saver_write(cfg, timeout.as_deref(), secure.as_deref());
    for (i, (name, data, action)) in [
        ("ScreenSaveTimeOut", &w.timeout, SPI_SETSCREENSAVETIMEOUT),
        ("ScreenSaverIsSecure", &w.secure, SPI_SETSCREENSAVESECURE),
    ]
    .into_iter()
    .enumerate()
    {
        let Some(data) = data else { continue };
        let args = reg_add_args(name, data);
        if let Err(e) = run("reg", &args.iter().map(String::as_str).collect::<Vec<_>>()) {
            return (done, Some(e));
        }
        if i == 0 {
            done.timeout = Some(data.clone());
        } else {
            done.secure = Some(data.clone());
        }
        let value: u32 = data.parse().unwrap_or(0);
        // SAFETY: plain value actions; no pointer is read or written.
        unsafe { SystemParametersInfoW(action, value, std::ptr::null_mut(), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) };
    }
    (done, None)
}

/// Save on Windows: write the wait time and lock into Windows' screensaver
/// settings, and set display-off to wait + "Blank after" if it is still ours.
/// Returns the note for the settings window.
#[cfg(windows)]
pub fn sync_on_save(cfg: &crate::config::Config) -> String {
    let path = crate::config::cache_dir().join("install-state.json");
    let mut state = std::fs::read_to_string(&path).ok().and_then(|t| parse_state(&t));
    let before = state.clone();
    let (written, saver_err) = write_saver_values(cfg);
    if let Some(s) = state.as_mut() {
        record_ours(s, &written);
    }
    let mut note = match state.as_mut() {
        None => "Saved.".to_string(),
        Some(s) => match try_sync(cfg, s) {
            Ok(None) => "Saved. Display-off (or the power plan) was changed outside ASCII Glow, left as it is.".into(),
            Ok(Some(secs)) => format!("Saved. Display-off set to {} min.", secs / 60),
            Err(e) => format!("Saved, but display-off could not be updated: {e}"),
        },
    };
    if let Some(s) = state.as_ref().filter(|s| Some(*s) != before.as_ref()) {
        let written = serde_json::to_string_pretty(s).map_err(|e| e.to_string()).and_then(|t| std::fs::write(&path, t).map_err(|e| e.to_string()));
        if let Err(e) = written {
            note.push_str(&format!(" {} could not be updated: {e}", path.display()));
        }
    }
    if let Some(e) = saver_err {
        note.push_str(&format!(" Windows' screensaver wait time and lock could not be set: {e}"));
    }
    note
}

/// Some(seconds) when written, None when left alone.
#[cfg(windows)]
fn try_sync(cfg: &crate::config::Config, state: &mut State) -> Result<Option<u32>, String> {
    let reg = run("reg", &["query", r"HKCU\Control Panel\Desktop", "/v", "ScreenSaveTimeOut"])?;
    let wait: u32 = parse_reg_value(&reg, "ScreenSaveTimeOut")
        .and_then(|v| v.parse().ok())
        .ok_or("no screensaver wait time in the registry")?;
    let target = wait + (cfg.saver_minutes * 60.0).round() as u32;
    let active = parse_scheme_guid(&run("powercfg", &["/getactivescheme"])?).ok_or("could not find the active power plan")?;
    // Only query the saved plan while it is the one in use (it may be deleted).
    let current = if state.scheme.eq_ignore_ascii_case(&active) {
        let query = run("powercfg", &["/query", &state.scheme, "SUB_VIDEO", "VIDEOIDLE"])?;
        parse_ac_index(&query).ok_or("could not read the display-off time")?
    } else {
        0
    };
    match decide_sync(Some(state), &active, current, target) {
        Sync::Write(secs) => {
            run("powercfg", &["/setacvalueindex", &state.scheme, "SUB_VIDEO", "VIDEOIDLE", &secs.to_string()])?;
            // Re-apply the active scheme so a change to it takes effect now.
            run("powercfg", &["/setactive", "SCHEME_CURRENT"])?;
            state.ours.display_off_ac = Some(secs);
            Ok(Some(secs))
        }
        _ => Ok(None),
    }
}

/// Run a console tool without flashing a console window; its stdout.
#[cfg(windows)]
pub(super) fn run(program: &str, args: &[&str]) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{program} {} failed: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";

    const QUERY: &str = "Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced)
  Subgroup GUID: 7516b95f-f776-4464-8c53-06167f40cc99  (Display)
    Power Setting GUID: 3c0bc021-c8a8-4e07-a973-6b14cbcb2b7e  (Turn off display after)
      Minimum Possible Setting: 0x00000000
      Maximum Possible Setting: 0xffffffff
      Possible Settings increment: 0x00000001
      Possible Settings units: Seconds
    Current AC Power Setting Index: 0x00000834
    Current DC Power Setting Index: 0x00000258
";

    fn state(ours_ac: u32) -> State {
        State {
            version: 1,
            scheme: "381b4222-f694-41f0-9685-ff5bb260df2e".into(),
            prev: Prev { scrnsave: String::new(), active: "1".into(), timeout: "600".into(), display_off_ac: 600, secure: String::new() },
            ours: Ours { scrnsave: r"C:\x\asciiglow.scr".into(), timeout: "300".into(), display_off_ac: Some(ours_ac), secure: String::new() },
        }
    }

    #[test]
    fn parses_powercfg_ac() {
        assert_eq!(parse_ac_index(QUERY), Some(0x834));
    }

    #[test]
    fn parses_powercfg_ac_in_another_language() {
        // Labels are translated; the AC line is the second to last value.
        let sv = QUERY
            .replace("Current AC Power Setting Index", "Aktuellt index for natstrom")
            .replace("Current DC Power Setting Index", "Aktuellt index for batteri");
        assert_eq!(parse_ac_index(&sv), Some(0x834));
        assert_eq!(parse_ac_index("nothing here"), None);
    }

    #[test]
    fn parses_reg_sz() {
        let out = "\r\nHKEY_CURRENT_USER\\Control Panel\\Desktop\r\n    ScreenSaveTimeOut    REG_SZ    300\r\n\r\n";
        assert_eq!(parse_reg_value(out, "ScreenSaveTimeOut").as_deref(), Some("300"));
        assert_eq!(parse_reg_value(out, "SCRNSAVE.EXE"), None);
        let path = "    SCRNSAVE.EXE    REG_SZ    C:\\Program Files\\x y\\a.scr\r\n";
        assert_eq!(parse_reg_value(path, "SCRNSAVE.EXE").as_deref(), Some("C:\\Program Files\\x y\\a.scr"));
    }

    #[test]
    fn no_state_not_installed() {
        assert_eq!(decide_sync(None, G, 2100, 3900), Sync::NotInstalled);
    }

    #[test]
    fn changed_by_user_left_alone() {
        assert_eq!(decide_sync(Some(&state(2100)), G, 900, 3900), Sync::LeaveChanged);
    }

    #[test]
    fn ours_gets_written() {
        assert_eq!(decide_sync(Some(&state(2100)), G, 2100, 3900), Sync::Write(3900));
    }

    #[test]
    fn state_round_trips_as_json() {
        let json = r#"{"version":1,"scheme":"g","prev":{"scrnsave":"","active":"1","timeout":"600","display_off_ac":600},"ours":{"scrnsave":"C:\\a.scr","timeout":"300","display_off_ac":2100}}"#;
        let s: State = serde_json::from_str(json).unwrap();
        assert_eq!(s.ours.display_off_ac, Some(2100));
        let back: State = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn display_off_left_at_install_is_not_synced() {
        let mut s = state(2100);
        s.ours.display_off_ac = None;
        assert_eq!(decide_sync(Some(&s), G, 2100, 3900), Sync::NotInstalled);
    }

    #[test]
    fn state_with_bom_and_null_display_off_parses() {
        let json = "\u{feff}{\"version\":1,\"scheme\":\"g\",\"prev\":{\"scrnsave\":\"\",\"active\":\"\",\"timeout\":\"\",\"display_off_ac\":600},\"ours\":{\"scrnsave\":\"a\",\"timeout\":\"300\",\"display_off_ac\":null}}";
        let s = parse_state(json).expect("parses");
        assert_eq!(s.ours.display_off_ac, None);
        assert!(parse_state("not json").is_none());
    }

    #[test]
    fn other_active_plan_is_left_alone() {
        let other = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
        assert_eq!(decide_sync(Some(&state(2100)), other, 2100, 3900), Sync::LeaveChanged);
        assert_eq!(decide_sync(Some(&state(2100)), &G.to_uppercase(), 2100, 3900), Sync::Write(3900));
    }

    #[test]
    fn parses_active_scheme_guid() {
        let out = "Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced)\r\n";
        assert_eq!(parse_scheme_guid(out).as_deref(), Some(G));
        assert_eq!(parse_scheme_guid("Energischema-GUID: (none)"), None);
    }

    const DESKTOP: &str = "\r\nHKEY_CURRENT_USER\\Control Panel\\Desktop\r\n    ScreenSaveActive    REG_SZ    1\r\n    ScreenSaverIsSecure    REG_SZ    0\r\n    ScreenSaveTimeOut    REG_SZ    600\r\n\r\n";

    #[test]
    fn reads_wait_and_lock_from_the_registry() {
        assert_eq!(parse_saver_values(DESKTOP), SaverValues { minutes: Some(10.0), lock: Some(false) });
        let on = DESKTOP.replace("IsSecure    REG_SZ    0", "IsSecure    REG_SZ    1").replace("600", "90");
        assert_eq!(parse_saver_values(&on), SaverValues { minutes: Some(1.5), lock: Some(true) });
        // Missing or unusable values leave the setting as it is.
        assert_eq!(parse_saver_values("nothing"), SaverValues { minutes: None, lock: Some(false) });
        let zero = DESKTOP.replace("600", "0");
        assert_eq!(parse_saver_values(&zero).minutes, None);
    }

    #[test]
    fn registry_values_go_into_the_settings() {
        let mut c = crate::config::Config { idle_minutes: 5.0, lock_on_close: true, ..Default::default() };
        apply_saver_values(&mut c, SaverValues { minutes: Some(10.0), lock: Some(false) });
        assert_eq!((c.idle_minutes, c.lock_on_close), (10.0, false));
        apply_saver_values(&mut c, SaverValues { minutes: None, lock: None });
        assert_eq!((c.idle_minutes, c.lock_on_close), (10.0, false));
    }

    #[test]
    fn save_writes_only_what_changed() {
        let mut c = crate::config::Config { idle_minutes: 7.0, lock_on_close: true, ..Default::default() };
        // Registry has 10 min, lock off: both written.
        let w = plan_saver_write(&c, Some("600"), Some("0"));
        assert_eq!(w, SaverWrite { timeout: Some("420".into()), secure: Some("1".into()) });
        // Same values already there: nothing written, so a value the user set
        // in Windows' own dialog is not claimed as ours.
        assert_eq!(plan_saver_write(&c, Some("420"), Some("1")), SaverWrite::default());
        // A missing wait is written; a missing lock already means off.
        c.lock_on_close = false;
        assert_eq!(plan_saver_write(&c, None, None), SaverWrite { timeout: Some("420".into()), secure: None });
        c.lock_on_close = true;
        assert_eq!(plan_saver_write(&c, Some("420"), None).secure.as_deref(), Some("1"));
        // A wait under a minute set in Windows is kept as it is.
        c.idle_minutes = 0.5;
        assert_eq!(plan_saver_write(&c, Some("30"), Some("1")), SaverWrite::default());
    }

    #[test]
    fn missing_lock_reads_as_off() {
        let v = parse_saver_values("    ScreenSaveTimeOut    REG_SZ    300\r\n");
        assert_eq!(v, SaverValues { minutes: Some(5.0), lock: Some(false) });
    }

    #[test]
    fn long_windows_wait_survives_a_save() {
        // Two hours set in Windows' own dialog: Settings shows it, Save leaves it.
        let mut c = crate::config::Config::default();
        apply_saver_values(&mut c, parse_saver_values("    ScreenSaveTimeOut    REG_SZ    7200\r\n    ScreenSaverIsSecure    REG_SZ    0\r\n"));
        assert_eq!(c.idle_minutes, 120.0);
        assert_eq!(plan_saver_write(&c, Some("7200"), Some("0")), SaverWrite::default());
    }

    #[test]
    fn reg_add_writes_a_string_value() {
        assert_eq!(
            reg_add_args("ScreenSaveTimeOut", "420"),
            ["add", r"HKCU\Control Panel\Desktop", "/v", "ScreenSaveTimeOut", "/t", "REG_SZ", "/d", "420", "/f"]
        );
    }

    #[test]
    fn written_values_become_ours_so_uninstall_restores() {
        let mut s = state(2100);
        s.ours.secure = "1".into();
        record_ours(&mut s, &SaverWrite { timeout: Some("420".into()), secure: Some("0".into()) });
        assert_eq!((s.ours.timeout.as_str(), s.ours.secure.as_str()), ("420", "0"));
        // Previous values are untouched: uninstall puts these back.
        assert_eq!((s.prev.timeout.as_str(), s.prev.secure.as_str()), ("600", ""));
        // Nothing written: nothing recorded.
        let before = s.clone();
        record_ours(&mut s, &SaverWrite::default());
        assert_eq!(s, before);
    }

    #[test]
    fn lock_not_recorded_for_installs_that_never_set_it() {
        // An install from before the lock question has ours.secure "" and no
        // saved old value: uninstall leaves the lock alone, and Save keeps it so.
        let mut s = state(2100);
        record_ours(&mut s, &SaverWrite { timeout: None, secure: Some("1".into()) });
        assert_eq!(s.ours.secure, "");
    }

    #[test]
    fn lock_choice_survives_a_save() {
        let json = r#"{"version":1,"scheme":"g","prev":{"scrnsave":"","active":"1","timeout":"","display_off_ac":300,"secure":"0"},"ours":{"scrnsave":"a","timeout":"180","display_off_ac":1980,"secure":"1"}}"#;
        let s = parse_state(json).unwrap();
        let back = serde_json::to_string(&s).unwrap();
        assert!(back.contains(r#""secure":"0""#) && back.contains(r#""secure":"1""#), "{back}");
        // Files written before the lock prompt existed still parse.
        let old = r#"{"version":1,"scheme":"g","prev":{"scrnsave":"","active":"1","timeout":"","display_off_ac":300},"ours":{"scrnsave":"a","timeout":"180","display_off_ac":1980}}"#;
        assert_eq!(parse_state(old).unwrap().ours.secure, "");
    }
}
