//! Checks GitHub for a newer release of the app. The check runs curl, so no
//! HTTP client crate is needed; the answer is parsed with serde_json.

use std::path::Path;
use std::process::Command;
use std::sync::mpsc;

use assets::Target;
use kind::InstallKind;

pub mod assets;
pub mod download;
pub mod finish;
pub mod kind;
// The Windows finish-update mode calls it; Linux has no use for it.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod swap;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

/// Release links must point into this repo before they are opened in a browser.
const RELEASE_URL_PREFIX: &str = "https://github.com/Nibdi/asciiglow/";

/// The project page, its release list and the credits file, for the About page.
pub const GITHUB_URL: &str = "https://github.com/Nibdi/asciiglow";
pub const RELEASES_URL: &str = "https://github.com/Nibdi/asciiglow/releases";
pub const CREDITS_URL: &str = "https://github.com/Nibdi/asciiglow/blob/main/assets/CREDITS.md";

/// The version this binary was built from, e.g. "0.2.0".
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Parses "v1.2.3", "1.2.3" or " V1.2.3 " into (1, 2, 3).
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim();
    let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
    let mut parts = s.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// True when `latest` is a higher version than `current`. Unparseable input gives false.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// Version without a leading "v", e.g. "0.2.1".
    pub version: String,
    pub url: String,
    /// Files attached to the release; only those under the download prefix are kept.
    pub assets: Vec<assets::Asset>,
}

/// Reads the latest-release JSON from GitHub.
pub fn parse_latest(json: &str) -> Result<Release, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "unexpected answer from GitHub".to_string())?;
    let tag = value.get("tag_name").and_then(|v| v.as_str());
    let url = value.get("html_url").and_then(|v| v.as_str());
    match (tag, url) {
        (Some(tag), Some(url)) if url.starts_with(RELEASE_URL_PREFIX) => Ok(Release {
            version: tag.strip_prefix(['v', 'V']).unwrap_or(tag).to_string(),
            url: url.to_string(),
            assets: assets::parse_assets(&value, &assets::download_prefix()),
        }),
        (Some(_), Some(_)) => Err("unexpected answer from GitHub".to_string()),
        _ => Err(value
            .get("message")
            .and_then(|m| m.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| "unexpected answer from GitHub".to_string())),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    Latest,
    /// A newer release, with a download for this system when one is needed.
    Available(Release),
    /// A newer release, but its download for this system is missing.
    NotReady(Release),
    Failed(String),
    /// The user pressed Update and is being asked to confirm.
    Confirm(Release),
    Downloading(Release),
    Installing(Release),
    /// Downloading or installing did not work; the release page stays one click away.
    UpdateFailed(Release, String),
}

impl UpdateStatus {
    /// The update itself runs (download or install): Settings must not change under it.
    pub fn is_updating(&self) -> bool {
        matches!(self, UpdateStatus::Downloading(_) | UpdateStatus::Installing(_))
    }

    /// An update is being asked about, downloaded or installed: no new check or update may start.
    pub fn is_busy(&self) -> bool {
        matches!(self, UpdateStatus::Confirm(_) | UpdateStatus::Downloading(_) | UpdateStatus::Installing(_))
    }
}

/// How an install ended when it did not fail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InstallOutcome {
    /// The new version was installed and starts by itself; this process should exit.
    Relaunching,
    /// The user cancelled (for example the password dialog); nothing changed.
    // Only the Linux password dialog cancels; the Windows install has no such step.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Cancelled,
}

/// Start of the failure text for "installed, but Settings could not be reopened". The
/// install worked, so the UI shows this text as it is, without "Could not update:".
const INSTALLED_PREFIX: &str = "Updated to version ";

/// The text for an install that worked while Settings could not be reopened.
// Only the Linux install reports this.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn installed_not_reopened(version: &str) -> String {
    format!("{INSTALLED_PREFIX}{version}. Close and reopen Settings.")
}

/// What Settings shows for a failed update with this `reason`.
pub fn failure_text(reason: &str) -> String {
    if reason.starts_with(INSTALLED_PREFIX) { reason.to_string() } else { format!("Could not update: {reason}") }
}

/// What the update thread reports while it runs.
#[derive(Debug, PartialEq)]
pub enum UpdateProgress {
    /// The download is done and checked; the install runs now.
    Installing,
    Done(InstallOutcome),
    Failed(String),
}

/// The status after the update thread reported `p`. Only a running update moves.
pub fn progress_status(status: &UpdateStatus, p: UpdateProgress) -> UpdateStatus {
    let release = match status {
        UpdateStatus::Downloading(r) | UpdateStatus::Installing(r) => r.clone(),
        _ => return status.clone(),
    };
    match p {
        UpdateProgress::Installing => UpdateStatus::Installing(release),
        UpdateProgress::Done(InstallOutcome::Cancelled) => UpdateStatus::Available(release),
        UpdateProgress::Done(InstallOutcome::Relaunching) => status.clone(),
        UpdateProgress::Failed(reason) => UpdateStatus::UpdateFailed(release, reason),
    }
}

/// What the host does after the update thread reported something.
#[derive(Debug, PartialEq)]
pub struct JobStep {
    pub status: UpdateStatus,
    /// The thread has nothing more to say: stop listening to it.
    pub finished: bool,
    /// The new version is running: this process should exit.
    pub exit: bool,
}

/// The one place that turns a report from the update thread into the next status.
pub fn job_step(status: &UpdateStatus, p: UpdateProgress) -> JobStep {
    JobStep {
        finished: !matches!(p, UpdateProgress::Installing),
        exit: matches!(p, UpdateProgress::Done(InstallOutcome::Relaunching)),
        status: progress_status(status, p),
    }
}

/// Installs the downloaded `file` for this kind of copy.
///
/// `Ok(Relaunching)` may only be returned once the new process is running: the host
/// exits right after it, so returning early would leave the user with no window at all.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(unused_variables))]
pub fn install(kind: InstallKind, file: &Path, release: &Release) -> Result<InstallOutcome, String> {
    match kind {
        #[cfg(windows)]
        InstallKind::Windows => windows::install(file, release),
        #[cfg(target_os = "linux")]
        InstallKind::Deb | InstallKind::Rpm => linux::install(kind, file, release),
        _ => Err("this copy cannot update itself".into()),
    }
}

/// Downloads, checks and installs `release`, telling `report` when the install starts.
pub fn run_update(kind: InstallKind, release: &Release, report: &mut dyn FnMut(UpdateProgress)) -> Result<InstallOutcome, String> {
    let target = kind::target_for(kind).ok_or("this copy cannot update itself")?;
    let (file, sha) = assets::pick(release, target).ok_or("the download for this system is not ready yet")?;
    // The version becomes a folder name: plain digits only.
    if parse_version(&release.version).is_none() {
        return Err("unexpected version from GitHub".into());
    }
    let dir = download::work_dir(&release.version);
    let path = download::download_verified(&file, &sha, &dir)?;
    report(UpdateProgress::Installing);
    install(kind, &path, release)
}

/// Runs the whole update on its own thread; the receiver gets the progress and the result.
pub fn spawn_update(kind: InstallKind, release: Release) -> mpsc::Receiver<UpdateProgress> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = run_update(kind, &release, &mut |p| {
            let _ = tx.send(p);
        });
        let _ = tx.send(match result {
            Ok(outcome) => UpdateProgress::Done(outcome),
            Err(reason) => UpdateProgress::Failed(reason),
        });
    });
    rx
}

/// Turns a pressed check's result into the status shown in settings. With a
/// `target` (an installed copy that updates itself) a newer release counts only
/// when it has the file for it; without one the user updates by hand.
pub fn status_from(result: Result<Release, String>, current: &str, target: Option<Target>) -> UpdateStatus {
    match result {
        Ok(release) if is_newer(&release.version, current) => match target {
            Some(t) if assets::pick(&release, t).is_none() => UpdateStatus::NotReady(release),
            _ => UpdateStatus::Available(release),
        },
        Ok(_) => UpdateStatus::Latest,
        Err(e) => UpdateStatus::Failed(e),
    }
}

/// The automatic check on opening settings: silent. Only a release ready to
/// install gives `Available`; everything else is `Idle`.
pub fn status_from_auto(result: Result<Release, String>, current: &str, target: Option<Target>) -> UpdateStatus {
    match status_from(result, current, target) {
        status @ UpdateStatus::Available(_) => status,
        _ => UpdateStatus::Idle,
    }
}

/// The status once the silent check on opening answers. A failed update that Settings
/// is showing (left by the last start) stays; the check says nothing about it.
pub fn after_auto_check(current: &UpdateStatus, fresh: UpdateStatus) -> UpdateStatus {
    match current {
        UpdateStatus::UpdateFailed(..) => current.clone(),
        _ => fresh,
    }
}

/// The message for a failed curl run; the stderr detail is added only when there is some.
fn curl_failure(stderr: &str) -> String {
    let detail = stderr.trim();
    if detail.is_empty() {
        "no answer from GitHub".to_string()
    } else {
        format!("no answer from GitHub ({detail})")
    }
}

/// A curl command that opens no console window on Windows.
pub fn curl() -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("curl");
        // CREATE_NO_WINDOW: no console window flashes up.
        cmd.creation_flags(0x0800_0000);
        cmd
    }
    #[cfg(not(windows))]
    Command::new("curl")
}

/// Asks GitHub for the latest release. Blocks until curl finishes (a few seconds at most).
pub fn check() -> Result<Release, String> {
    let output = curl()
        .args([
            "-sS",
            "-L",
            "--max-time",
            "10",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: asciiglow",
            &assets::api_url(),
        ])
        .output()
        .map_err(|_| "curl was not found".to_string())?;
    if !output.status.success() {
        return Err(curl_failure(&String::from_utf8_lossy(&output.stderr)));
    }
    parse_latest(&String::from_utf8_lossy(&output.stdout))
}

/// Opens `url` in the default browser. Spawns only; does not wait for it.
pub fn open_url(url: &str) -> Result<(), String> {
    let program = if cfg!(windows) { "explorer.exe" } else { "xdg-open" };
    Command::new(program)
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open {program}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v0.2.1"), Some((0, 2, 1)));
        assert_eq!(parse_version(" 1.10.3 "), Some((1, 10, 3)));
        assert_eq!(parse_version("0.2"), None);
        assert_eq!(parse_version("v0.2.x"), None);
    }

    #[test]
    fn newer() {
        assert!(is_newer("v0.2.1", "0.2.0"));
        assert!(is_newer("v0.10.0", "0.2.1"));
        assert!(!is_newer("v0.2.0", "0.2.1"));
        assert!(!is_newer("v0.2.1", "0.2.1"));
        assert!(!is_newer("garbage", "0.2.1"));
    }

    #[test]
    fn latest_json() {
        let ok = r#"{"tag_name":"v0.2.1","html_url":"https://github.com/Nibdi/asciiglow/releases/tag/v0.2.1","name":"x"}"#;
        assert_eq!(
            parse_latest(ok),
            Ok(Release {
                version: "0.2.1".into(),
                url: "https://github.com/Nibdi/asciiglow/releases/tag/v0.2.1".into(),
                assets: vec![]
            })
        );
        assert_eq!(
            parse_latest(r#"{"message":"API rate limit exceeded"}"#),
            Err("API rate limit exceeded".into())
        );
        assert!(parse_latest("not json").is_err());
        let evil = r#"{"tag_name":"v9.9.9","html_url":"https://evil.example/x"}"#;
        assert_eq!(parse_latest(evil), Err("unexpected answer from GitHub".into()));
    }

    #[test]
    fn curl_failures() {
        assert_eq!(curl_failure(""), "no answer from GitHub");
        assert_eq!(curl_failure("  \n"), "no answer from GitHub");
        assert_eq!(
            curl_failure("curl: (6) Could not resolve host\n"),
            "no answer from GitHub (curl: (6) Could not resolve host)"
        );
    }

    fn release_with(version: &str, names: &[&str]) -> Release {
        let prefix = "https://github.com/Nibdi/asciiglow/releases/download/v9.9.9/";
        Release {
            version: version.into(),
            url: "u".into(),
            assets: names.iter().map(|n| assets::Asset { name: n.to_string(), url: format!("{prefix}{n}") }).collect(),
        }
    }

    const WINDOWS_ASSETS: [&str; 2] = ["asciiglow-windows.zip", "asciiglow-windows.zip.sha256"];

    #[test]
    fn statuses() {
        let r = release_with("0.3.0", &[]);
        // No target (source install, other): newer is Available, those users update by hand.
        assert_eq!(status_from(Ok(r.clone()), "0.2.1", None), UpdateStatus::Available(r));
        assert_eq!(status_from(Ok(release_with("0.2.0", &[])), "0.2.1", None), UpdateStatus::Latest);
        assert_eq!(status_from(Err("x".into()), "0.2.1", None), UpdateStatus::Failed("x".into()));
    }

    #[test]
    fn pressed_check_goes_through_the_target() {
        let none = release_with("0.3.0", &[]);
        assert_eq!(
            status_from(Ok(none.clone()), "0.2.1", Some(Target::Windows)),
            UpdateStatus::NotReady(none)
        );
        let ready = release_with("0.3.0", &WINDOWS_ASSETS);
        assert_eq!(
            status_from(Ok(ready.clone()), "0.2.1", Some(Target::Windows)),
            UpdateStatus::Available(ready.clone())
        );
        // Assets for another system do not count.
        assert_eq!(status_from(Ok(ready.clone()), "0.2.1", Some(Target::Deb)), UpdateStatus::NotReady(ready));
        // Not newer: Latest, whatever the assets.
        let old = release_with("0.2.1", &[]);
        assert_eq!(status_from(Ok(old), "0.2.1", Some(Target::Windows)), UpdateStatus::Latest);
    }

    #[test]
    fn auto_status_is_silent() {
        let t = Some(Target::Windows);
        assert_eq!(status_from_auto(Err("offline".into()), "0.2.1", t), UpdateStatus::Idle);
        assert_eq!(status_from_auto(Ok(release_with("0.2.1", &WINDOWS_ASSETS)), "0.2.1", t), UpdateStatus::Idle);
        assert_eq!(status_from_auto(Ok(release_with("0.2.0", &WINDOWS_ASSETS)), "0.2.1", t), UpdateStatus::Idle);
        assert_eq!(status_from_auto(Ok(release_with("0.3.0", &[])), "0.2.1", t), UpdateStatus::Idle);
        let ready = release_with("0.3.0", &WINDOWS_ASSETS);
        assert_eq!(status_from_auto(Ok(ready.clone()), "0.2.1", t), UpdateStatus::Available(ready));
        // No target: newer is Available, as for a pressed check.
        let bare = release_with("0.3.0", &[]);
        assert_eq!(status_from_auto(Ok(bare.clone()), "0.2.1", None), UpdateStatus::Available(bare));
    }

    #[test]
    fn parse_latest_keeps_only_assets_under_the_download_prefix() {
        let json = r#"{"tag_name":"v9.9.9",
            "html_url":"https://github.com/Nibdi/asciiglow/releases/tag/v9.9.9",
            "assets":[
              {"name":"asciiglow-windows.zip","browser_download_url":"https://evil.example/asciiglow-windows.zip"},
              {"name":"asciiglow-windows.zip.sha256","browser_download_url":"https://github.com/Nibdi/asciiglow/releases/download/v9.9.9/asciiglow-windows.zip.sha256"}
            ]}"#;
        let release = parse_latest(json).unwrap();
        assert_eq!(release.assets.len(), 1);
        assert_eq!(release.assets[0].name, "asciiglow-windows.zip.sha256");
    }
    #[test]
    fn a_shown_update_failure_survives_the_silent_check() {
        let r = release_with("0.3.0", &WINDOWS_ASSETS);
        let failed = UpdateStatus::UpdateFailed(r.clone(), "x".into());
        assert_eq!(after_auto_check(&failed, UpdateStatus::Idle), failed);
        assert_eq!(after_auto_check(&failed, UpdateStatus::Available(r.clone())), failed);
        assert_eq!(after_auto_check(&UpdateStatus::Idle, UpdateStatus::Available(r.clone())), UpdateStatus::Available(r));
        assert_eq!(after_auto_check(&UpdateStatus::Idle, UpdateStatus::Idle), UpdateStatus::Idle);
    }

    #[test]
    fn progress_moves_the_status() {
        let r = release_with("0.3.0", &WINDOWS_ASSETS);
        let down = UpdateStatus::Downloading(r.clone());
        assert!(down.is_busy());
        assert!(UpdateStatus::Confirm(r.clone()).is_busy());
        assert!(UpdateStatus::Installing(r.clone()).is_busy());
        assert!(!UpdateStatus::Available(r.clone()).is_busy());
        assert!(!UpdateStatus::UpdateFailed(r.clone(), "x".into()).is_busy());
        assert_eq!(progress_status(&down, UpdateProgress::Installing), UpdateStatus::Installing(r.clone()));
        let inst = UpdateStatus::Installing(r.clone());
        assert_eq!(
            progress_status(&inst, UpdateProgress::Done(InstallOutcome::Cancelled)),
            UpdateStatus::Available(r.clone())
        );
        // Relaunching leaves the status as it is; the host exits.
        assert_eq!(progress_status(&inst, UpdateProgress::Done(InstallOutcome::Relaunching)), inst);
        assert_eq!(
            progress_status(&inst, UpdateProgress::Failed("boom".into())),
            UpdateStatus::UpdateFailed(r.clone(), "boom".into())
        );
        // Not in an update: nothing to move.
        assert_eq!(progress_status(&UpdateStatus::Idle, UpdateProgress::Installing), UpdateStatus::Idle);
    }

    #[test]
    fn job_steps() {
        let r = release_with("0.3.0", &[]);
        let down = UpdateStatus::Downloading(r.clone());
        let inst = UpdateStatus::Installing(r.clone());
        // The install starting is not the end; the thread keeps reporting.
        let step = job_step(&down, UpdateProgress::Installing);
        assert_eq!(step, JobStep { status: inst.clone(), finished: false, exit: false });
        // Relaunching ends the thread and asks the host to exit, with the status kept.
        let step = job_step(&inst, UpdateProgress::Done(InstallOutcome::Relaunching));
        assert_eq!(step, JobStep { status: inst.clone(), finished: true, exit: true });
        // Cancelled and failed end the thread but keep the window.
        let step = job_step(&inst, UpdateProgress::Done(InstallOutcome::Cancelled));
        assert_eq!(step, JobStep { status: UpdateStatus::Available(r.clone()), finished: true, exit: false });
        let step = job_step(&down, UpdateProgress::Failed("boom".into()));
        assert_eq!(step, JobStep { status: UpdateStatus::UpdateFailed(r.clone(), "boom".into()), finished: true, exit: false });
        assert!(down.is_updating() && inst.is_updating());
        assert!(!UpdateStatus::Confirm(r.clone()).is_updating());
        assert!(!UpdateStatus::Available(r).is_updating());
    }

    #[test]
    fn failure_text_is_not_a_failure_when_the_install_worked() {
        assert_eq!(failure_text("boom"), "Could not update: boom");
        let kept = installed_not_reopened("0.6.0");
        assert_eq!(kept, "Updated to version 0.6.0. Close and reopen Settings.");
        assert_eq!(failure_text(&kept), kept);
    }

    #[test]
    fn update_refuses_what_it_cannot_install() {
        let r = release_with("0.3.0", &[]);
        assert!(run_update(kind::InstallKind::LinuxSource, &r, &mut |_| {}).is_err());
        // Assets missing for this system.
        assert!(run_update(kind::InstallKind::Windows, &r, &mut |_| {}).is_err());
        // A version that is not plain digits must not reach a folder name.
        let bad = release_with("../x", &WINDOWS_ASSETS);
        assert!(run_update(kind::InstallKind::Windows, &bad, &mut |_| {}).is_err());
    }

    /// Run by hand against tests/fake_release.sh (its header says how to start it):
    /// `ASCIIGLOW_UPDATE_API=... ASCIIGLOW_UPDATE_PREFIX=... cargo test -- --ignored fake_release`.
    /// Checks the fake release and downloads its .deb without installing anything.
    #[test]
    #[ignore = "needs tests/fake_release.sh running and the two ASCIIGLOW_UPDATE_* variables"]
    fn fake_release_end_to_end() {
        let release = check().expect("check() against the fake release");
        assert_eq!(release.version, "9.9.9");
        let (file, sha) = assets::pick(&release, Target::Deb).expect("the fake release lists a .deb and its .sha256");
        let dir = tempfile::tempdir().unwrap();
        let path = download::download_verified(&file, &sha, dir.path()).expect("download_verified");
        assert!(path.is_file());
        // download_verified already compared the hash; the file stays on disk for the caller.
        assert!(std::fs::metadata(&path).unwrap().len() > 0);
    }
}
