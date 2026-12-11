//! Release assets for the in-app updater: which file to download for this
//! system, how to read its checksum, and where downloads may come from.

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::Release;

const RELEASE_API: &str = "https://api.github.com/repos/Nibdi/asciiglow/releases/latest";

/// Downloads are only accepted from this release folder of the repo.
const DOWNLOAD_PREFIX: &str = "https://github.com/Nibdi/asciiglow/releases/download/";

/// One file attached to a release.
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
}

/// The kind of update file this system needs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Windows,
    Deb,
    Rpm,
}

/// The release API address. Debug builds can override it with ASCIIGLOW_UPDATE_API for tests.
pub fn api_url() -> String {
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("ASCIIGLOW_UPDATE_API") {
        return url;
    }
    RELEASE_API.to_string()
}

/// Where asset URLs must start. Debug builds can override it with ASCIIGLOW_UPDATE_PREFIX for tests.
pub fn download_prefix() -> String {
    #[cfg(debug_assertions)]
    if let Ok(prefix) = std::env::var("ASCIIGLOW_UPDATE_PREFIX") {
        return prefix;
    }
    DOWNLOAD_PREFIX.to_string()
}

/// True when `url` starts with `prefix` and nothing after it climbs out of that folder
/// (`..`, also written `%2e%2e` in any case).
pub fn url_allowed(url: &str, prefix: &str) -> bool {
    let Some(rest) = url.strip_prefix(prefix) else {
        return false;
    };
    !rest.to_ascii_lowercase().replace("%2e", ".").contains("..")
}

/// Reads `assets[]` from the release JSON, dropping any file whose URL does not start with `prefix`
/// (callers pass `download_prefix()`).
pub fn parse_assets(value: &serde_json::Value, prefix: &str) -> Vec<Asset> {
    let Some(list) = value.get("assets").and_then(|a| a.as_array()) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?;
            let url = a.get("browser_download_url")?.as_str()?;
            url_allowed(url, prefix)
                .then(|| Asset { name: name.to_string(), url: url.to_string() })
        })
        .collect()
}

/// The update file for `target` and its `.sha256`. None when either is missing.
pub fn pick(release: &Release, target: Target) -> Option<(Asset, Asset)> {
    let wanted = |name: &str| match target {
        Target::Windows => name == "asciiglow-windows.zip",
        Target::Deb => name.starts_with("asciiglow_") && name.ends_with("_amd64.deb"),
        Target::Rpm => name.starts_with("asciiglow-") && name.ends_with(".x86_64.rpm"),
    };
    let file = release.assets.iter().find(|a| wanted(&a.name))?;
    let sha_name = format!("{}.sha256", file.name);
    let sha = release.assets.iter().find(|a| a.name == sha_name)?;
    Some((file.clone(), sha.clone()))
}

/// Reads a `sha256sum` file ("<64 hex>  <name>") and returns the hash listed for `name`.
pub fn parse_sha256_file(text: &str, name: &str) -> Result<[u8; 32], String> {
    for line in text.lines() {
        let Some((hex, rest)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        if rest.trim().trim_start_matches('*') != name {
            continue;
        }
        return decode_hex(hex).ok_or_else(|| "the checksum file is not valid".to_string());
    }
    Err("the checksum file does not list this download".to_string())
}

/// Decodes exactly 64 hex digits.
fn decode_hex(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// The SHA-256 of a file, read in chunks.
pub fn sha256_of(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::Release;

    const PREFIX: &str = "https://github.com/Nibdi/asciiglow/releases/download/v0.6.0/";
    const HEX: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn asset(name: &str) -> Asset {
        Asset { name: name.into(), url: format!("{PREFIX}{name}") }
    }

    fn release(names: &[&str]) -> Release {
        Release {
            version: "0.6.0".into(),
            url: "https://github.com/Nibdi/asciiglow/releases/tag/v0.6.0".into(),
            assets: names.iter().map(|n| asset(n)).collect(),
        }
    }

    #[test]
    fn pick_windows_needs_zip_and_sha() {
        assert_eq!(pick(&release(&["asciiglow-windows.zip"]), Target::Windows), None);
        let both = release(&["asciiglow-windows.zip", "asciiglow-windows.zip.sha256"]);
        assert_eq!(
            pick(&both, Target::Windows),
            Some((asset("asciiglow-windows.zip"), asset("asciiglow-windows.zip.sha256")))
        );
    }

    #[test]
    fn pick_deb_and_rpm_by_suffix() {
        let r = release(&[
            "asciiglow_0.6.0-1_amd64.deb",
            "asciiglow_0.6.0-1_amd64.deb.sha256",
            "asciiglow-0.6.0-1.x86_64.rpm",
            "asciiglow-0.6.0-1.x86_64.rpm.sha256",
            "asciiglow-windows.zip",
        ]);
        let (deb, deb_sha) = pick(&r, Target::Deb).unwrap();
        assert_eq!(deb.name, "asciiglow_0.6.0-1_amd64.deb");
        assert_eq!(deb_sha.name, "asciiglow_0.6.0-1_amd64.deb.sha256");
        let (rpm, rpm_sha) = pick(&r, Target::Rpm).unwrap();
        assert_eq!(rpm.name, "asciiglow-0.6.0-1.x86_64.rpm");
        assert_eq!(rpm_sha.name, "asciiglow-0.6.0-1.x86_64.rpm.sha256");
        assert_eq!(pick(&r, Target::Windows), None);
    }

    #[test]
    fn pick_rejects_other_architectures_and_source_rpms() {
        let r = release(&[
            "asciiglow_0.6.0-1_arm64.deb",
            "asciiglow_0.6.0-1_arm64.deb.sha256",
            "asciiglow-0.6.0-1.src.rpm",
            "asciiglow-0.6.0-1.src.rpm.sha256",
        ]);
        assert_eq!(pick(&r, Target::Deb), None);
        assert_eq!(pick(&r, Target::Rpm), None);
    }

    #[test]
    fn foreign_url_dropped() {
        let json = r#"{"tag_name":"v0.6.0",
            "html_url":"https://github.com/Nibdi/asciiglow/releases/tag/v0.6.0",
            "assets":[
              {"name":"asciiglow-windows.zip","browser_download_url":"https://evil.example/asciiglow-windows.zip"},
              {"name":"asciiglow-windows.zip.sha256","browser_download_url":"https://github.com/Nibdi/asciiglow/releases/download/v0.6.0/asciiglow-windows.zip.sha256"}
            ]}"#;
        let value: serde_json::Value = serde_json::from_str(json).unwrap();
        let assets = parse_assets(&value, "https://github.com/Nibdi/asciiglow/releases/download/");
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].name, "asciiglow-windows.zip.sha256");
    }

    #[test]
    fn urls_that_climb_out_of_the_folder_are_refused() {
        let prefix = "https://github.com/Nibdi/asciiglow/releases/download/";
        assert!(url_allowed(&format!("{prefix}v0.6.0/a.deb"), prefix));
        assert!(url_allowed(&format!("{prefix}v0.6.0/a.b.deb"), prefix));
        assert!(!url_allowed("https://evil.example/a.deb", prefix));
        for tail in ["../x", "v0.6.0/../../x", "v0.6.0/%2e%2e/x", "v0.6.0/%2E%2E/x", "v0.6.0/.%2e/x", "v0.6.0/%2e./x", "v0.6.0/a..deb"] {
            assert!(!url_allowed(&format!("{prefix}{tail}"), prefix), "{tail}");
        }
        let json = format!(
            r#"{{"assets":[
              {{"name":"a","browser_download_url":"{prefix}v0.6.0/../../../evil/a"}},
              {{"name":"b","browser_download_url":"{prefix}v0.6.0/%2E%2E/b"}},
              {{"name":"c","browser_download_url":"{prefix}v0.6.0/c"}}]}}"#
        );
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let names: Vec<_> = parse_assets(&value, prefix).into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["c"]);
    }

    #[test]
    fn sha_file_parse() {
        let ok = format!("{HEX}  asciiglow-windows.zip\n");
        let bytes = parse_sha256_file(&ok, "asciiglow-windows.zip").unwrap();
        assert_eq!(bytes[0], 0xba);
        assert_eq!(bytes[31], 0xad);
        assert!(parse_sha256_file(&ok, "other.zip").is_err());
        assert!(parse_sha256_file("abcd  asciiglow-windows.zip\n", "asciiglow-windows.zip").is_err());
        assert!(parse_sha256_file("", "asciiglow-windows.zip").is_err());
        // 64 chars, but "+f" is not hex (from_str_radix would accept "+f").
        let plus = format!("+f{}", &HEX[2..]);
        assert_eq!(plus.len(), 64);
        assert!(parse_sha256_file(&format!("{plus}  x\n"), "x").is_err());
    }

    #[test]
    fn sha_file_from_real_sha256sum_output() {
        // tests/fixtures/sample.deb.sha256 is the real `sha256sum` output, made inside the file's folder.
        let text = include_str!("../../tests/fixtures/sample.deb.sha256");
        let got = parse_sha256_file(text, "asciiglow_0.6.0-1_amd64.deb").unwrap();
        let want = "475d65507f401b02b5eacc40b17b17405cbbb76c54afd7dbfd974fc19beaa935";
        let hex: String = got.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, want);
    }

    #[test]
    fn sha256_of_known_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("abc.txt");
        std::fs::write(&path, b"abc").unwrap();
        let got = sha256_of(&path).unwrap();
        assert_eq!(parse_sha256_file(&format!("{HEX}  x\n"), "x").unwrap(), got);
    }
}
