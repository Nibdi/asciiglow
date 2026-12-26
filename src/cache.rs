//! Compressed cache of converted video grids, with least-recently-played eviction.

use crate::grid::{Frame, Grid, GridParams};
#[cfg(test)]
use crate::grid::Cell;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A converted video. Its frames stay compressed, each on its own, as a long
/// video would take gigabytes otherwise. Cloning shares them.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoGrids {
    pub fps: u32,
    pub too_big: bool,
    /// Zoomed to fill the screen width (zoom setting).
    pub zoomed: bool,
    cols: u32,
    rows: u32,
    frames: Arc<Vec<Vec<u8>>>,
}

/// Bytes per cell before compression: the letter (0 = empty) and its colour.
const CELL_BYTES: usize = 5;

/// One frame, compressed. The bytes are laid out letters first, then all red,
/// all green and all blue values, which packs best.
pub fn pack_frame(g: &Grid) -> io::Result<Vec<u8>> {
    let mut raw = Vec::with_capacity(g.cells.len() * CELL_BYTES);
    raw.extend(g.cells.iter().flat_map(|c| c.map_or(0, |c| c.glyph).to_le_bytes()));
    for channel in 0..3 {
        raw.extend(g.cells.iter().map(|c| c.map_or(0, |c| c.rgb[channel])));
    }
    zstd::bulk::compress(&raw, 3)
}

impl VideoGrids {
    /// `frames`: from `pack_frame`, all of `cols` x `rows` cells.
    pub fn new(fps: u32, (cols, rows): (u32, u32), frames: Vec<Vec<u8>>) -> VideoGrids {
        VideoGrids { fps, too_big: false, zoomed: false, cols, rows, frames: Arc::new(frames) }
    }

    #[cfg(test)]
    pub fn pack(fps: u32, frames: &[Grid]) -> VideoGrids {
        VideoGrids::new(fps, (frames[0].cols, frames[0].rows), frames.iter().map(|g| pack_frame(g).unwrap()).collect())
    }

    /// Number of frames.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Frame `i`, unpacked. None past the end or when its data is damaged.
    #[cfg(test)]
    pub fn frame(&self, i: usize) -> Option<Grid> {
        let mut f = Frame::default();
        Unpacker::default().unpack(self, i, &mut f).then(|| {
            let cells = f.glyphs.iter().zip(&f.rgb).map(|(&glyph, &[r, g, b, _])| (glyph != 0).then_some(Cell { glyph, rgb: [r, g, b] }));
            Grid { cols: self.cols, rows: self.rows, cells: cells.collect() }
        })
    }

    /// Bytes the frames take in memory.
    #[cfg(test)]
    fn packed_bytes(&self) -> usize {
        self.frames.iter().map(Vec::len).sum()
    }

    /// The cache file: a header of numbers, then each frame with its length before it.
    fn to_bytes(&self) -> Vec<u8> {
        let flags = self.too_big as u32 | (self.zoomed as u32) << 1;
        let mut out = MAGIC.to_vec();
        for v in [self.fps, self.cols, self.rows, flags, self.frames.len() as u32] {
            out.extend(v.to_le_bytes());
        }
        for f in self.frames.iter() {
            out.extend((f.len() as u32).to_le_bytes());
            out.extend(f);
        }
        out
    }

    /// None unless `data` is a whole file from `to_bytes`.
    fn from_bytes(data: &[u8]) -> Option<VideoGrids> {
        fn number(d: &mut &[u8]) -> Option<u32> {
            let (n, rest) = d.split_first_chunk()?;
            *d = rest;
            Some(u32::from_le_bytes(*n))
        }
        let mut d = data.strip_prefix(MAGIC)?;
        let (fps, cols, rows, flags) = (number(&mut d)?, number(&mut d)?, number(&mut d)?, number(&mut d)?);
        let mut frames = Vec::new();
        for _ in 0..number(&mut d)? {
            let len = number(&mut d)? as usize;
            let (frame, rest) = d.split_at_checked(len)?;
            frames.push(frame.to_vec());
            d = rest;
        }
        let v = VideoGrids { too_big: flags & 1 != 0, zoomed: flags & 2 != 0, ..VideoGrids::new(fps, (cols, rows), frames) };
        (d.is_empty() && Unpacker::default().unpack(&v, 0, &mut Frame::default())).then_some(v)
    }
}

/// Unpacks frames one after another, reusing its memory.
#[derive(Default)]
pub struct Unpacker {
    zstd: Option<zstd::bulk::Decompressor<'static>>,
    raw: Vec<u8>,
}

impl Unpacker {
    /// Put frame `i` of `v` in `out`. False, leaving `out` as it was, past the
    /// end or when the data is damaged.
    pub fn unpack(&mut self, v: &VideoGrids, i: usize, out: &mut Frame) -> bool {
        let n = v.cols as usize * v.rows as usize;
        let Some(packed) = v.frames.get(i) else { return false };
        if self.zstd.is_none() {
            self.zstd = zstd::bulk::Decompressor::new().ok();
        }
        let Some(zstd) = &mut self.zstd else { return false };
        self.raw.resize(n * CELL_BYTES, 0);
        if zstd.decompress_to_buffer(packed, &mut self.raw[..]).ok() != Some(n * CELL_BYTES) {
            return false;
        }
        let (glyphs, rgb) = self.raw.split_at(n * 2);
        let ((red, green), blue) = (rgb[..n * 2].split_at(n), &rgb[n * 2..]);
        out.glyphs.clear();
        out.glyphs.extend(glyphs.as_chunks().0.iter().map(|g| u16::from_le_bytes(*g)));
        out.rgb.clear();
        out.rgb.extend(red.iter().zip(green).zip(blue).map(|((r, g), b)| [*r, *g, *b, 0]));
        true
    }
}

const MAGIC: &[u8] = b"AGVG";

pub const CACHE_VERSION: u32 = 5;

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

/// Written to a temp file and renamed into place. The temp name is used once:
/// two monitors of the same size may store the same video at the same time.
pub fn store(dir: &Path, key: &str, v: &VideoGrids) -> io::Result<()> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{key}.{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let done = fs::write(&tmp, v.to_bytes()).and_then(|()| fs::rename(&tmp, file_for(dir, key)));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// A hit refreshes the file's mtime (marks it recently played). A corrupt
/// file is deleted and reported as a miss.
pub fn load(dir: &Path, key: &str) -> Option<VideoGrids> {
    let f = file_for(dir, key);
    let bytes = fs::read(&f).ok()?;
    match VideoGrids::from_bytes(&bytes) {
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

/// A temp file this old was left by a saver that ended while writing it.
const STALE_TMP: Duration = Duration::from_secs(3600);

/// Delete least recently played entries until the total is within `max_bytes`,
/// and temp files left behind.
pub fn evict(dir: &Path, max_bytes: u64) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let (rd, tmp): (Vec<_>, Vec<_>) = rd.flatten().partition(|e| e.path().extension().is_none_or(|x| x != "tmp"));
    for e in tmp {
        let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a > STALE_TMP) {
            let _ = fs::remove_file(e.path());
        }
    }
    let mut files: Vec<(SystemTime, u64, PathBuf)> = rd
        .into_iter()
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

    fn sample() -> VideoGrids {
        let a = Grid { cols: 2, rows: 1, cells: vec![Some(Cell { glyph: b'@' as u16, rgb: [1, 2, 3] }), None] };
        let b = Grid { cols: 2, rows: 1, cells: vec![None, Some(Cell { glyph: b'.' as u16, rgb: [9, 9, 9] })] };
        VideoGrids::pack(30, &[a, b])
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

    #[test]
    fn two_screens_can_store_the_same_video_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let store_many = || (0..300).filter_map(|_| store(dir.path(), "same", &sample()).err()).map(|e| e.to_string()).collect::<Vec<_>>();
        let errors = std::thread::scope(|s| {
            let other = s.spawn(store_many);
            let mut errors = store_many();
            errors.extend(other.join().unwrap());
            errors
        });
        assert_eq!(errors, Vec::<String>::new());
        assert_eq!(load(dir.path(), "same"), Some(sample()));
        // Nothing but the finished file is left.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn frames_come_back_as_they_were() {
        let a = Grid { cols: 2, rows: 1, cells: vec![Some(Cell { glyph: 0x28FF, rgb: [0, 255, 3] }), None] };
        let b = Grid { cols: 2, rows: 1, cells: vec![Some(Cell { glyph: b' ' as u16, rgb: [0, 0, 0] }), None] };
        let v = VideoGrids::pack(30, &[a.clone(), b.clone()]);
        assert_eq!((v.len(), v.frame(0), v.frame(1), v.frame(2)), (2, Some(a), Some(b), None));
    }

    #[test]
    fn a_video_in_memory_is_much_smaller_than_its_cells() {
        // 60 frames of a 286x72 grid with a moving gradient.
        let frame = |i: u32| Grid {
            cols: 286,
            rows: 72,
            cells: (0..286 * 72).map(|c| Some(Cell { glyph: b'#' as u16, rgb: [((c % 286 + i) / 4) as u8, (c / 286) as u8, 40] })).collect(),
        };
        let frames: Vec<Grid> = (0..60).map(frame).collect();
        let plain = 60 * 286 * 72 * std::mem::size_of::<Option<Cell>>();
        assert!(VideoGrids::pack(30, &frames).packed_bytes() * 4 < plain);
    }

    #[test]
    fn a_cut_off_file_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        store(dir.path(), "k", &sample()).unwrap();
        let f = dir.path().join("k.vg");
        let whole = fs::read(&f).unwrap();
        for len in [0, 4, 12, whole.len() - 1] {
            fs::write(&f, &whole[..len]).unwrap();
            assert_eq!(load(dir.path(), "k"), None, "{len} of {} bytes", whole.len());
            assert!(!f.exists());
        }
        fs::write(&f, [&whole[..], b"x"].concat()).unwrap();
        assert_eq!(load(dir.path(), "k"), None, "bytes after the end");
    }

    #[test]
    fn evict_clears_old_half_written_files() {
        let dir = tempfile::tempdir().unwrap();
        for (name, age) in [("cut.1-0.tmp", 7200), ("busy.1-1.tmp", 5)] {
            let f = fs::File::create(dir.path().join(name)).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        }
        evict(dir.path(), u64::MAX);
        assert!(!dir.path().join("cut.1-0.tmp").exists());
        assert!(dir.path().join("busy.1-1.tmp").exists());
    }
}
