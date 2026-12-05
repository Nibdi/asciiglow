//! Compressed cache of converted video grids, with least-recently-played eviction.

use crate::grid::{Grid, GridParams};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoGrids {
    pub fps: u32,
    pub frames: Vec<Grid>,
    pub too_big: bool,
    /// Zoomed to fill the screen width (zoom setting).
    pub zoomed: bool,
}

pub const CACHE_VERSION: u32 = 4;

pub fn cache_key(path: &Path, size: u64, mtime_secs: i64, p_hash: u64) -> String {
    let mut h = DefaultHasher::new();
    CACHE_VERSION.hash(&mut h);
    path.hash(&mut h);
    size.hash(&mut h);
    mtime_secs.hash(&mut h);
    p_hash.hash(&mut h);
    format!("{:016x}", h.finish())
}

pub fn params_hash(p: &GridParams, max_video_secs: f32, video_fps: u32) -> u64 {
    let mut h = DefaultHasher::new();
    (p.cols, p.rows, p.box_w, p.box_h).hash(&mut h);
    p.ramp.hash(&mut h);
    for f in [p.threshold, p.coverage_limit, p.too_big_scale, p.edge_margin, p.fade_width, max_video_secs] {
        f.to_bits().hash(&mut h);
    }
    video_fps.hash(&mut h);
    p.zoom.hash(&mut h);
    p.zoom_edge.to_bits().hash(&mut h);
    p.braille.hash(&mut h);
    h.finish()
}

pub fn key_for_file(path: &Path, p_hash: u64) -> io::Result<String> {
    let m = fs::metadata(path)?;
    let mtime = m
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Ok(cache_key(path, m.len(), mtime, p_hash))
}

fn file_for(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.vg"))
}

/// bincode, then zstd level 3, written to a temp file and renamed into place.
pub fn store(dir: &Path, key: &str, v: &VideoGrids) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let raw = bincode::serialize(v).map_err(io::Error::other)?;
    let packed = zstd::encode_all(&raw[..], 3)?;
    let tmp = dir.join(format!("{key}.tmp"));
    fs::write(&tmp, packed)?;
    fs::rename(&tmp, file_for(dir, key))
}

/// A hit refreshes the file's mtime (marks it recently played). A corrupt
/// file is deleted and reported as a miss.
pub fn load(dir: &Path, key: &str) -> Option<VideoGrids> {
    let f = file_for(dir, key);
    let bytes = fs::read(&f).ok()?;
    let decoded = zstd::decode_all(&bytes[..])
        .ok()
        .and_then(|raw| bincode::deserialize::<VideoGrids>(&raw).ok());
    match decoded {
        Some(v) => {
            if let Ok(file) = fs::File::options().write(true).open(&f) {
                let _ = file.set_modified(SystemTime::now());
            }
            Some(v)
        }
        None => {
            eprintln!("cache {}: unreadable, removing", f.display());
            let _ = fs::remove_file(&f);
            None
        }
    }
}

/// Delete least recently played entries until the total is within `max_bytes`.
pub fn evict(dir: &Path, max_bytes: u64) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "vg"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    files.sort_by_key(|f| f.0);
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (_, len, path) in files {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Cell;
    use std::fs;
    use std::time::{Duration, SystemTime};

    fn sample() -> VideoGrids {
        let a = Grid { cols: 2, rows: 1, cells: vec![Some(Cell { glyph: b'@' as u16, rgb: [1, 2, 3] }), None] };
        let b = Grid { cols: 2, rows: 1, cells: vec![None, Some(Cell { glyph: b'.' as u16, rgb: [9, 9, 9] })] };
        VideoGrids { fps: 30, frames: vec![a, b], too_big: false, zoomed: false }
    }

    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        store(dir.path(), "k1", &sample()).unwrap();
        assert_eq!(load(dir.path(), "k1"), Some(sample()));
    }

    #[test]
    fn key_changes_with_mtime_and_params() {
        let p = Path::new("/a/b.mp4");
        let base = cache_key(p, 100, 5, 7);
        assert_eq!(base, cache_key(p, 100, 5, 7));
        assert_ne!(base, cache_key(p, 100, 6, 7));
        assert_ne!(base, cache_key(p, 100, 5, 8));
    }

    #[test]
    fn braille_changes_params_hash() {
        let p = GridParams::from_config(&crate::config::Config::default(), 1920, 1080);
        let b = GridParams { braille: true, ..p.clone() };
        assert_ne!(params_hash(&p, 60.0, 30), params_hash(&b, 60.0, 30));
    }

    #[test]
    fn corrupt_file_is_miss_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("bad.vg");
        fs::write(&f, b"garbage garbage").unwrap();
        assert_eq!(load(dir.path(), "bad"), None);
        assert!(!f.exists());
    }

    #[test]
    fn evict_removes_oldest_first() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        for (name, age) in [("old", 300), ("mid", 200), ("new", 100)] {
            store(dir.path(), name, &sample()).unwrap();
            let f = fs::File::options().write(true).open(dir.path().join(format!("{name}.vg"))).unwrap();
            f.set_modified(now - Duration::from_secs(age)).unwrap();
        }
        let one = fs::metadata(dir.path().join("new.vg")).unwrap().len();
        evict(dir.path(), one * 2);
        assert!(!dir.path().join("old.vg").exists());
        assert!(dir.path().join("mid.vg").exists());
        assert!(dir.path().join("new.vg").exists());
    }
}
