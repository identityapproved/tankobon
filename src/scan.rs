use std::path::{Path, PathBuf};

use walkdir::WalkDir;

/// Image extensions tankobon will display, matched case-insensitively.
const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp"];

/// True if `path` has a supported image extension (case-insensitive).
fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| IMAGE_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Scan `root` (non-recursively, v0.1) for image files and return them in
/// natural sort order, so `page2` sorts before `page10`.
pub fn scan_images(root: &Path) -> Vec<PathBuf> {
    let mut images: Vec<PathBuf> = WalkDir::new(root)
        .max_depth(1)
        .into_iter()
        .filter_map(Result::ok)
        .map(|entry| entry.into_path())
        .filter(|path| path.is_file() && is_image(path))
        .collect();

    images.sort_by(|a, b| {
        let an = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let bn = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
        natord::compare(an, bn)
    });

    images
}
