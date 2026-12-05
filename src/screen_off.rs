//! The desktop's screen-off time: take it over on install, keep it in step with
//! the screensaver's minutes, and restore the original on uninstall. COSMIC uses
//! its settings file; Omarchy uses the idle block of its shell.json plus its
//! screensaver toggle flag; GNOME uses gsettings (idle-delay). Also warns when GNOME
//! would suspend before the screensaver ends.

use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Changed { from_ms: u64, to_ms: u64 },
    /// Omarchy take-over: its lock (this long) was already enough, but we turned
    /// its own screensaver off.
    ScreensaverOff { lock_ms: u64 },
    /// Omarchy restore that also turned its own screensaver back on; `lock` is
    /// the (from, to) lock change, if the lock moved.
    ScreensaverOn { lock: Option<(u64, u64)> },
    Unchanged(String),
}

/// COSMIC's screen-off setting file.
pub fn cosmic_file() -> PathBuf {
    home().join(".config/cosmic/com.system76.CosmicIdle/v1/screen_off_time")
}

/// Where the original value is kept until uninstall.
pub fn orig_file() -> PathBuf {
    home().join(".local/share/asciiglow/screen_off_time.orig")
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// `Some(300000)` -> Some(Some(300000)), `None` -> Some(None), anything else -> None.
pub fn parse(text: &str) -> Option<Option<u64>> {
    let t = text.trim();
    if t == "None" {
        return Some(None);
    }
    t.strip_prefix("Some(")?.strip_suffix(')')?.trim().parse().ok().map(Some)
}

fn read(file: &Path) -> io::Result<Option<String>> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn write_ms(file: &Path, ms: u64) -> io::Result<()> {
    std::fs::write(file, format!("Some({ms})"))
}

/// Save the original (once) and set screen-off to `ms`.
pub fn take_over(file: &Path, orig: &Path, ms: u64) -> io::Result<Outcome> {
    let Some(text) = read(file)? else {
        return Ok(Outcome::Unchanged(not_cosmic_note(ms)));
    };
    let from_ms = match parse(&text) {
        Some(Some(v)) => v,
        Some(None) => return Ok(Outcome::Unchanged("COSMIC screen-off is set to never; left as it is.".into())),
        None => return Ok(Outcome::Unchanged(format!("COSMIC screen-off has an unknown value ({}); not changed.", text.trim()))),
    };
    if !orig.exists() {
        if let Some(dir) = orig.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(orig, text.trim())?;
    }
    if from_ms == ms {
        return Ok(Outcome::Unchanged(format!("COSMIC screen-off is already {}.", minutes(ms))));
    }
    write_ms(file, ms)?;
    Ok(Outcome::Changed { from_ms, to_ms: ms })
}

/// Put the original back and forget it.
pub fn restore(file: &Path, orig: &Path) -> io::Result<Outcome> {
    let Some(text) = read(orig)? else {
        return Ok(Outcome::Unchanged("No saved COSMIC screen-off value; screen-off left as it is.".into()));
    };
    let from_ms = read(file)?.and_then(|t| parse(&t)).flatten().unwrap_or(0);
    std::fs::write(file, text.trim())?;
    std::fs::remove_file(orig)?;
    match parse(&text) {
        Some(Some(to_ms)) => Ok(Outcome::Changed { from_ms, to_ms }),
        _ => Ok(Outcome::Unchanged(format!("COSMIC screen-off restored to {}.", text.trim()))),
    }
}

/// After install, keep screen-off in step with new minutes. Returns whether it wrote.
/// A screen-off the user set to "never" after install is left alone.
pub fn sync(file: &Path, orig: &Path, ms: u64) -> io::Result<bool> {
    if !orig.exists() {
        return Ok(false);
    }
    match read(file)?.as_deref().map(parse) {
        None | Some(Some(None)) => return Ok(false),
        _ => {}
    }
    write_ms(file, ms)?;
    Ok(true)
}

/// For desktops other than COSMIC, where the screen-off time is not ours to set.
pub fn not_cosmic_note(ms: u64) -> String {
    format!(
        "Set your desktop's screen-off (and auto-lock, if any) to at least {} so it does not cut the screensaver short.",
        minutes(ms)
    )
}

fn minutes(ms: u64) -> String {
    let m = ms as f64 / 60_000.0;
    if m.fract() == 0.0 { format!("{m:.0} min") } else { format!("{m:.1} min") }
}

/// One line for the install or uninstall output.
pub fn describe(o: &Outcome) -> String {
    match o {
        Outcome::Changed { from_ms, to_ms } => format!(
            "COSMIC screen-off changed from {} to {}.",
            minutes(*from_ms),
            minutes(*to_ms)
        ),
        Outcome::Unchanged(why) => why.clone(),
        _ => describe_omarchy(o),
    }
}

// ---- GNOME (gsettings) ----

/// Which desktop's screen-off setting we manage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Backend {
    Cosmic,
    Gnome,
    Omarchy,
    /// Neither: nothing of ours to set.
    Other,
}

/// COSMIC if its file exists (no desktop check), else Omarchy if its shell.json
/// exists, else GNOME in GNOME mode, else neither.
pub fn backend() -> Backend {
    if cosmic_file().exists() {
        Backend::Cosmic
    } else if omarchy_shell_file().exists() {
        Backend::Omarchy
    } else if matches!(crate::wl::desktop_mode(), Ok(crate::wl::Mode::Gnome)) {
        Backend::Gnome
    } else {
        Backend::Other
    }
}

/// Where GNOME's original idle-delay (seconds) is kept until uninstall.
pub fn gnome_orig_file() -> PathBuf {
    home().join(".local/share/asciiglow/gnome-idle-delay.orig")
}

/// `uint32 300` -> Some(300). Anything else -> None.
pub fn parse_idle_delay(out: &str) -> Option<u64> {
    out.trim().strip_prefix("uint32")?.trim().parse().ok()
}

/// Read a gsettings value; the error is a readable reason.
fn gsettings_get(schema: &str, key: &str) -> Result<String, String> {
    let out = std::process::Command::new("gsettings")
        .args(["get", schema, key])
        .output()
        .map_err(|e| format!("gsettings could not run: {e}"))?;
    if !out.status.success() {
        return Err(format!("gsettings get {key} failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn gsettings_set_idle_delay(secs: u64) -> Result<(), String> {
    let out = std::process::Command::new("gsettings")
        .args(["set", IDLE_SCHEMA, IDLE_KEY, &secs.to_string()])
        .output()
        .map_err(|e| format!("gsettings could not run: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("gsettings set failed: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

const IDLE_SCHEMA: &str = "org.gnome.desktop.session";
const IDLE_KEY: &str = "idle-delay";
const POWER_SCHEMA: &str = "org.gnome.settings-daemon.plugins.power";

fn gnome_get_idle() -> Result<String, String> {
    gsettings_get(IDLE_SCHEMA, IDLE_KEY)
}

fn secs_up(ms: u64) -> u64 {
    ms.div_ceil(1000)
}

/// GNOME take over with gsettings behind `get` / `set` (tests pass fakes).
fn gnome_take_over_with(
    orig: &Path,
    ms: u64,
    get: &dyn Fn() -> Result<String, String>,
    set: &dyn Fn(u64) -> Result<(), String>,
) -> io::Result<Outcome> {
    let text = match get() {
        Ok(t) => t,
        Err(e) => return Ok(Outcome::Unchanged(format!("GNOME screen-off could not be read ({e}); left as it is."))),
    };
    let from = match parse_idle_delay(&text) {
        Some(0) => return Ok(Outcome::Unchanged("GNOME screen-off is set to never; left as it is.".into())),
        Some(v) => v,
        None => return Ok(Outcome::Unchanged(format!("GNOME screen-off has an unknown value ({}); not changed.", text.trim()))),
    };
    let to = secs_up(ms);
    let created = !orig.exists();
    if created {
        if let Some(dir) = orig.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(orig, from.to_string())?;
    }
    if from == to {
        return Ok(Outcome::Unchanged(format!("GNOME screen-off is already {}.", minutes(ms))));
    }
    if let Err(e) = set(to) {
        if created {
            let _ = std::fs::remove_file(orig);
        }
        return Ok(Outcome::Unchanged(format!("GNOME screen-off could not be changed ({e}); left as it is.")));
    }
    Ok(Outcome::Changed { from_ms: from * 1000, to_ms: to * 1000 })
}

/// GNOME restore with gsettings behind `get` / `set`.
fn gnome_restore_with(
    orig: &Path,
    get: &dyn Fn() -> Result<String, String>,
    set: &dyn Fn(u64) -> Result<(), String>,
) -> io::Result<Outcome> {
    let Some(text) = read(orig)? else {
        return Ok(Outcome::Unchanged("No saved GNOME screen-off value; screen-off left as it is.".into()));
    };
    let Ok(to) = text.trim().parse::<u64>() else {
        return Ok(Outcome::Unchanged(format!("Saved GNOME screen-off value is unreadable ({}); left as it is.", text.trim())));
    };
    let from = get().ok().and_then(|t| parse_idle_delay(&t)).unwrap_or(0);
    if let Err(e) = set(to) {
        return Ok(Outcome::Unchanged(format!("GNOME screen-off could not be restored ({e}); left as it is.")));
    }
    std::fs::remove_file(orig)?;
    Ok(Outcome::Changed { from_ms: from * 1000, to_ms: to * 1000 })
}

/// GNOME sync with gsettings behind `get` / `set`. Returns whether it wrote.
/// A screen-off the user set to "never" (0) after install, or one that cannot
/// be read, is left alone.
fn gnome_sync_with(
    orig: &Path,
    ms: u64,
    get: &dyn Fn() -> Result<String, String>,
    set: &dyn Fn(u64) -> Result<(), String>,
) -> io::Result<bool> {
    if !orig.exists() {
        return Ok(false);
    }
    match get().ok().and_then(|t| parse_idle_delay(&t)) {
        None | Some(0) => return Ok(false),
        Some(_) => {}
    }
    set(secs_up(ms)).map_err(io::Error::other)?;
    Ok(true)
}

pub fn gnome_take_over(ms: u64) -> io::Result<Outcome> {
    gnome_take_over_with(&gnome_orig_file(), ms, &gnome_get_idle, &gsettings_set_idle_delay)
}

pub fn gnome_restore() -> io::Result<Outcome> {
    gnome_restore_with(&gnome_orig_file(), &gnome_get_idle, &gsettings_set_idle_delay)
}

pub fn gnome_sync(ms: u64) -> io::Result<bool> {
    gnome_sync_with(&gnome_orig_file(), ms, &gnome_get_idle, &gsettings_set_idle_delay)
}

/// True when GNOME's idle-delay is ours to keep in step (taken over, not yet restored).
pub fn gnome_taken_over() -> bool {
    gnome_orig_file().exists()
}

/// The last word of a gsettings number: `900` or `uint32 900`.
fn parse_secs(out: &str) -> Option<u64> {
    out.split_whitespace().last()?.parse().ok()
}

/// Warn when GNOME would suspend before the screensaver ends. `ac` and `battery` are
/// the raw sleep-inactive type text (`'suspend'`, `'nothing'`) and timeout in seconds.
/// The battery setting only matters on a machine that has a battery.
pub fn suspend_warning(ac: (&str, u64), battery: (&str, u64), has_battery: bool, screen_off_ms: u64) -> Option<String> {
    let early = |(kind, secs): (&str, u64)| kind.trim() != "'nothing'" && secs > 0 && secs * 1000 < screen_off_ms;
    let (secs, power) = if early(ac) {
        (ac.1, "mains power")
    } else if has_battery && early(battery) {
        (battery.1, "battery")
    } else {
        return None;
    };
    Some(format!(
        "GNOME suspends after {} min idle (on {power}), before the screensaver ends. \
         Raise it in Settings > Power, or set a shorter screensaver run time.",
        secs.div_ceil(60)
    ))
}

/// Read GNOME's suspend settings and warn if needed. None when fine or unreadable.
pub fn gnome_suspend_warning(screen_off_ms: u64) -> Option<String> {
    let power = |kind: &str, timeout: &str| -> Option<(String, u64)> {
        Some((gsettings_get(POWER_SCHEMA, kind).ok()?, parse_secs(&gsettings_get(POWER_SCHEMA, timeout).ok()?)?))
    };
    let ac = power("sleep-inactive-ac-type", "sleep-inactive-ac-timeout")?;
    let bat = power("sleep-inactive-battery-type", "sleep-inactive-battery-timeout")?;
    suspend_warning((&ac.0, ac.1), (&bat.0, bat.1), has_battery(Path::new("/sys/class/power_supply")), screen_off_ms)
}

/// True when the machine runs on a battery (a laptop), not counting the
/// batteries of mice and other devices (scope "Device").
fn has_battery(power_supply: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(power_supply) else { return false };
    rd.flatten().any(|e| {
        let read = |f: &str| std::fs::read_to_string(e.path().join(f)).unwrap_or_default();
        read("type").trim() == "Battery" && read("scope").trim() != "Device"
    })
}

/// One line for GNOME's install or uninstall output.
pub fn describe_gnome(o: &Outcome) -> String {
    match o {
        Outcome::Changed { from_ms, to_ms } => {
            format!("GNOME screen-off changed from {} to {}.", minutes(*from_ms), minutes(*to_ms))
        }
        Outcome::Unchanged(why) => why.clone(),
        _ => describe_omarchy(o),
    }
}

// ---- Omarchy (shell.json idle block) ----
//
// Omarchy's own shell runs an idle screensaver (default 2.5 min) and lock (5 min),
// both before ASCII Glow starts. We turn its screensaver off with its toggle flag
// and move its lock (idle.lock, seconds) to at least the screen-off time.

type JsonMap = serde_json::Map<String, serde_json::Value>;

/// Omarchy's shell settings; its `idle` block holds the timings.
pub fn omarchy_shell_file() -> PathBuf {
    home().join(".config/omarchy/shell.json")
}

/// Omarchy's flag file: present means its own idle screensaver is off.
pub fn omarchy_toggle_file() -> PathBuf {
    home().join(".local/state/omarchy/toggles/screensaver-off")
}

/// Where the original `idle` block (and whether the toggle existed) is kept until uninstall.
pub fn omarchy_orig_file() -> PathBuf {
    home().join(".local/share/asciiglow/omarchy-idle.orig.json")
}

fn invalid(what: &str, e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{what}: {e}"))
}

/// The top-level object of shell.json. None when the file is missing; an error
/// (the file is not touched) when it is not a JSON object.
fn omarchy_read(shell: &Path) -> io::Result<Option<JsonMap>> {
    let Some(text) = read(shell)? else { return Ok(None) };
    match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(serde_json::Value::Object(m)) => Ok(Some(m)),
        Ok(_) => Err(invalid(&shell.display().to_string(), "not a JSON object")),
        Err(e) => Err(invalid(&shell.display().to_string(), format!("not valid JSON ({e})"))),
    }
}

/// Write `root` next to the real file (through a symlink) and rename it into
/// place, so a crash never leaves a half-written shell.json.
fn omarchy_write(shell: &Path, root: &JsonMap) -> io::Result<()> {
    let target = std::fs::canonicalize(shell).unwrap_or_else(|_| shell.to_path_buf());
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = target.with_file_name(format!(".{name}.asciiglow-tmp"));
    let mut text = serde_json::to_string_pretty(root)?;
    text.push('\n');
    let write = || -> io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        io::Write::write_all(&mut f, text.as_bytes())?;
        f.sync_all()?;
        if let Ok(meta) = std::fs::metadata(&target) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, &target)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn lock_secs(idle: &JsonMap) -> Option<u64> {
    idle.get("lock")?.as_f64().map(|f| f.max(0.0) as u64)
}

enum Raise {
    Raised { from_secs: u64 },
    /// The lock is already at least this long.
    Enough(u64),
    /// `idle` or `lock` has a form we do not know; leave it.
    Odd,
}

/// Raise `idle.lock` to at least `to` seconds (adding `idle` or `lock` if absent).
fn raise_lock(root: &mut JsonMap, to: u64) -> Raise {
    let idle = match root.get_mut("idle") {
        None => {
            root.insert("idle".into(), serde_json::Value::Object(JsonMap::new()));
            root.get_mut("idle").and_then(|v| v.as_object_mut())
        }
        Some(v) => v.as_object_mut(),
    };
    let Some(idle) = idle else { return Raise::Odd };
    let from_secs = match idle.get("lock") {
        None => 0,
        Some(v) if v.is_number() => lock_secs(idle).unwrap_or(0),
        Some(_) => return Raise::Odd,
    };
    if idle.contains_key("lock") && from_secs >= to {
        return Raise::Enough(from_secs);
    }
    idle.insert("lock".into(), serde_json::Value::from(to));
    Raise::Raised { from_secs }
}

fn omarchy_odd_note() -> String {
    "Omarchy's idle settings have a form ASCII Glow does not know; not changed.".into()
}

/// Save the original `idle` block and whether the toggle existed (once), turn
/// Omarchy's own screensaver off and raise its lock to at least `ms`.
fn omarchy_take_over_with(shell: &Path, toggle: &Path, orig: &Path, ms: u64) -> io::Result<Outcome> {
    let Some(mut root) = omarchy_read(shell)? else {
        return Ok(Outcome::Unchanged(not_cosmic_note(ms)));
    };
    let to = secs_up(ms);
    let saved = serde_json::json!({
        "had_idle": root.contains_key("idle"),
        "idle": root.get("idle").cloned().unwrap_or(serde_json::Value::Null),
        "toggle_existed": toggle.exists(),
    });
    let raise = raise_lock(&mut root, to);
    if matches!(raise, Raise::Odd) {
        return Ok(Outcome::Unchanged(omarchy_odd_note()));
    }
    let created = !orig.exists();
    if created {
        if let Some(dir) = orig.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(orig, serde_json::to_string_pretty(&saved)?)?;
    }
    if let Raise::Raised { .. } = raise
        && let Err(e) = omarchy_write(shell, &root)
    {
        if created {
            let _ = std::fs::remove_file(orig);
        }
        return Err(e);
    }
    let toggled = !toggle.exists();
    if toggled {
        if let Some(dir) = toggle.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(toggle, "")?;
    }
    Ok(match raise {
        Raise::Raised { from_secs } => Outcome::Changed { from_ms: from_secs * 1000, to_ms: to * 1000 },
        Raise::Enough(have) if toggled => Outcome::ScreensaverOff { lock_ms: have * 1000 },
        _ => Outcome::Unchanged("Omarchy is already set up for ASCII Glow.".into()),
    })
}

/// Put the saved `idle` block back (or remove it if there was none), remove the
/// toggle if we made it, and forget the saved state. A shell.json that cannot be
/// read is left alone and the saved state kept, so a later restore can retry.
fn omarchy_restore_with(shell: &Path, toggle: &Path, orig: &Path) -> io::Result<Outcome> {
    let Some(text) = read(orig)? else {
        return Ok(Outcome::Unchanged("No saved Omarchy idle settings; left as they are.".into()));
    };
    let Ok(saved) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Ok(Outcome::Unchanged("Saved Omarchy idle settings are unreadable; left as they are.".into()));
    };
    let root = match omarchy_read(shell) {
        Ok(r) => r,
        Err(e) => return Ok(Outcome::Unchanged(format!("Omarchy's shell.json could not be read ({e}); left as it is."))),
    };
    let mut outcome = Outcome::Unchanged("Omarchy idle settings put back as they were.".into());
    if let Some(mut root) = root {
        let from_secs = root.get("idle").and_then(|v| v.as_object()).and_then(lock_secs).unwrap_or(0);
        if saved["had_idle"].as_bool().unwrap_or(false) {
            root.insert("idle".into(), saved["idle"].clone());
        } else {
            root.shift_remove("idle");
        }
        omarchy_write(shell, &root)?;
        let to_secs = saved["idle"].as_object().and_then(lock_secs);
        if let Some(to_secs) = to_secs.filter(|&to| to != from_secs && saved["had_idle"].as_bool().unwrap_or(false)) {
            outcome = Outcome::Changed { from_ms: from_secs * 1000, to_ms: to_secs * 1000 };
        }
    }
    if !saved["toggle_existed"].as_bool().unwrap_or(true) {
        match std::fs::remove_file(toggle) {
            Ok(()) => {
                let lock = match outcome {
                    Outcome::Changed { from_ms, to_ms } => Some((from_ms, to_ms)),
                    _ => None,
                };
                outcome = Outcome::ScreensaverOn { lock };
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            Err(_) => {}
        }
    }
    std::fs::remove_file(orig)?;
    Ok(outcome)
}

/// After install, raise Omarchy's lock when the screensaver's minutes grow. Returns
/// whether it wrote. Never lowers the lock, and only acts once we have taken over.
fn omarchy_sync_with(shell: &Path, orig: &Path, ms: u64) -> io::Result<bool> {
    if !orig.exists() {
        return Ok(false);
    }
    let Some(mut root) = omarchy_read(shell)? else { return Ok(false) };
    if !matches!(raise_lock(&mut root, secs_up(ms)), Raise::Raised { .. }) {
        return Ok(false);
    }
    omarchy_write(shell, &root)?;
    Ok(true)
}

pub fn omarchy_take_over(ms: u64) -> io::Result<Outcome> {
    omarchy_take_over_with(&omarchy_shell_file(), &omarchy_toggle_file(), &omarchy_orig_file(), ms)
}

pub fn omarchy_restore() -> io::Result<Outcome> {
    omarchy_restore_with(&omarchy_shell_file(), &omarchy_toggle_file(), &omarchy_orig_file())
}

pub fn omarchy_sync(ms: u64) -> io::Result<bool> {
    omarchy_sync_with(&omarchy_shell_file(), &omarchy_orig_file(), ms)
}

/// True when we hold a saved Omarchy original (taken over, not yet restored).
pub fn omarchy_taken_over() -> bool {
    omarchy_orig_file().exists()
}

/// One line for Omarchy's install or uninstall output.
pub fn describe_omarchy(o: &Outcome) -> String {
    match o {
        Outcome::Changed { from_ms: 0, to_ms } => format!("Omarchy lock set to {}.", minutes(*to_ms)),
        Outcome::Changed { from_ms, to_ms } => {
            format!("Omarchy lock changed from {} to {}.", minutes(*from_ms), minutes(*to_ms))
        }
        Outcome::ScreensaverOff { lock_ms } => format!(
            "Omarchy's lock is already {}, which is enough; turned off Omarchy's own screensaver.",
            minutes(*lock_ms)
        ),
        Outcome::ScreensaverOn { lock: Some((from_ms, to_ms)) } => format!(
            "Omarchy lock set back from {} to {}. {OMARCHY_SCREENSAVER_ON}",
            minutes(*from_ms),
            minutes(*to_ms)
        ),
        Outcome::ScreensaverOn { lock: None } => {
            format!("Omarchy idle settings put back as they were. {OMARCHY_SCREENSAVER_ON}")
        }
        Outcome::Unchanged(why) => why.clone(),
    }
}

const OMARCHY_SCREENSAVER_ON: &str = "Omarchy's own screensaver is on again.";

/// The notification after first run turned off Omarchy's screensaver but left its lock.
pub const OMARCHY_SCREENSAVER_OFF_NOTE: &str =
    "ASCII Glow turned off Omarchy's own screensaver so it does not cover ASCII Glow. Uninstalling ASCII Glow turns it back on.";

/// The `--check` line on Omarchy: what install will change.
pub fn omarchy_check_note(ms: u64) -> String {
    format!(
        "Omarchy found: ASCII Glow turns off Omarchy's own screensaver and moves Omarchy's lock to at least {}.",
        minutes(ms)
    )
}

/// Settings note under "Blank after" when Omarchy is taken over.
pub const OMARCHY_SETTINGS_NOTE: &str = "ASCII Glow raises Omarchy's lock time when you lengthen the times here, and has turned Omarchy's own screensaver off. It never lowers the lock. Removing ASCII Glow puts both back.";

/// The notification shown after the watcher took over `b` on first run.
pub fn notify_text_for(b: Backend, to_ms: u64) -> String {
    if b == Backend::Omarchy {
        format!(
            "ASCII Glow turned off Omarchy's screensaver and moved its lock to {} so they do not cover ASCII Glow. Change it in ASCII Glow Settings.",
            minutes(to_ms)
        )
    } else {
        notify_text(to_ms)
    }
}

/// What to tell the user after the first-run take-over, if anything.
pub fn first_run_notice(b: Backend, o: &Outcome) -> Option<String> {
    match o {
        Outcome::Changed { to_ms, .. } => Some(notify_text_for(b, *to_ms)),
        Outcome::ScreensaverOff { .. } => Some(OMARCHY_SCREENSAVER_OFF_NOTE.to_string()),
        _ => None,
    }
}

/// `describe` for whichever desktop the outcome came from.
pub fn describe_for(b: Backend, o: &Outcome) -> String {
    match b {
        Backend::Gnome => describe_gnome(o),
        Backend::Omarchy => describe_omarchy(o),
        _ => describe(o),
    }
}

/// Install: take over the screen-off time of the desktop we are on.
pub fn install(ms: u64) -> io::Result<(Backend, Outcome)> {
    let b = backend();
    let o = match b {
        Backend::Gnome => gnome_take_over(ms)?,
        Backend::Omarchy => omarchy_take_over(ms)?,
        _ => take_over(&cosmic_file(), &orig_file(), ms)?,
    };
    Ok((b, o))
}

/// Uninstall: put back whatever we took over (a saved Omarchy or GNOME value needs no desktop check).
pub fn uninstall() -> io::Result<(Backend, Outcome)> {
    if !cosmic_file().exists() {
        if omarchy_taken_over() {
            return Ok((Backend::Omarchy, omarchy_restore()?));
        }
        if gnome_taken_over() {
            return Ok((Backend::Gnome, gnome_restore()?));
        }
        if omarchy_shell_file().exists() {
            return Ok((Backend::Omarchy, omarchy_restore()?));
        }
    }
    Ok((Backend::Cosmic, restore(&cosmic_file(), &orig_file())?))
}

/// Set once the first-run take-over has been done (by `--install-screen-off` or
/// the watcher). Uninstall leaves it, so a user who restored is not taken over again.
pub fn setup_marker() -> PathBuf {
    home().join(".local/share/asciiglow/screen-off-setup-done")
}

pub fn write_marker(marker: &Path) -> io::Result<()> {
    if let Some(dir) = marker.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(marker, "")
}

/// Run `take` unless `marker` exists. The marker is written only when `take`
/// succeeded (any outcome), so a failure is retried at the next start.
pub fn setup_once(
    marker: &Path,
    take: impl FnOnce() -> io::Result<(Backend, Outcome)>,
) -> Option<io::Result<(Backend, Outcome)>> {
    if marker.exists() {
        return None;
    }
    let r = take();
    if r.is_ok()
        && let Err(e) = write_marker(marker)
    {
        eprintln!("screen-off: cannot write {}: {e}", marker.display());
    }
    Some(r)
}

/// True when we hold a saved original for COSMIC, Omarchy or GNOME (taken over, not restored).
pub fn taken_over() -> bool {
    orig_file().exists() || omarchy_taken_over() || gnome_taken_over()
}

/// The notification shown after the watcher changed screen-off on first run.
pub fn notify_text(to_ms: u64) -> String {
    format!(
        "ASCII Glow set screen-off to {} so it does not cut the screensaver short. Change it in ASCII Glow Settings.",
        minutes(to_ms)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn setup(text: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("screen_off_time");
        fs::write(&f, text).unwrap();
        let o = d.path().join("share/orig");
        (d, f, o)
    }

    #[test]
    fn parse_forms() {
        assert_eq!(parse("Some(300000)"), Some(Some(300000)));
        assert_eq!(parse(" None\n"), Some(None));
        assert_eq!(parse("junk"), None);
    }

    #[test]
    fn take_over_saves_and_writes() {
        let (_d, f, o) = setup("Some(300000)");
        let out = take_over(&f, &o, 2_100_000).unwrap();
        assert_eq!(out, Outcome::Changed { from_ms: 300_000, to_ms: 2_100_000 });
        assert_eq!(fs::read_to_string(&f).unwrap(), "Some(2100000)");
        assert_eq!(fs::read_to_string(&o).unwrap(), "Some(300000)");
    }

    #[test]
    fn second_take_over_keeps_original() {
        let (_d, f, o) = setup("Some(300000)");
        take_over(&f, &o, 2_100_000).unwrap();
        take_over(&f, &o, 2_400_000).unwrap();
        assert_eq!(fs::read_to_string(&o).unwrap(), "Some(300000)");
        assert_eq!(fs::read_to_string(&f).unwrap(), "Some(2400000)");
    }

    #[test]
    fn never_left_alone() {
        let (_d, f, o) = setup("None");
        assert!(matches!(take_over(&f, &o, 2_100_000).unwrap(), Outcome::Unchanged(_)));
        assert_eq!(fs::read_to_string(&f).unwrap(), "None");
        assert!(!o.exists());
    }

    #[test]
    fn missing_file_unchanged() {
        let d = tempfile::tempdir().unwrap();
        let out = take_over(&d.path().join("nope"), &d.path().join("o"), 35 * 60_000).unwrap();
        let text = describe(&out);
        assert!(!text.contains("COSMIC"), "{text}");
        assert!(text.contains("at least 35 min"), "{text}");
    }

    #[test]
    fn restore_puts_back() {
        let (_d, f, o) = setup("Some(300000)");
        take_over(&f, &o, 2_100_000).unwrap();
        let out = restore(&f, &o).unwrap();
        assert_eq!(out, Outcome::Changed { from_ms: 2_100_000, to_ms: 300_000 });
        assert_eq!(fs::read_to_string(&f).unwrap(), "Some(300000)");
        assert!(!o.exists());
    }

    #[test]
    fn restore_without_orig_unchanged() {
        let (_d, f, o) = setup("Some(300000)");
        assert!(matches!(restore(&f, &o).unwrap(), Outcome::Unchanged(_)));
    }

    #[test]
    fn sync_only_when_taken_over() {
        let (_d, f, o) = setup("Some(300000)");
        assert!(!sync(&f, &o, 2_400_000).unwrap());
        assert_eq!(fs::read_to_string(&f).unwrap(), "Some(300000)");
        take_over(&f, &o, 2_100_000).unwrap();
        assert!(sync(&f, &o, 2_400_000).unwrap());
        assert_eq!(fs::read_to_string(&f).unwrap(), "Some(2400000)");
    }

    #[test]
    fn sync_leaves_never_alone() {
        let (_d, f, o) = setup("Some(300000)");
        take_over(&f, &o, 2_100_000).unwrap();
        fs::write(&f, "None").unwrap();
        assert!(!sync(&f, &o, 2_400_000).unwrap());
        assert_eq!(fs::read_to_string(&f).unwrap(), "None");
    }

    #[test]
    fn same_value_is_unchanged() {
        let (_d, f, o) = setup("Some(2100000)");
        let out = take_over(&f, &o, 2_100_000).unwrap();
        assert_eq!(describe(&out), "COSMIC screen-off is already 35 min.");
    }

    #[test]
    fn describe_change() {
        let s = describe(&Outcome::Changed { from_ms: 300_000, to_ms: 2_100_000 });
        assert!(s.contains("from 5 min to 35 min"), "{s}");
    }

    // ---- GNOME ----

    use std::cell::RefCell;

    fn gsetup() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let o = d.path().join("share/gnome.orig");
        (d, o)
    }

    #[test]
    fn idle_delay_parse() {
        assert_eq!(parse_idle_delay("uint32 300\n"), Some(300));
        assert_eq!(parse_idle_delay("uint32 0"), Some(0));
        assert_eq!(parse_idle_delay("garbage"), None);
        assert_eq!(parse_idle_delay("uint32 x"), None);
        assert_eq!(parse_idle_delay(""), None);
    }

    #[test]
    fn gnome_take_over_saves_and_sets() {
        let (_d, o) = gsetup();
        let set_to = RefCell::new(None);
        let out = gnome_take_over_with(&o, 35 * 60_000 + 1, &|| Ok("uint32 300".into()), &|s| {
            *set_to.borrow_mut() = Some(s);
            Ok(())
        })
        .unwrap();
        assert_eq!(*set_to.borrow(), Some(2101)); // rounded up
        assert_eq!(out, Outcome::Changed { from_ms: 300_000, to_ms: 2_101_000 });
        assert_eq!(fs::read_to_string(&o).unwrap(), "300");
        assert!(describe_gnome(&out).starts_with("GNOME screen-off changed from 5 min"));
    }

    #[test]
    fn gnome_second_take_over_keeps_original() {
        let (_d, o) = gsetup();
        gnome_take_over_with(&o, 2_100_000, &|| Ok("uint32 300".into()), &|_| Ok(())).unwrap();
        gnome_take_over_with(&o, 2_400_000, &|| Ok("uint32 2100".into()), &|_| Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&o).unwrap(), "300");
    }

    #[test]
    fn gnome_never_unknown_and_failure_left_alone() {
        let (_d, o) = gsetup();
        let set = |_| -> Result<(), String> { panic!("must not set") };
        for got in [Ok("uint32 0".to_string()), Ok("weird".into()), Err("no gsettings".into())] {
            let out = gnome_take_over_with(&o, 2_100_000, &|| got.clone(), &set).unwrap();
            assert!(matches!(out, Outcome::Unchanged(_)));
            assert!(describe_gnome(&out).contains("GNOME"));
            assert!(!o.exists());
        }
    }

    #[test]
    fn gnome_set_failure_forgets_new_original() {
        let (_d, o) = gsetup();
        let out = gnome_take_over_with(&o, 2_100_000, &|| Ok("uint32 300".into()), &|_| Err("boom".into())).unwrap();
        assert!(matches!(out, Outcome::Unchanged(_)));
        assert!(!o.exists());
    }

    #[test]
    fn gnome_same_value_unchanged() {
        let (_d, o) = gsetup();
        let out = gnome_take_over_with(&o, 2_100_000, &|| Ok("uint32 2100".into()), &|_| panic!("no set")).unwrap();
        assert_eq!(describe_gnome(&out), "GNOME screen-off is already 35 min.");
    }

    #[test]
    fn gnome_restore_puts_back() {
        let (_d, o) = gsetup();
        gnome_take_over_with(&o, 2_100_000, &|| Ok("uint32 300".into()), &|_| Ok(())).unwrap();
        let set_to = RefCell::new(None);
        let out = gnome_restore_with(&o, &|| Ok("uint32 2100".into()), &|s| {
            *set_to.borrow_mut() = Some(s);
            Ok(())
        })
        .unwrap();
        assert_eq!(*set_to.borrow(), Some(300));
        assert_eq!(out, Outcome::Changed { from_ms: 2_100_000, to_ms: 300_000 });
        assert!(!o.exists());
    }

    #[test]
    fn gnome_restore_without_orig_or_on_failure_unchanged() {
        let (_d, o) = gsetup();
        assert!(matches!(gnome_restore_with(&o, &|| Ok("uint32 1".into()), &|_| Ok(())).unwrap(), Outcome::Unchanged(_)));
        fs::create_dir_all(o.parent().unwrap()).unwrap();
        fs::write(&o, "300").unwrap();
        let out = gnome_restore_with(&o, &|| Ok("uint32 1".into()), &|_| Err("boom".into())).unwrap();
        assert!(matches!(out, Outcome::Unchanged(_)));
        assert!(o.exists(), "kept so a later restore can retry");
    }

    #[test]
    fn gnome_sync_only_when_taken_over() {
        let (_d, o) = gsetup();
        let set_to = RefCell::new(None);
        let set = |s| {
            *set_to.borrow_mut() = Some(s);
            Ok(())
        };
        let get = || Ok("uint32 2100".to_string());
        assert!(!gnome_sync_with(&o, 2_400_000, &get, &set).unwrap());
        assert_eq!(*set_to.borrow(), None);
        gnome_take_over_with(&o, 2_100_000, &|| Ok("uint32 300".into()), &|_| Ok(())).unwrap();
        assert!(gnome_sync_with(&o, 2_400_000, &get, &set).unwrap());
        assert_eq!(*set_to.borrow(), Some(2400));
    }

    #[test]
    fn gnome_sync_leaves_never_and_unreadable_alone() {
        let (_d, o) = gsetup();
        gnome_take_over_with(&o, 2_100_000, &|| Ok("uint32 300".into()), &|_| Ok(())).unwrap();
        let set = |_| -> Result<(), String> { panic!("must not write") };
        assert!(!gnome_sync_with(&o, 2_400_000, &|| Ok("uint32 0".into()), &set).unwrap());
        assert!(!gnome_sync_with(&o, 2_400_000, &|| Err("no gsettings".into()), &set).unwrap());
    }

    #[test]
    fn suspend_warning_cases() {
        let off = 35 * 60_000;
        let w = suspend_warning(("'suspend'", 900), ("'nothing'", 0), true, off).unwrap();
        assert!(w.contains("15 min") && w.contains("mains power"), "{w}");
        assert_eq!(
            w,
            "GNOME suspends after 15 min idle (on mains power), before the screensaver ends. Raise it in Settings > Power, or set a shorter screensaver run time."
        );
        assert_eq!(suspend_warning(("'nothing'", 900), ("'nothing'", 900), true, off), None);
        assert_eq!(suspend_warning(("'suspend'", 0), ("'suspend'", 0), true, off), None);
        assert_eq!(suspend_warning(("'suspend'", 3600), ("'suspend'", 3600), true, off), None);
        let b = suspend_warning(("'nothing'", 900), ("'suspend'", 600), true, off).unwrap();
        assert!(b.contains("10 min") && b.contains("battery"), "{b}");
        // A desktop PC: the battery setting never applies.
        assert_eq!(suspend_warning(("'nothing'", 900), ("'suspend'", 600), false, off), None);
    }

    #[test]
    fn battery_detection() {
        let d = tempfile::tempdir().unwrap();
        let add = |name: &str, kind: &str, scope: Option<&str>| {
            let p = d.path().join(name);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("type"), format!("{kind}\n")).unwrap();
            if let Some(s) = scope {
                std::fs::write(p.join("scope"), format!("{s}\n")).unwrap();
            }
        };
        assert!(!has_battery(&d.path().join("missing")));
        add("AC", "Mains", None);
        add("hidpp_battery_0", "Battery", Some("Device"));
        assert!(!has_battery(d.path()), "mains and a mouse battery are not a laptop battery");
        add("BAT0", "Battery", Some("System"));
        assert!(has_battery(d.path()));
    }

    #[test]
    fn parse_secs_forms() {
        assert_eq!(parse_secs("900"), Some(900));
        assert_eq!(parse_secs("uint32 900"), Some(900));
        assert_eq!(parse_secs("x"), None);
    }

    // ---- first-run take-over ----

    #[test]
    fn setup_once_runs_once_and_writes_marker() {
        let d = tempfile::tempdir().unwrap();
        let m = d.path().join("share/asciiglow/screen-off-setup-done");
        let r = setup_once(&m, || Ok((Backend::Cosmic, Outcome::Changed { from_ms: 300_000, to_ms: 2_100_000 })));
        assert!(matches!(r, Some(Ok((_, Outcome::Changed { .. })))));
        assert!(m.exists());
        let mut called = false;
        assert!(setup_once(&m, || {
            called = true;
            Ok((Backend::Cosmic, Outcome::Unchanged(String::new())))
        })
        .is_none());
        assert!(!called);
    }

    #[test]
    fn setup_once_marks_unchanged_outcomes() {
        let d = tempfile::tempdir().unwrap();
        let m = d.path().join("done");
        let r = setup_once(&m, || Ok((Backend::Cosmic, Outcome::Unchanged(not_cosmic_note(2_100_000)))));
        assert!(matches!(r, Some(Ok((_, Outcome::Unchanged(_))))));
        assert!(m.exists());
    }

    #[test]
    fn setup_once_error_leaves_no_marker() {
        let d = tempfile::tempdir().unwrap();
        let m = d.path().join("done");
        let r = setup_once(&m, || Err(io::Error::other("gsettings failed")));
        assert!(matches!(r, Some(Err(_))));
        assert!(!m.exists());
    }

    #[test]
    fn restore_keeps_marker() {
        let (d, f, o) = setup("300000\n");
        let m = d.path().join("done");
        write_marker(&m).unwrap();
        take_over(&f, &o, 2_100_000).unwrap();
        restore(&f, &o).unwrap();
        assert!(m.exists());
        assert!(setup_once(&m, || unreachable!()).is_none());
    }

    #[test]
    fn notify_text_exact() {
        assert_eq!(
            notify_text(2_100_000),
            "ASCII Glow set screen-off to 35 min so it does not cut the screensaver short. Change it in ASCII Glow Settings."
        );
    }

    // ---- Omarchy ----

    use serde_json::{Value, json};

    const OMARCHY_SHELL: &str = r#"{"version":1,"idle":{"screensaver":150,"lock":300},"bar":{"x":1}}"#;

    /// (dir, shell.json, toggle file, orig file), shell.json holding `text`.
    fn osetup(text: &str) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let shell = d.path().join("config/omarchy/shell.json");
        fs::create_dir_all(shell.parent().unwrap()).unwrap();
        fs::write(&shell, text).unwrap();
        let toggle = d.path().join("state/omarchy/toggles/screensaver-off");
        let orig = d.path().join("share/asciiglow/omarchy-idle.orig.json");
        (d, shell, toggle, orig)
    }

    fn json_of(f: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(f).unwrap()).unwrap()
    }

    #[test]
    fn omarchy_take_over_sets_lock_and_toggle() {
        let (_d, shell, toggle, orig) = osetup(OMARCHY_SHELL);
        let out = omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        assert_eq!(out, Outcome::Changed { from_ms: 300_000, to_ms: 2_100_000 });
        let v = json_of(&shell);
        assert_eq!(v["idle"]["lock"], json!(2100));
        assert_eq!(v["idle"]["screensaver"], json!(150));
        assert_eq!(v["bar"], json!({"x": 1}));
        assert_eq!(v["version"], json!(1));
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["version", "idle", "bar"], "other keys keep their order");
        assert!(toggle.exists());
        assert_eq!(json_of(&orig)["idle"], json!({"screensaver": 150, "lock": 300}));
    }

    #[test]
    fn omarchy_rounds_lock_up_to_whole_seconds() {
        let (_d, shell, toggle, orig) = osetup(OMARCHY_SHELL);
        omarchy_take_over_with(&shell, &toggle, &orig, 2_100_001).unwrap();
        assert_eq!(json_of(&shell)["idle"]["lock"], json!(2101));
    }

    #[test]
    fn omarchy_keeps_larger_lock() {
        let (_d, shell, toggle, orig) = osetup(r#"{"idle":{"screensaver":150,"lock":7200}}"#);
        let out = omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        assert_eq!(out, Outcome::ScreensaverOff { lock_ms: 7_200_000 });
        assert_eq!(json_of(&shell)["idle"]["lock"], json!(7200));
        assert!(toggle.exists(), "its own screensaver is still turned off");
        // The user is told, even though the lock did not change.
        assert_eq!(
            first_run_notice(Backend::Omarchy, &out).as_deref(),
            Some("ASCII Glow turned off Omarchy's own screensaver so it does not cover ASCII Glow. Uninstalling ASCII Glow turns it back on.")
        );
        // A second run (toggle now ours already) changes nothing and tells nothing.
        let again = omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        assert!(matches!(again, Outcome::Unchanged(_)), "{again:?}");
        assert_eq!(first_run_notice(Backend::Omarchy, &again), None);
    }

    #[test]
    fn first_run_notice_per_outcome() {
        let changed = Outcome::Changed { from_ms: 300_000, to_ms: 2_100_000 };
        assert_eq!(first_run_notice(Backend::Omarchy, &changed), Some(notify_text_for(Backend::Omarchy, 2_100_000)));
        assert_eq!(first_run_notice(Backend::Cosmic, &changed), Some(notify_text(2_100_000)));
        assert_eq!(first_run_notice(Backend::Cosmic, &Outcome::Unchanged("x".into())), None);
    }

    #[test]
    fn omarchy_no_idle_block() {
        let original = json!({"version": 1, "bar": {"x": 1}});
        let (_d, shell, toggle, orig) = osetup(&original.to_string());
        let out = omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        assert!(matches!(out, Outcome::Changed { to_ms: 2_100_000, .. }), "{out:?}");
        assert_eq!(json_of(&shell)["idle"]["lock"], json!(2100));
        assert_eq!(json_of(&shell)["bar"], json!({"x": 1}));
        omarchy_restore_with(&shell, &toggle, &orig).unwrap();
        let back = json_of(&shell);
        assert!(back.get("idle").is_none(), "{back}");
        assert_eq!(back, original);
    }

    #[test]
    fn omarchy_invalid_json_is_error_and_untouched() {
        let (_d, shell, toggle, orig) = osetup("{ not json");
        assert!(omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).is_err());
        assert_eq!(fs::read_to_string(&shell).unwrap(), "{ not json");
        assert!(!toggle.exists());
        assert!(!orig.exists());
        // A JSON file that is not an object is just as unusable.
        fs::write(&shell, "[1,2]").unwrap();
        assert!(omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).is_err());
        assert_eq!(fs::read_to_string(&shell).unwrap(), "[1,2]");
    }

    #[test]
    fn omarchy_missing_shell_file_unchanged() {
        let d = tempfile::tempdir().unwrap();
        let out = omarchy_take_over_with(&d.path().join("nope.json"), &d.path().join("t"), &d.path().join("o"), 35 * 60_000)
            .unwrap();
        assert!(matches!(out, Outcome::Unchanged(_)));
        assert!(!d.path().join("t").exists());
    }

    #[test]
    fn omarchy_restore_removes_toggle_we_created() {
        let (_d, shell, toggle, orig) = osetup(OMARCHY_SHELL);
        omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        let out = omarchy_restore_with(&shell, &toggle, &orig).unwrap();
        assert_eq!(out, Outcome::ScreensaverOn { lock: Some((2_100_000, 300_000)) });
        assert_eq!(
            describe_omarchy(&out),
            "Omarchy lock set back from 35 min to 5 min. Omarchy's own screensaver is on again."
        );
        assert!(!toggle.exists());
        assert!(!orig.exists());
    }

    #[test]
    fn omarchy_restore_without_lock_change_still_says_screensaver_is_on() {
        let (_d, shell, toggle, orig) = osetup(r#"{"idle":{"screensaver":150,"lock":7200}}"#);
        omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        let out = omarchy_restore_with(&shell, &toggle, &orig).unwrap();
        assert_eq!(out, Outcome::ScreensaverOn { lock: None });
        assert_eq!(
            describe_omarchy(&out),
            "Omarchy idle settings put back as they were. Omarchy's own screensaver is on again."
        );
        assert!(!toggle.exists());
    }

    #[test]
    fn omarchy_restore_leaves_existing_toggle() {
        let (_d, shell, toggle, orig) = osetup(OMARCHY_SHELL);
        fs::create_dir_all(toggle.parent().unwrap()).unwrap();
        fs::write(&toggle, "").unwrap();
        omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        let out = omarchy_restore_with(&shell, &toggle, &orig).unwrap();
        assert_eq!(out, Outcome::Changed { from_ms: 2_100_000, to_ms: 300_000 });
        assert!(!describe_omarchy(&out).contains("screensaver"), "{}", describe_omarchy(&out));
        assert!(toggle.exists(), "the user had turned it off before us");
        assert!(!orig.exists());
    }

    #[test]
    fn omarchy_restore_round_trip() {
        let (_d, shell, toggle, orig) = osetup(OMARCHY_SHELL);
        let before = json_of(&shell);
        omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        assert_ne!(json_of(&shell), before);
        omarchy_restore_with(&shell, &toggle, &orig).unwrap();
        assert_eq!(json_of(&shell), before);
    }

    #[test]
    fn omarchy_second_take_over_keeps_original() {
        let (_d, shell, toggle, orig) = osetup(OMARCHY_SHELL);
        omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        omarchy_take_over_with(&shell, &toggle, &orig, 40 * 60_000).unwrap();
        assert_eq!(json_of(&orig)["idle"], json!({"screensaver": 150, "lock": 300}));
        assert_eq!(json_of(&shell)["idle"]["lock"], json!(2400));
        omarchy_restore_with(&shell, &toggle, &orig).unwrap();
        assert_eq!(json_of(&shell)["idle"], json!({"screensaver": 150, "lock": 300}));
    }

    #[test]
    fn omarchy_restore_without_orig_unchanged() {
        let (_d, shell, toggle, orig) = osetup(OMARCHY_SHELL);
        assert!(matches!(omarchy_restore_with(&shell, &toggle, &orig).unwrap(), Outcome::Unchanged(_)));
        assert_eq!(json_of(&shell), serde_json::from_str::<Value>(OMARCHY_SHELL).unwrap());
    }

    #[test]
    fn omarchy_restore_with_broken_shell_keeps_orig_and_does_not_error() {
        let (_d, shell, toggle, orig) = osetup(OMARCHY_SHELL);
        omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        fs::write(&shell, "{ broken").unwrap();
        let out = omarchy_restore_with(&shell, &toggle, &orig).unwrap();
        assert!(matches!(out, Outcome::Unchanged(_)));
        assert_eq!(fs::read_to_string(&shell).unwrap(), "{ broken");
        assert!(orig.exists(), "kept so a later restore can retry");
    }

    #[test]
    fn omarchy_write_leaves_no_temp_file_and_follows_symlink() {
        let (d, shell, toggle, orig) = osetup(OMARCHY_SHELL);
        let real = d.path().join("dotfiles/shell.json");
        fs::create_dir_all(real.parent().unwrap()).unwrap();
        fs::rename(&shell, &real).unwrap();
        std::os::unix::fs::symlink(&real, &shell).unwrap();
        omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        assert!(fs::symlink_metadata(&shell).unwrap().file_type().is_symlink());
        assert_eq!(json_of(&real)["idle"]["lock"], json!(2100));
        let names: Vec<_> = fs::read_dir(real.parent().unwrap()).unwrap().flatten().collect();
        assert_eq!(names.len(), 1, "no temp file left: {names:?}");
    }

    #[test]
    fn omarchy_sync_raises_only_when_taken_over() {
        let (_d, shell, toggle, orig) = osetup(OMARCHY_SHELL);
        assert!(!omarchy_sync_with(&shell, &orig, 40 * 60_000).unwrap());
        assert_eq!(json_of(&shell)["idle"]["lock"], json!(300));
        omarchy_take_over_with(&shell, &toggle, &orig, 35 * 60_000).unwrap();
        assert!(omarchy_sync_with(&shell, &orig, 40 * 60_000).unwrap());
        assert_eq!(json_of(&shell)["idle"]["lock"], json!(2400));
        // Lowering the times never lowers the lock.
        assert!(!omarchy_sync_with(&shell, &orig, 10 * 60_000).unwrap());
        assert_eq!(json_of(&shell)["idle"]["lock"], json!(2400));
    }

    #[test]
    fn omarchy_texts() {
        assert_eq!(
            notify_text_for(Backend::Omarchy, 2_100_000),
            "ASCII Glow turned off Omarchy's screensaver and moved its lock to 35 min so they do not cover ASCII Glow. Change it in ASCII Glow Settings."
        );
        assert_eq!(notify_text_for(Backend::Cosmic, 2_100_000), notify_text(2_100_000));
        let s = describe_for(Backend::Omarchy, &Outcome::Changed { from_ms: 300_000, to_ms: 2_100_000 });
        assert_eq!(s, "Omarchy lock changed from 5 min to 35 min.");
    }

    #[test]
    fn omarchy_note_says_the_lock_is_only_raised() {
        assert!(OMARCHY_SETTINGS_NOTE.contains("raises Omarchy's lock"), "{OMARCHY_SETTINGS_NOTE}");
        assert!(OMARCHY_SETTINGS_NOTE.contains("never lowers"), "{OMARCHY_SETTINGS_NOTE}");
        assert!(!OMARCHY_SETTINGS_NOTE.contains("in step"), "{OMARCHY_SETTINGS_NOTE}");
    }
}
