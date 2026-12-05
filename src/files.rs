//! The cache and log files: sizes, clearing, and opening in the default app.

use std::io;
use std::path::Path;
use std::process::Command;

/// Total size of the files directly inside `dir`; 0 when it is missing.
pub fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum())
        .unwrap_or(0)
}

/// Size of one file; 0 when it is missing.
pub fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Delete the `*.vg` files in `dir` and nothing else. Returns the bytes freed;
/// a missing folder has nothing to clear.
pub fn clear_prepared(dir: &Path) -> io::Result<u64> {
    let entries = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut freed = 0;
    for e in entries.flatten() {
        let path = e.path();
        if path.extension().is_some_and(|x| x == "vg") && path.is_file() {
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            std::fs::remove_file(&path)?;
            freed += len;
        }
    }
    Ok(freed)
}

/// Empty the log but keep the file. Running processes append to it, so their
/// next lines land at the new end.
pub fn clear_log(file: &Path) -> io::Result<()> {
    match std::fs::OpenOptions::new().write(true).open(file) {
        Ok(f) => f.set_len(0),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Opens `path` in the default app. Spawns only; does not wait for it.
pub fn open_file(path: &Path) -> Result<(), String> {
    let program = if cfg!(windows) { "explorer.exe" } else { "xdg-open" };
    Command::new(program)
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open {program}: {e}"))
}

/// A size for people: "512 B", "4 KB", "217 MB", "1.2 GB".
pub fn human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.0} MB", b / (KB * KB))
    } else {
        format!("{:.1} GB", b / (KB * KB * KB))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("asciiglow-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn clear_prepared_keeps_other_files() {
        let d = temp("prepared");
        std::fs::write(d.join("a.vg"), vec![0u8; 100]).unwrap();
        std::fs::write(d.join("b.vg"), vec![0u8; 250]).unwrap();
        std::fs::write(d.join("keep.mp4"), vec![0u8; 999]).unwrap();
        assert_eq!(clear_prepared(&d).unwrap(), 350);
        assert!(!d.join("a.vg").exists() && !d.join("b.vg").exists());
        assert!(d.join("keep.mp4").exists());
        assert_eq!(dir_size(&d), 999);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn clear_prepared_of_a_missing_folder_is_ok() {
        assert_eq!(clear_prepared(Path::new("/nonexistent/asciiglow-test")).unwrap(), 0);
    }

    #[test]
    fn file_size_reads_a_file_and_defaults_to_zero() {
        let d = temp("filesize");
        std::fs::write(d.join("x.log"), vec![0u8; 321]).unwrap();
        assert_eq!(file_size(&d.join("x.log")), 321);
        assert_eq!(file_size(&d.join("missing.log")), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn dir_size_of_a_missing_folder_is_zero() {
        assert_eq!(dir_size(Path::new("/nonexistent/asciiglow-test")), 0);
    }

    #[test]
    fn clear_log_empties_but_keeps_the_file() {
        let d = temp("log");
        let f = d.join("asciiglow.log");
        std::fs::write(&f, "lines\n").unwrap();
        clear_log(&f).unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().len(), 0);
        clear_log(&d.join("missing.log")).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn human_units() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(4096), "4 KB");
        assert_eq!(human(217 * 1024 * 1024), "217 MB");
        assert_eq!(human(1288490188), "1.2 GB");
    }
}
