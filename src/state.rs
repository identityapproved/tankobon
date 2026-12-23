//! Reading and writing the TOML files tankobon keeps: config, history and
//! bookmarks.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::debug;

/// Directory holding tankobon's state, honoring `$XDG_STATE_HOME`.
pub fn state_dir() -> PathBuf {
    if let Some(xdg) = env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(xdg).join("tankobon")
    } else if let Some(home) = env::var_os("HOME") {
        PathBuf::from(home).join(".local/state/tankobon")
    } else {
        PathBuf::from(".local/state/tankobon")
    }
}

/// Parse `path`; a missing or unparseable file yields the default, so a bad
/// file never stops startup.
pub fn read<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(text) = fs::read_to_string(path) else {
        return T::default();
    };
    toml::from_str(&text).unwrap_or_else(|e| {
        debug!("bad file {}: {e}", path.display());
        T::default()
    })
}

/// Write `value` to `path`, creating its directory.
pub fn write<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let save = || {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(value).map_err(io::Error::other)?;
        fs::write(path, text)
    };
    save().inspect_err(|e| debug!("save failed {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Doc {
        n: u32,
    }

    #[test]
    fn reads_leniently_and_writes_with_dirs() {
        let dir = env::temp_dir().join(format!("tankobon-state-{}", std::process::id()));
        let path = dir.join("a/b.toml");
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(read::<Doc>(&path), Doc::default(), "missing");
        write(&path, &Doc { n: 7 }).unwrap();
        assert_eq!(read::<Doc>(&path), Doc { n: 7 });
        fs::write(&path, "n = [").unwrap();
        assert_eq!(read::<Doc>(&path), Doc::default(), "unparseable");
        let _ = fs::remove_dir_all(&dir);
    }
}
