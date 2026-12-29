use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::state;

/// Most folders kept; the oldest read falls off.
const MAX_READS: usize = 50;

/// Where the reader stopped in one folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Read {
    pub dir: PathBuf,
    /// Last page shown, 0-based.
    pub page: usize,
    /// Page count when it was last read.
    pub pages: usize,
    /// Set once the last page was shown; stays set.
    #[serde(default)]
    pub done: bool,
}

impl Read {
    /// Short progress tag: `p.12/40`, or `done` once it was read through.
    pub fn mark(&self) -> String {
        self.tag(self.done)
    }

    /// Like `mark`, but a done folder being reread shows its page again.
    pub fn place(&self) -> String {
        self.tag(self.finished())
    }

    /// Whether it was left on its last page; unlike `done`, rereading clears it.
    pub fn finished(&self) -> bool {
        self.page + 1 >= self.pages
    }

    fn tag(&self, done: bool) -> String {
        if done {
            "done".to_string()
        } else {
            format!("p.{}/{}", self.page + 1, self.pages)
        }
    }
}

/// Reading history, most recent first, stored as TOML at
/// `$XDG_STATE_HOME/tankobon/history.toml` (falling back to
/// `$HOME/.local/state/tankobon/history.toml`).
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct History {
    #[serde(default)]
    reads: Vec<Read>,
    /// File to save to; `None` keeps the history in memory only.
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl History {
    /// Load from the default state file.
    pub fn load() -> Self {
        Self::load_from(state::state_dir().join("history.toml"))
    }

    /// Load from `path`. A missing or unparseable file yields an empty history
    /// that still saves to `path`.
    pub fn load_from(path: PathBuf) -> Self {
        let mut history: Self = state::read(&path);
        history.path = Some(path);
        history
    }

    /// Write to the file it was loaded from, creating its directory.
    pub fn save(&self) -> io::Result<()> {
        self.path
            .as_ref()
            .map_or(Ok(()), |path| state::write(path, self))
    }

    pub fn reads(&self) -> &[Read] {
        &self.reads
    }

    pub fn is_empty(&self) -> bool {
        self.reads.is_empty()
    }

    pub fn get(&self, dir: &Path) -> Option<&Read> {
        self.reads.iter().find(|r| r.dir == dir)
    }

    pub fn remove(&mut self, dir: &Path) {
        self.reads.retain(|r| r.dir != dir);
    }

    /// Note that `page` of `pages` in `dir` is shown and move `dir` to the front.
    pub fn record(&mut self, dir: &Path, page: usize, pages: usize) {
        let mut read = Read {
            dir: dir.to_path_buf(),
            page,
            pages,
            done: self.get(dir).is_some_and(|r| r.done),
        };
        read.done |= read.finished();
        self.remove(dir);
        self.reads.insert(0, read);
        self.reads.truncate(MAX_READS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs};

    #[test]
    fn record_moves_to_front_caps_and_keeps_done() {
        let mut h = History::default();
        h.record(Path::new("/a"), 0, 3);
        h.record(Path::new("/b"), 1, 3);
        h.record(Path::new("/a"), 2, 3);
        let dirs: Vec<_> = h.reads().iter().map(|r| r.dir.clone()).collect();
        assert_eq!(dirs, [PathBuf::from("/a"), PathBuf::from("/b")]);
        assert!(h.get(Path::new("/a")).unwrap().done);
        h.record(Path::new("/a"), 0, 3);
        let a = h.get(Path::new("/a")).unwrap();
        assert_eq!(
            (a.mark(), a.place(), a.finished()),
            ("done".into(), "p.1/3".into(), false)
        );
        assert_eq!(h.get(Path::new("/b")).unwrap().mark(), "p.2/3");

        for i in 0..60 {
            h.record(Path::new(&format!("/v{i}")), 0, 9);
        }
        assert_eq!(h.reads().len(), MAX_READS);
        assert_eq!(h.reads()[0].dir, PathBuf::from("/v59"));
    }

    #[test]
    fn saves_and_loads_leniently() {
        let dir = env::temp_dir().join(format!("tankobon-history-{}", std::process::id()));
        let path = dir.join("sub/history.toml");
        let _ = fs::remove_dir_all(&dir);
        assert!(History::load_from(path.clone()).is_empty());

        let mut h = History::load_from(path.clone());
        h.record(Path::new("/vol 1"), 4, 20);
        h.save().unwrap();
        assert_eq!(History::load_from(path.clone()).reads(), h.reads());

        fs::write(&path, "not = [toml").unwrap();
        assert!(History::load_from(path).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
