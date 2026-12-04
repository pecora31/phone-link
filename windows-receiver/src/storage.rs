use anyhow::Result;
use chrono::Local;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Sanitize an incoming filename so it cannot escape the target directory
/// and avoids invalid Windows characters.
pub fn sanitize_filename(raw: &str) -> String {
    let just_name = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("file")
        .trim();

    let mut cleaned: String = just_name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();

    cleaned = cleaned.trim_matches([' ', '.']).to_string();
    if cleaned.is_empty() {
        let ts = Local::now().format("%Y%m%d_%H%M%S");
        return format!("phone_file_{ts}");
    }

    // Avoid reserved Windows device names
    let stem_upper = Path::new(&cleaned)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem_upper.as_str()) {
        cleaned = format!("file_{cleaned}");
    }

    cleaned
}

/// Reserve a unique path in `dir` for `filename` (e.g. `photo (1).jpg` if `photo.jpg` exists).
pub fn unique_destination(dir: &Path, raw_filename: &str) -> PathBuf {
    let safe = sanitize_filename(raw_filename);
    let candidate = dir.join(&safe);
    if !candidate.exists() {
        return candidate;
    }

    let path = Path::new(&safe);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = path.extension().and_then(|e| e.to_str());

    for i in 1..10_000 {
        let name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({i}).{e}"),
            _ => format!("{stem} ({i})"),
        };
        let next = dir.join(name);
        if !next.exists() {
            return next;
        }
    }

    let ts = Local::now().format("%Y%m%d_%H%M%S_%3f");
    dir.join(format!("{ts}_{safe}"))
}

pub fn is_supported_raster_image(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
    )
}

/// Remove cached clipboard files older than `max_age_days` so cache doesn't grow unbounded.
pub fn cleanup_old_cache(cache_dir: &Path, max_age_days: u64) -> Result<usize> {
    let mut removed = 0usize;
    let max_age = Duration::from_secs(max_age_days * 24 * 60 * 60);
    let now = SystemTime::now();

    let entries = match fs::read_dir(cache_dir) {
        Ok(e) => e,
        Err(_) => return Ok(0),
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                if let Ok(age) = now.duration_since(modified) {
                    if age > max_age && fs::remove_file(&path).is_ok() {
                        removed += 1;
                    }
                }
            }
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_blocks_traversal_and_invalid_chars() {
        assert_eq!(sanitize_filename("../../evil:name?.png"), "evil_name_.png");
        assert_eq!(sanitize_filename(r"C:\fakepath\video.mp4"), "video.mp4");
        assert_eq!(sanitize_filename("CON.txt"), "file_CON.txt");
    }

    #[test]
    fn unique_destination_avoids_overwrite() {
        let dir = std::env::temp_dir().join(format!("transfile_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let p1 = unique_destination(&dir, "photo.jpg");
        assert_eq!(p1.file_name().unwrap().to_str().unwrap(), "photo.jpg");
        fs::write(&p1, b"a").unwrap();

        let p2 = unique_destination(&dir, "photo.jpg");
        assert_eq!(p2.file_name().unwrap().to_str().unwrap(), "photo (1).jpg");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_raster_images() {
        assert!(is_supported_raster_image(Path::new("a/b/pic.JPG")));
        assert!(is_supported_raster_image(Path::new("pic.webp")));
        assert!(!is_supported_raster_image(Path::new("clip.mp4")));
    }
}
