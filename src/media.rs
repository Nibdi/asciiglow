//! Media folder scan.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaItem {
    pub path: PathBuf,
    pub kind: MediaKind,
}

pub fn kind_for(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" => Some(MediaKind::Image),
        "mp4" | "webm" | "mkv" | "mov" => Some(MediaKind::Video),
        _ => None,
    }
}

/// Non-recursive scan of supported files, hidden files skipped, sorted by path.
/// A missing or unreadable folder gives an empty list.
pub fn scan(folder: &Path) -> Vec<MediaItem> {
    let Ok(rd) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut items: Vec<MediaItem> = rd
        .flatten()
        // Follows links, so linked files play too.
        .filter(|e| std::fs::metadata(e.path()).is_ok_and(|m| m.is_file()))
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| {
            let path = e.path();
            kind_for(&path).map(|kind| MediaItem { path, kind })
        })
        .collect();
    items.sort_by(|a, b| a.path.cmp(&b.path));
    items
}

/// The folder's items, or the bundled examples when there are none, so the
/// screensaver never sits on a black screen.
pub fn with_fallback(items: Vec<MediaItem>, examples: &[PathBuf]) -> Vec<MediaItem> {
    if !items.is_empty() {
        return items;
    }
    examples.iter().map(|p| MediaItem { path: p.clone(), kind: MediaKind::Video }).collect()
}

/// Decode a picture, applying its EXIF orientation (phone photos).
pub fn load_image(path: &Path) -> Result<image::RgbImage, String> {
    use image::ImageDecoder;
    let decoder = image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(|e| e.to_string())?;
    let mut decoder = decoder;
    let orientation = decoder.orientation().map_err(|e| e.to_string())?;
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    Ok(img.to_rgb8())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A 20x10 JPEG with an EXIF APP1 segment saying "rotate 90 CW" (orientation 6).
    fn rotated_jpeg(path: &Path) {
        let img = image::RgbImage::from_pixel(20, 10, image::Rgb([200, 50, 50]));
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpg).encode_image(&img).unwrap();
        let tiff: Vec<u8> = [
            b"MM\0*".as_slice(), &[0, 0, 0, 8], // header, IFD at 8
            &[0, 1],                            // 1 entry
            &[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0], // Orientation SHORT 1 = 6
            &[0, 0, 0, 0],                      // no next IFD
        ].concat();
        let payload = [b"Exif\0\0".as_slice(), &tiff].concat();
        let len = (payload.len() + 2) as u16;
        let app1 = [&[0xFF, 0xE1], &len.to_be_bytes()[..], &payload].concat();
        let out = [&jpg[..2], &app1[..], &jpg[2..]].concat();
        fs::write(path, out).unwrap();
    }

    #[test]
    fn exif_orientation_is_applied() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("phone.jpg");
        rotated_jpeg(&p);
        let img = load_image(&p).unwrap();
        assert_eq!((img.width(), img.height()), (10, 20));
    }

    #[test]
    fn load_image_bad_file_errs() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bad.png");
        fs::write(&p, "nope").unwrap();
        assert!(load_image(&p).is_err());
    }

    #[test]
    fn kind_by_extension_case_insensitive() {
        assert_eq!(kind_for(Path::new("a.PNG")), Some(MediaKind::Image));
        assert_eq!(kind_for(Path::new("b.Mp4")), Some(MediaKind::Video));
        assert_eq!(kind_for(Path::new("c.txt")), None);
        assert_eq!(kind_for(Path::new("noext")), None);
    }

    #[test]
    fn scan_missing_folder_is_empty() {
        assert_eq!(scan(Path::new("/nonexistent/x")), vec![]);
    }

    #[test]
    fn scan_filters_and_sorts() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        for f in ["b.mp4", "a.png", ".hidden.png", "notes.txt"] {
            fs::write(d.join(f), b"x").unwrap();
        }
        fs::create_dir(d.join("subdir")).unwrap();
        assert_eq!(
            scan(d),
            vec![
                MediaItem { path: d.join("a.png"), kind: MediaKind::Image },
                MediaItem { path: d.join("b.mp4"), kind: MediaKind::Video },
            ]
        );
    }

    #[test]
    fn empty_folder_falls_back_to_examples() {
        let ex = vec![PathBuf::from("/cache/flower.mp4"), PathBuf::from("/cache/ink.mp4")];
        let got = with_fallback(Vec::new(), &ex);
        assert_eq!(
            got,
            vec![
                MediaItem { path: ex[0].clone(), kind: MediaKind::Video },
                MediaItem { path: ex[1].clone(), kind: MediaKind::Video },
            ]
        );
        let own = vec![MediaItem { path: "/m/a.png".into(), kind: MediaKind::Image }];
        assert_eq!(with_fallback(own.clone(), &ex), own);
        assert!(with_fallback(Vec::new(), &[]).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn scan_follows_links_to_files() {
        use std::os::unix::fs::symlink;
        let (dir, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(elsewhere.path().join("real.mp4"), b"x").unwrap();
        symlink(elsewhere.path().join("real.mp4"), dir.path().join("a.mp4")).unwrap();
        symlink(elsewhere.path().join("gone.mp4"), dir.path().join("broken.mp4")).unwrap();
        symlink(elsewhere.path(), dir.path().join("folder.mp4")).unwrap();
        assert_eq!(scan(dir.path()), vec![MediaItem { path: dir.path().join("a.mp4"), kind: MediaKind::Video }]);
    }
}
