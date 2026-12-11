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

/// Makes `dir` if needed. On Linux the folder is mode 0755 and must be ours: a folder
/// that someone else made first in the shared temp directory is refused.
fn make_dir(dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o755);
        builder.create(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        let meta = std::fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
        let me = std::fs::metadata("/proc/self").map_err(|e| e.to_string())?.uid();
        if !meta.is_dir() || meta.uid() != me {
            return Err(format!("{} is not a folder of yours", dir.display()));
        }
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

fn from_releases(asset: &Asset) -> Result<(), String> {
    if asset.url.starts_with(&assets::download_prefix()) {
        Ok(())
    } else {
        Err("the download address is not from the project's releases".to_string())
    }
}

/// Downloads `asset` into `dir` and checks it against `sha`, the text of its `.sha256` file.
/// Both addresses must be release downloads of this project. Returns the file's path.
pub fn download_verified(asset: &Asset, sha: &Asset, dir: &Path) -> Result<PathBuf, String> {
    from_releases(asset)?;
    from_releases(sha)?;
    if Path::new(&asset.name).file_name().is_none_or(|n| n != asset.name.as_str()) {
        return Err("unexpected file name from GitHub".to_string());
    }
    let out = super::curl()
        .args(["-fsSL", "--max-time", "60", &sha.url])
        .output()
        .map_err(|_| "curl was not found".to_string())?;
    if !out.status.success() {
        return Err("the checksum file could not be downloaded".to_string());
    }
    let expected = assets::parse_sha256_file(&String::from_utf8_lossy(&out.stdout), &asset.name)?;

    make_dir(dir)?;
    let file = dir.join(&asset.name);
    let _ = std::fs::remove_file(&file);
    let status = super::curl()
        .args(["-fsSL", "--max-time", "300", "-o"])
        .arg(&file)
        .arg(&asset.url)
        .output()
        .map_err(|_| "curl was not found".to_string())?;
    if !status.status.success() {
        let _ = std::fs::remove_file(&file);
        return Err("the download failed".to_string());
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

    #[test]
    fn download_refuses_urls_outside_the_releases() {
        let dir = tempfile::tempdir().unwrap();
        let asset = |name: &str, url: &str| Asset { name: name.into(), url: url.into() };
        let good = "https://github.com/Nibdi/asciiglow/releases/download/v9.9.9/asciiglow-windows.zip";
        for bad in ["file:///etc/passwd", "https://evil.example/asciiglow-windows.zip"] {
            let r = download_verified(&asset("asciiglow-windows.zip", bad), &asset("asciiglow-windows.zip.sha256", good), dir.path());
            assert!(r.is_err(), "{bad}");
            let r = download_verified(&asset("asciiglow-windows.zip", good), &asset("asciiglow-windows.zip.sha256", bad), dir.path());
            assert!(r.is_err(), "{bad}");
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn download_refuses_a_name_that_is_a_path() {
        let dir = tempfile::tempdir().unwrap();
        let url = "https://github.com/Nibdi/asciiglow/releases/download/v9.9.9/x";
        let a = Asset { name: "../x.deb".into(), url: url.into() };
        let s = Asset { name: "../x.deb.sha256".into(), url: url.into() };
        assert!(download_verified(&a, &s, dir.path()).is_err());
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
