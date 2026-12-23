use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::state;

/// A spot kept on purpose: one page, or a whole volume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub dir: PathBuf,
    /// 0-based page; `None` marks the volume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
}

impl Bookmark {
    /// Short tag: `p.12` or `volume`.
    pub fn mark(&self) -> String {
        self.page
            .map_or_else(|| "volume".to_string(), |p| format!("p.{}", p + 1))
    }
}

/// Bookmarks, newest first, stored as TOML at
/// `$XDG_STATE_HOME/tankobon/bookmarks.toml`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Bookmarks {
    #[serde(default)]
    bookmarks: Vec<Bookmark>,
    /// File to save to; `None` keeps them in memory only.
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl Bookmarks {
    /// Load from the default state file.
    pub fn load() -> Self {
        Self::load_from(state::state_dir().join("bookmarks.toml"))
    }

    fn load_from(path: PathBuf) -> Self {
        let mut marks: Self = state::read(&path);
        marks.path = Some(path);
        marks
    }

    pub fn save(&self) -> io::Result<()> {
        self.path
            .as_ref()
            .map_or(Ok(()), |path| state::write(path, self))
    }

    pub fn list(&self) -> &[Bookmark] {
        &self.bookmarks
    }

    /// Add the bookmark, or remove it when it exists; returns whether it is
    /// set now.
    pub fn toggle(&mut self, dir: &Path, page: Option<usize>) -> bool {
        let found = self
            .bookmarks
            .iter()
            .position(|b| b.dir == dir && b.page == page);
        if let Some(i) = found {
            self.bookmarks.remove(i);
            return false;
        }
        let dir = dir.to_path_buf();
        self.bookmarks.insert(0, Bookmark { dir, page });
        true
    }

    /// Remove the `i`th bookmark, if there is one.
    pub fn remove(&mut self, i: usize) {
        if i < self.bookmarks.len() {
            self.bookmarks.remove(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_newest_first_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("tankobon-marks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("bookmarks.toml");
        let vol = Path::new("/lib/v1");

        let mut b = Bookmarks::load_from(path.clone());
        assert!(b.toggle(vol, Some(4)));
        assert!(b.toggle(vol, None), "volume is separate from its pages");
        let marks: Vec<_> = b.list().iter().map(Bookmark::mark).collect();
        assert_eq!(marks, ["volume", "p.5"]);
        b.save().unwrap();
        assert_eq!(Bookmarks::load_from(path).list(), b.list());

        assert!(!b.toggle(vol, None), "second toggle removes");
        b.remove(7);
        assert_eq!(b.list().len(), 1);
        b.remove(0);
        assert!(b.list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
