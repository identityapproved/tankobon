use std::path::{Path, PathBuf};

use walkdir::WalkDir;

/// Image extensions tankobon will display, matched case-insensitively.
const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp"];

/// Whether a browse entry is a subdirectory or a viewable image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Dir,
    Image,
}

/// One row in a Browse/Setup listing.
#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub kind: EntryKind,
}

/// A directory's contents split into subdirectories and image files, each
/// already in natural sort order.
#[derive(Debug, Default)]
pub struct Listing {
    pub dirs: Vec<PathBuf>,
    pub images: Vec<PathBuf>,
}

impl Listing {
    /// Flattened browse rows: directories first, then images.
    pub fn entries(&self) -> Vec<Entry> {
        let dirs = self.dirs.iter().map(|p| Entry {
            path: p.clone(),
            kind: EntryKind::Dir,
        });
        let images = self.images.iter().map(|p| Entry {
            path: p.clone(),
            kind: EntryKind::Image,
        });
        dirs.chain(images).collect()
    }
}

/// True if `path` has a supported image extension (case-insensitive).
fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| IMAGE_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// True if a directory entry's name begins with a dot (hidden).
fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.starts_with('.'))
        .unwrap_or(false)
}

/// Natural-sort comparison on file names, so `page2` sorts before `page10`.
fn by_name(a: &Path, b: &Path) -> std::cmp::Ordering {
    let an = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let bn = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
    natord::compare(an, bn)
}

/// Scan `dir` (non-recursively) into its subdirectories and image files,
/// skipping hidden entries, each list naturally sorted.
pub fn scan_dir(dir: &Path) -> Listing {
    let mut dirs = Vec::new();
    let mut images = Vec::new();

    for entry in WalkDir::new(dir)
        .min_depth(1)
        .max_depth(1)
        .into_iter()
        .filter_map(Result::ok)
    {
        let path = entry.into_path();
        if is_hidden(&path) {
            continue;
        }
        if path.is_dir() {
            dirs.push(path);
        } else if path.is_file() && is_image(&path) {
            images.push(path);
        }
    }

    dirs.sort_by(|a, b| by_name(a, b));
    images.sort_by(|a, b| by_name(a, b));

    Listing { dirs, images }
}
