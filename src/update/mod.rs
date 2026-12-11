//! Checks GitHub for a newer release of the app. The check runs curl, so no
//! HTTP client crate is needed; the answer is parsed with serde_json.

use std::path::Path;
use std::process::Command;

// The updater tasks that follow use all of this; until then parts are unused.
#[allow(dead_code)]
pub mod assets;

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
    Available(Release),
    Failed(String),
}

/// Turns a check result into the status shown in settings.
pub fn status_from(result: Result<Release, String>, current: &str) -> UpdateStatus {
    match result {
        Ok(release) if is_newer(&release.version, current) => UpdateStatus::Available(release),
        Ok(_) => UpdateStatus::Latest,
        Err(e) => UpdateStatus::Failed(e),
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

/// Asks GitHub for the latest release. Blocks until curl finishes (a few seconds at most).
pub fn check() -> Result<Release, String> {
    let mut cmd = Command::new("curl");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes up.
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd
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

/// How the Linux copy was installed: by a .deb or .rpm, or from source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LinuxInstall {
    Package,
    Source,
}

/// A package installs under /usr; install.sh puts the binary in the user's home.
pub fn linux_install(exe: &Path) -> LinuxInstall {
    if exe.starts_with("/usr/") {
        LinuxInstall::Package
    } else {
        LinuxInstall::Source
    }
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
    fn package_copy_is_detected_by_path() {
        assert_eq!(linux_install(Path::new("/usr/bin/asciiglow")), LinuxInstall::Package);
        assert_eq!(linux_install(Path::new("/home/neo/.local/bin/asciiglow")), LinuxInstall::Source);
    }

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

    #[test]
    fn statuses() {
        let r = Release { version: "0.3.0".into(), url: "u".into(), assets: vec![] };
        assert_eq!(status_from(Ok(r.clone()), "0.2.1"), UpdateStatus::Available(r));
        assert_eq!(
            status_from(Ok(Release { version: "0.2.0".into(), url: "u".into(), assets: vec![] }), "0.2.1"),
            UpdateStatus::Latest
        );
        assert_eq!(status_from(Err("x".into()), "0.2.1"), UpdateStatus::Failed("x".into()));
    }
}
