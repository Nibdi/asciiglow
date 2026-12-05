//! What differs between Linux and Windows for the settings window: listing
//! monitors, and what Save does besides writing the config.

use crate::config::Config;
use crate::monitor::Monitor;

/// Connected monitors with their ids.
pub fn list_monitors() -> Result<Vec<Monitor>, String> {
    #[cfg(target_os = "linux")]
    return crate::wl::list_outputs();
    #[cfg(windows)]
    return crate::win::monitors::list();
    #[cfg(not(any(target_os = "linux", windows)))]
    return Err("monitor list not supported here".into());
}

/// The note shown after Save. Keeps screen-off in step: COSMIC on Linux, the
/// power plan's display-off on Windows.
pub fn after_save(cfg: &Config) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        use crate::screen_off;
        let ms = cfg.screen_off_ms();
        if !screen_off::cosmic_file().exists() {
            return Some(gnome_or_other_note(ms));
        }
        match screen_off::sync(&screen_off::cosmic_file(), &screen_off::orig_file(), ms) {
            Ok(true) => Some(format!("Saved. COSMIC screen-off set to {} min.", ms / 60_000)),
            Ok(false) => Some("Saved.".into()),
            Err(e) => Some(format!("Saved, but COSMIC screen-off could not be updated: {e}")),
        }
    }
    #[cfg(windows)]
    return Some(crate::win::power::sync_on_save(cfg));
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = cfg;
        Some("Saved.".into())
    }
}

/// Save note when COSMIC's file is absent: Omarchy (its lock kept in step), GNOME
/// (kept in step, plus the suspend warning) or another desktop (the generic advice).
#[cfg(target_os = "linux")]
fn gnome_or_other_note(ms: u64) -> String {
    use crate::screen_off;
    if screen_off::omarchy_taken_over() || screen_off::omarchy_shell_file().exists() {
        return match screen_off::omarchy_sync(ms) {
            Ok(true) => format!("Saved. Omarchy lock set to {} min.", ms.div_ceil(60_000)),
            Ok(false) if screen_off::omarchy_taken_over() => "Saved.".to_string(),
            Ok(false) => format!("Saved. {}", screen_off::not_cosmic_note(ms)),
            Err(e) => format!("Saved, but Omarchy's lock could not be updated: {e}"),
        };
    }
    let taken = screen_off::gnome_taken_over();
    if !taken && !matches!(crate::wl::desktop_mode(), Ok(crate::wl::Mode::Gnome)) {
        return format!("Saved. {}", screen_off::not_cosmic_note(ms));
    }
    let mut note = match screen_off::gnome_sync(ms) {
        Ok(true) => format!("Saved. GNOME screen-off set to {} min.", ms.div_ceil(60_000)),
        Ok(false) if taken => "Saved. GNOME screen-off left as you set it.".to_string(),
        Ok(false) => format!("Saved. {}", screen_off::not_cosmic_note(ms)),
        Err(e) => format!("Saved, but GNOME screen-off could not be updated: {e}"),
    };
    if let Some(w) = screen_off::gnome_suspend_warning(ms) {
        note.push(' ');
        note.push_str(&w);
    }
    note
}
