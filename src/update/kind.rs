//! How this copy of the app was installed, which decides whether an update
//! can be installed in place and which file it needs.

use std::path::Path;

use super::assets::Target;

/// Where this copy came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InstallKind {
    /// In %LOCALAPPDATA%\Programs\asciiglow, or the folder picked in asciiglow-setup.exe.
    Windows,
    /// /usr/bin/asciiglow owned by dpkg.
    Deb,
    /// /usr/bin/asciiglow owned by rpm.
    Rpm,
    /// A copy outside /usr, as install.sh makes.
    LinuxSource,
    /// Anything else: a download that was only unpacked, a build folder, a copy under /usr by hand.
    Other,
}

/// The kind of update file a copy needs; None for those that update by hand.
pub fn target_for(kind: InstallKind) -> Option<Target> {
    match kind {
        InstallKind::Windows => Some(Target::Windows),
        InstallKind::Deb => Some(Target::Deb),
        InstallKind::Rpm => Some(Target::Rpm),
        InstallKind::LinuxSource | InstallKind::Other => None,
    }
}

/// Lower case with forward slashes, so Windows paths compare the same on every system.
fn normal(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/").to_lowercase();
    let s = s.strip_prefix("//?/").unwrap_or(&s);
    s.trim_end_matches('/').to_string()
}

/// Windows: an installed copy is `asciiglow.exe` or `asciiglow.scr` directly in
/// `<local_app_data>\Programs\asciiglow` or in `setup_dir`, the folder setup installed
/// to. Compared as text so it can be tested anywhere.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_kind(exe: &Path, local_app_data: &Path, setup_dir: Option<&Path>) -> InstallKind {
    let folder = format!("{}/programs/asciiglow", normal(local_app_data));
    let setup_dir = setup_dir.map(normal);
    let exe = normal(exe);
    match exe.rsplit_once('/') {
        Some((dir, "asciiglow.exe" | "asciiglow.scr")) if dir == folder || setup_dir.as_deref() == Some(dir) => InstallKind::Windows,
        _ => InstallKind::Other,
    }
}

/// Linux: a package owns /usr/bin/asciiglow; a copy outside /usr is a source install.
#[cfg_attr(windows, allow(dead_code))]
pub fn linux_kind(exe: &Path, owned_by_dpkg: bool, owned_by_rpm: bool) -> InstallKind {
    if exe == Path::new(PACKAGE_BINARY) {
        if owned_by_dpkg {
            return InstallKind::Deb;
        }
        if owned_by_rpm {
            return InstallKind::Rpm;
        }
    }
    if exe.starts_with("/usr/") {
        InstallKind::Other
    } else {
        InstallKind::LinuxSource
    }
}

pub(super) const PACKAGE_BINARY: &str = "/usr/bin/asciiglow";

/// True when the command runs and exits 0.
#[cfg(not(windows))]
fn succeeds(program: &str, args: &[&str]) -> bool {
    use std::process::{Command, Stdio};
    Command::new(program)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Finds out how this copy was installed. Runs dpkg or rpm, so call it once, not every frame.
#[cfg(not(windows))]
pub fn install_kind() -> InstallKind {
    let exe = std::env::current_exe().unwrap_or_default();
    // Ask only about the packaged path; the answer says nothing about a copy elsewhere.
    let packaged = exe == Path::new(PACKAGE_BINARY);
    let deb = packaged && succeeds("dpkg", &["-S", PACKAGE_BINARY]);
    let rpm = packaged && !deb && succeeds("rpm", &["-qf", PACKAGE_BINARY]);
    linux_kind(&exe, deb, rpm)
}

/// Finds out how this copy was installed.
#[cfg(windows)]
pub fn install_kind() -> InstallKind {
    let exe = std::env::current_exe().unwrap_or_default();
    match std::env::var_os("LOCALAPPDATA") {
        Some(local) => windows_kind(&exe, Path::new(&local), crate::win::setup::install_location().as_deref()),
        None => InstallKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::assets::Target;
    use std::path::Path;

    const LOCAL: &str = r"C:\Users\x\AppData\Local";

    #[test]
    fn windows_kind_only_in_programs_folder() {
        let kind = |exe: &str| windows_kind(Path::new(exe), Path::new(LOCAL), None);
        assert_eq!(kind(r"C:\Users\x\AppData\Local\Programs\asciiglow\asciiglow.exe"), InstallKind::Windows);
        assert_eq!(kind(r"C:\Users\x\AppData\Local\Programs\asciiglow\asciiglow.scr"), InstallKind::Windows);
        // Windows paths are not case sensitive.
        assert_eq!(kind(r"c:\users\X\appdata\local\programs\ASCIIGLOW\AsciiGlow.exe"), InstallKind::Windows);
        assert_eq!(kind(r"D:\dl\asciiglow.scr"), InstallKind::Other);
        assert_eq!(kind(r"C:\src\asciiglow\target\release\asciiglow.exe"), InstallKind::Other);
        // Right folder, wrong file; or a deeper folder.
        assert_eq!(kind(r"C:\Users\x\AppData\Local\Programs\asciiglow\other.exe"), InstallKind::Other);
        assert_eq!(kind(r"C:\Users\x\AppData\Local\Programs\asciiglow\sub\asciiglow.exe"), InstallKind::Other);
        assert_eq!(kind(r"C:\Users\x\AppData\Local\Programs\asciiglow-old\asciiglow.exe"), InstallKind::Other);
    }

    #[test]
    fn windows_kind_in_the_folder_picked_in_setup() {
        // Inno Setup writes the folder with a backslash at the end.
        let kind = |exe: &str| windows_kind(Path::new(exe), Path::new(LOCAL), Some(Path::new(r"D:\Apps\asciiglow\")));
        assert_eq!(kind(r"d:\apps\asciiglow\asciiglow.scr"), InstallKind::Windows);
        assert_eq!(kind(r"D:\Apps\asciiglow\sub\asciiglow.exe"), InstallKind::Other);
        assert_eq!(kind(r"D:\dl\asciiglow.exe"), InstallKind::Other);
        assert_eq!(kind(r"C:\Users\x\AppData\Local\Programs\asciiglow\asciiglow.exe"), InstallKind::Windows);
    }

    #[test]
    fn linux_kind_by_owner_and_place() {
        let bin = Path::new("/usr/bin/asciiglow");
        assert_eq!(linux_kind(bin, true, false), InstallKind::Deb);
        assert_eq!(linux_kind(bin, false, true), InstallKind::Rpm);
        assert_eq!(linux_kind(bin, false, false), InstallKind::Other);
        assert_eq!(linux_kind(Path::new("/home/neo/.local/bin/asciiglow"), false, false), InstallKind::LinuxSource);
        assert_eq!(linux_kind(Path::new("/usr/local/bin/asciiglow"), false, false), InstallKind::Other);
        // A package owning /usr/bin/asciiglow says nothing about a copy somewhere else.
        assert_eq!(linux_kind(Path::new("/home/neo/.local/bin/asciiglow"), true, false), InstallKind::LinuxSource);
    }

    #[test]
    fn target_per_kind() {
        assert_eq!(target_for(InstallKind::Windows), Some(Target::Windows));
        assert_eq!(target_for(InstallKind::Deb), Some(Target::Deb));
        assert_eq!(target_for(InstallKind::Rpm), Some(Target::Rpm));
        assert_eq!(target_for(InstallKind::LinuxSource), None);
        assert_eq!(target_for(InstallKind::Other), None);
    }
}
