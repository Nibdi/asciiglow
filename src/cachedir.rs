//! The cache folder layout: prepared videos and the example clips each get a
//! sub-folder, the log and the pid/lock files stay at the top, and a short
//! README.txt says what is what.

use std::io;
use std::path::Path;

pub const README: &str = "ASCII Glow cache folder

prepared-videos  ASCII Glow's prepared copies of your videos. Safe to delete:
                 they are made again when needed. Settings > Advanced > Clear cache.
examples         The built-in example clips.
asciiglow.log    The log, a plain text file. Settings > Advanced > Open log.
";

/// Example clips earlier versions wrote at the top as H.264 .mp4 files.
const OLD_TOP_FILES: [&str; 4] = ["flower.mp4", "ink.mp4", "jellyfish.mp4", "example.mp4"];

/// Bring the folder to the current layout: make `prepared-videos` and
/// `examples`, remove the loose `*.vg` files and example clips that earlier
/// versions left at the top (they are made again where they belong), and write
/// README.txt when it is missing or different. Safe to call every start.
pub fn tidy(cache: &Path) -> io::Result<()> {
    std::fs::create_dir_all(cache.join("prepared-videos"))?;
    std::fs::create_dir_all(cache.join("examples"))?;
    for e in std::fs::read_dir(cache)?.flatten() {
        let path = e.path();
        let old_vg = path.extension().is_some_and(|x| x == "vg");
        let old_example = crate::example::EXAMPLES.iter().any(|ex| e.file_name() == ex.file) || OLD_TOP_FILES.iter().any(|f| e.file_name() == *f);
        if (old_vg || old_example) && path.is_file() {
            let _ = std::fs::remove_file(&path);
        }
    }
    let readme = cache.join("README.txt");
    if std::fs::read_to_string(&readme).ok().as_deref() != Some(README) {
        std::fs::write(&readme, README)?;
    }
    Ok(())
}

/// `tidy`, with a failure logged instead of returned (it is never fatal).
pub fn tidy_logged(cache: &Path) {
    if let Err(e) = tidy(cache) {
        eprintln!("could not tidy the cache folder {}: {e}", cache.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn tidy_moves_layout() {
        let d = tempfile::tempdir().unwrap();
        for f in ["a.vg", "flower.webm", "asciiglow.log", "x.pid"] {
            fs::write(d.path().join(f), "x").unwrap();
        }
        tidy(d.path()).unwrap();
        assert!(!d.path().join("a.vg").exists());
        assert!(!d.path().join("flower.webm").exists());
        assert!(d.path().join("prepared-videos").is_dir());
        assert!(d.path().join("examples").is_dir());
        assert!(d.path().join("asciiglow.log").exists());
        assert!(d.path().join("x.pid").exists());
        assert_eq!(fs::read_to_string(d.path().join("README.txt")).unwrap(), README);
    }

    #[test]
    fn tidy_removes_old_mp4_examples_at_top_only() {
        let d = tempfile::tempdir().unwrap();
        let old = ["flower.mp4", "ink.mp4", "jellyfish.mp4", "example.mp4"];
        for f in old.iter().chain(&["mine.mp4", "flower.mp4.bak"]) {
            fs::write(d.path().join(f), "x").unwrap();
        }
        // A folder by that name, and a nested copy, are not touched.
        fs::create_dir_all(d.path().join("sub")).unwrap();
        fs::write(d.path().join("sub/ink.mp4"), "x").unwrap();
        tidy(d.path()).unwrap();
        for f in old {
            assert!(!d.path().join(f).exists(), "{f} still there");
        }
        assert!(d.path().join("mine.mp4").exists());
        assert!(d.path().join("flower.mp4.bak").exists());
        assert!(d.path().join("sub/ink.mp4").exists());
    }

    #[test]
    fn tidy_is_idempotent() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.vg"), "x").unwrap();
        tidy(d.path()).unwrap();
        let list = |p: &std::path::Path| {
            let mut v: Vec<_> = fs::read_dir(p).unwrap().flatten().map(|e| e.file_name()).collect();
            v.sort();
            v
        };
        let first = list(d.path());
        tidy(d.path()).unwrap();
        assert_eq!(first, list(d.path()));
    }

    #[test]
    fn readme_text() {
        for s in ["prepared-videos", "safe to delete", "asciiglow.log"] {
            assert!(README.to_lowercase().contains(s), "{s}");
        }
    }
}
