//! Downloads an update file and checks it against its published checksum.

use std::path::{Path, PathBuf};

use super::assets::{self, Asset};

/// The folder an update is downloaded into. Windows: %LOCALAPPDATA%\asciiglow\update\<version>.
/// Linux: a folder in the temp directory, readable by the root install step.
pub fn work_dir(version: &str) -> PathBuf {
    #[cfg(windows)]
    {
        crate::config::cache_dir().join("update").join(version)
    }
    #[cfg(not(windows))]
    {
        std::env::temp_dir().join(format!("asciiglow-update-{version}"))
    }
}

/// The effective user id out of the text of /proc/self/status: the second number on the
/// `Uid:` line (real, effective, saved, filesystem).
#[cfg(unix)]
fn parse_euid(status: &str) -> Option<u32> {
    let line = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// The effective user id of this process.
#[cfg(unix)]
pub fn effective_uid() -> Result<u32, String> {
    let status = std::fs::read_to_string("/proc/self/status").map_err(|e| format!("could not read the user id: {e}"))?;
    parse_euid(&status).ok_or_else(|| "could not read the user id".to_string())
}

/// Makes `dir` if needed. On Linux the folder is mode 0755 and must be ours: a folder
/// that someone else made first in the shared temp directory is refused.
fn make_dir(dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o755);
        builder.create(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        let meta = std::fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
        if !meta.is_dir() || meta.uid() != effective_uid()? {
            return Err(format!("{} is not a folder of yours", dir.display()));
        }
        // The umask may have made it 0700 (or the folder is older); the package
        // manager's own user must be able to read the file inside.
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).map_err(|e| format!("could not set up {}: {e}", dir.display()))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))
    }
}

/// Compares the file's SHA-256 with `expected`. A file that does not match is deleted.
pub fn verify_file(path: &Path, expected: &[u8; 32]) -> Result<(), String> {
    match assets::sha256_of(path) {
        Ok(actual) if &actual == expected => Ok(()),
        Ok(_) => {
            let _ = std::fs::remove_file(path);
            Err("the download did not match its checksum".to_string())
        }
        Err(e) => {
            let _ = std::fs::remove_file(path);
            Err(format!("could not read the download: {e}"))
        }
    }
}

const NOT_FROM_RELEASES: &str = "the download address is not from the project's releases";
const BAD_FILE_NAME: &str = "unexpected file name from GitHub";

fn from_releases(asset: &Asset) -> Result<(), String> {
    if assets::url_allowed(&asset.url, &assets::download_prefix()) {
        Ok(())
    } else {
        Err(NOT_FROM_RELEASES.to_string())
    }
}

/// The checks that come before anything is fetched: both addresses are release
/// downloads of this project and the file name is a plain name, not a path.
fn check_assets(asset: &Asset, sha: &Asset) -> Result<(), String> {
    from_releases(asset)?;
    from_releases(sha)?;
    if Path::new(&asset.name).file_name().is_none_or(|n| n != asset.name.as_str()) {
        return Err(BAD_FILE_NAME.to_string());
    }
    Ok(())
}

/// Only https, also across redirects. A debug build pointed at a local fake release
/// over plain http (the test setup) is the one exception.
fn proto_args(prefix: &str) -> &'static [&'static str] {
    if prefix.starts_with("http://") {
        &[]
    } else {
        &["--proto", "=https", "--proto-redir", "=https"]
    }
}

/// The message for a failed fetch: what failed, plus curl's own words when it said any.
fn fetch_failure(what: &str, stderr: &str) -> String {
    let detail = stderr.trim();
    if detail.is_empty() { what.to_string() } else { format!("{what} ({detail})") }
}

/// Downloads `asset` into `dir` and checks it against `sha`, the text of its `.sha256` file.
/// Both addresses must be release downloads of this project. Returns the file's path.
pub fn download_verified(asset: &Asset, sha: &Asset, dir: &Path) -> Result<PathBuf, String> {
    check_assets(asset, sha)?;
    let proto = proto_args(&assets::download_prefix());
    let out = super::curl()
        .args(["-fsSL", "--max-time", "60"])
        .args(proto)
        .arg(&sha.url)
        .output()
        .map_err(|_| "curl was not found".to_string())?;
    if !out.status.success() {
        return Err(fetch_failure("the checksum file could not be downloaded", &String::from_utf8_lossy(&out.stderr)));
    }
    let expected = assets::parse_sha256_file(&String::from_utf8_lossy(&out.stdout), &asset.name)?;

    make_dir(dir)?;
    let file = dir.join(&asset.name);
    let _ = std::fs::remove_file(&file);
    let status = super::curl()
        .args(["-fsSL", "--max-time", "300"])
        .args(proto)
        .arg("-o")
        .arg(&file)
        .arg(&asset.url)
        .output()
        .map_err(|_| "curl was not found".to_string())?;
    if !status.status.success() {
        let _ = std::fs::remove_file(&file);
        return Err(fetch_failure("the download failed", &String::from_utf8_lossy(&status.stderr)));
    }
    verify_file(&file, &expected)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).map_err(|e| e.to_string())?;
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::assets::Asset;
    use sha2::{Digest, Sha256};

    fn hash(bytes: &[u8]) -> [u8; 32] {
        Sha256::digest(bytes).into()
    }

    #[test]
    fn download_rejects_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("asciiglow-windows.zip");
        std::fs::write(&file, b"payload").unwrap();
        assert_eq!(verify_file(&file, &hash(b"other")), Err("the download did not match its checksum".to_string()));
        assert!(!file.exists(), "a file that fails its checksum must be deleted");
    }

    #[test]
    fn verify_accepts_a_match_and_keeps_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.deb");
        std::fs::write(&file, b"payload").unwrap();
        assert_eq!(verify_file(&file, &hash(b"payload")), Ok(()));
        assert!(file.exists());
    }

    fn asset(name: &str, url: &str) -> Asset {
        Asset { name: name.into(), url: url.into() }
    }

    const GOOD: &str = "https://github.com/Nibdi/asciiglow/releases/download/v9.9.9/asciiglow-windows.zip";

    #[test]
    fn download_refuses_urls_outside_the_releases() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["file:///etc/passwd", "https://evil.example/asciiglow-windows.zip", "http://github.com/Nibdi/asciiglow/releases/download/x",
            "https://github.com/Nibdi/asciiglow/releases/download/../../../evil/x",
            "https://github.com/Nibdi/asciiglow/releases/download/v9.9.9/%2E%2e/x",
        ] {
            let zip = asset("asciiglow-windows.zip", bad);
            let sha = asset("asciiglow-windows.zip.sha256", GOOD);
            assert_eq!(check_assets(&zip, &sha), Err(NOT_FROM_RELEASES.to_string()), "{bad}");
            assert_eq!(check_assets(&sha, &zip), Err(NOT_FROM_RELEASES.to_string()), "{bad}");
            // The same guard stands at the top of the download, before any fetch.
            assert_eq!(download_verified(&zip, &asset("asciiglow-windows.zip.sha256", GOOD), dir.path()), Err(NOT_FROM_RELEASES.to_string()));
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn download_refuses_a_name_that_is_a_path() {
        for name in ["../x.deb", "sub/x.deb", "..", ""] {
            let a = asset(name, GOOD);
            let s = asset("x.sha256", GOOD);
            assert_eq!(check_assets(&a, &s), Err(BAD_FILE_NAME.to_string()), "{name:?}");
        }
        assert_eq!(check_assets(&asset("a.deb", GOOD), &asset("a.deb.sha256", GOOD)), Ok(()));
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(download_verified(&asset("../x.deb", GOOD), &asset("../x.deb.sha256", GOOD), dir.path()), Err(BAD_FILE_NAME.to_string()));
    }

    #[test]
    fn fetch_failures_carry_curls_words() {
        assert_eq!(fetch_failure("the download failed", ""), "the download failed");
        assert_eq!(
            fetch_failure("the download failed", "curl: (22) The requested URL returned error: 404\n"),
            "the download failed (curl: (22) The requested URL returned error: 404)"
        );
    }

    #[test]
    fn downloads_are_https_only_except_a_local_test_release() {
        assert_eq!(proto_args("https://github.com/Nibdi/asciiglow/releases/download/"), ["--proto", "=https", "--proto-redir", "=https"]);
        assert!(proto_args("http://127.0.0.1:8000/").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn euid_is_read_from_the_status_text() {
        let status = "Name:\tx\nUmask:\t0022\nUid:\t1000\t1001\t1002\t1003\nGid:\t1\t2\t3\t4\n";
        assert_eq!(parse_euid(status), Some(1001));
        assert_eq!(parse_euid("Name:\tx\n"), None);
        assert_eq!(parse_euid("Uid:\t5\n"), None);
        // The real thing agrees with who owns a file this process just made.
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(effective_uid().unwrap(), std::fs::metadata(dir.path()).unwrap().uid());
    }

    #[cfg(unix)]
    #[test]
    fn work_folder_is_made_readable_for_everyone() {
        use std::os::unix::fs::PermissionsExt;
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("w");
        // A folder left over with a strict mode is opened up again.
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        make_dir(&dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o755);
    }

    #[test]
    fn work_dir_is_per_version() {
        let a = work_dir("0.6.0");
        assert_ne!(a, work_dir("0.6.1"));
        assert!(a.to_string_lossy().contains("0.6.0"));
        #[cfg(not(windows))]
        assert!(a.starts_with(std::env::temp_dir()));
    }
}
