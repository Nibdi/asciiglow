//! The built-in example clips: the settings preview plays one of them, and the
//! screensaver plays all of them when the media folder is empty.

use std::io;
use std::path::{Path, PathBuf};

pub struct Example {
    /// Button label in the settings window.
    pub name: &'static str,
    /// File name in the cache folder.
    pub file: &'static str,
    /// Who made the clip (see assets/CREDITS.md).
    pub credit: &'static str,
    pub bytes: &'static [u8],
}

/// All from Pexels, re-encoded small (see assets/CREDITS.md).
pub const EXAMPLES: [Example; 3] = [
    Example { name: "Flower", file: "flower.webm", credit: "Ross Harrison, Pexels", bytes: include_bytes!("../assets/examples/flower.webm") },
    Example { name: "Jellyfish", file: "jellyfish.webm", credit: "Magda Ehlers, Pexels", bytes: include_bytes!("../assets/examples/jellyfish.webm") },
    Example { name: "Ink", file: "ink.webm", credit: "cottonbro studio, Pexels", bytes: include_bytes!("../assets/examples/ink.webm") },
];

/// Write one example to `dir` unless an identical-size copy is there.
pub fn ensure_example(dir: &Path, ex: &Example) -> io::Result<PathBuf> {
    let path = dir.join(ex.file);
    let same = std::fs::metadata(&path).map(|m| m.len() as usize == ex.bytes.len()).unwrap_or(false);
    if !same {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{}.tmp", ex.file));
        std::fs::write(&tmp, ex.bytes)?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(path)
}

/// Earlier versions wrote the examples as H.264 .mp4 files (which Fedora's
/// ffmpeg cannot play); they are no longer used.
const OLD_FILES: [&str; 3] = ["flower.mp4", "jellyfish.mp4", "ink.mp4"];

/// Write every example; ones that fail are left out (and logged).
pub fn ensure_examples(dir: &Path) -> Vec<PathBuf> {
    for old in OLD_FILES {
        let _ = std::fs::remove_file(dir.join(old));
    }
    EXAMPLES
        .iter()
        .filter_map(|ex| match ensure_example(dir, ex) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("could not write the example clip {}: {e}", ex.file);
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, SystemTime};

    #[test]
    fn writes_all_examples() {
        let d = tempfile::tempdir().unwrap();
        let paths = ensure_examples(&d.path().join("sub"));
        assert_eq!(paths.len(), EXAMPLES.len());
        for (p, ex) in paths.iter().zip(EXAMPLES.iter()) {
            assert_eq!(p.file_name().unwrap().to_str().unwrap(), ex.file);
            assert_eq!(fs::metadata(p).unwrap().len() as usize, ex.bytes.len());
        }
    }

    #[test]
    fn every_example_converts() {
        let d = tempfile::tempdir().unwrap();
        for p in ensure_examples(d.path()) {
            let grids = crate::video::convert_video(&p, &crate::video::tests::params(), 2.0, 10).unwrap();
            assert!(grids.len() > 0, "{}", p.display());
        }
    }

    #[test]
    fn removes_old_mp4_copies() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("flower.mp4"), "old").unwrap();
        ensure_examples(d.path());
        assert!(!d.path().join("flower.mp4").exists());
    }

    #[test]
    fn rewrites_when_size_differs() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(EXAMPLES[0].file), "x").unwrap();
        let p = ensure_example(d.path(), &EXAMPLES[0]).unwrap();
        assert_eq!(fs::metadata(&p).unwrap().len() as usize, EXAMPLES[0].bytes.len());
    }

    #[test]
    fn keeps_when_same_size() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(EXAMPLES[1].file);
        fs::write(&f, EXAMPLES[1].bytes).unwrap();
        let old = SystemTime::now() - Duration::from_secs(1000);
        fs::File::options().write(true).open(&f).unwrap().set_modified(old).unwrap();
        ensure_example(d.path(), &EXAMPLES[1]).unwrap();
        assert_eq!(fs::metadata(&f).unwrap().modified().unwrap(), old);
    }
}
