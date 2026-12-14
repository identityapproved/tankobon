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
        let dirs = self.dirs.iter().map(|p| (p, EntryKind::Dir));
        let images = self.images.iter().map(|p| (p, EntryKind::Image));
        dirs.chain(images)
            .map(|(path, kind)| Entry {
                path: path.clone(),
                kind,
            })
            .collect()
    }
}

/// The final path component as UTF-8, if there is one and it is valid.
pub fn file_name(path: &Path) -> Option<&str> {
    path.file_name().and_then(|n| n.to_str())
}

/// True if `path` has a supported image extension (case-insensitive).
fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| IMAGE_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// True if a directory entry's name begins with a dot (hidden).
fn is_hidden(path: &Path) -> bool {
    file_name(path).is_some_and(|n| n.starts_with('.'))
}

/// Natural-sort comparison on file names, so `page2` sorts before `page10`.
fn by_name(a: &Path, b: &Path) -> std::cmp::Ordering {
    natord::compare(file_name(a).unwrap_or(""), file_name(b).unwrap_or(""))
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

#[cfg(test)]
pub(crate) mod fixture {
    use std::fs;
    use std::path::PathBuf;

    /// Fresh directory under the system temp dir holding `dirs` and empty
    /// `files`.
    pub(crate) fn tree(name: &str, dirs: &[&str], files: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("tankobon-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in dirs {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in files {
            fs::write(root.join(f), b"").unwrap();
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::tree;
    use super::*;
    use std::fs;

    #[test]
    fn scan_sorts_naturally_skips_hidden_and_non_images() {
        let root = tree(
            "scan",
            &["vol10", "vol2", ".hidden"],
            &["p10.JPG", "p2.png", "notes.txt", ".x.png", "noext"],
        );
        let listing = scan_dir(&root);
        let names = |v: &[PathBuf]| -> Vec<String> {
            v.iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(names(&listing.dirs), ["vol2", "vol10"]);
        assert_eq!(names(&listing.images), ["p2.png", "p10.JPG"]);
        let rows: Vec<(String, EntryKind)> = listing
            .entries()
            .into_iter()
            .map(|e| {
                (
                    e.path.file_name().unwrap().to_string_lossy().into_owned(),
                    e.kind,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("vol2".to_string(), EntryKind::Dir),
                ("vol10".to_string(), EntryKind::Dir),
                ("p2.png".to_string(), EntryKind::Image),
                ("p10.JPG".to_string(), EntryKind::Image),
            ]
        );
        let _ = fs::remove_dir_all(&root);
    }
}
