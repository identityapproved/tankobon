use std::path::PathBuf;
use std::{env, io};

use serde::{Deserialize, Serialize};

use crate::state;

use crate::geometry::FitMode;

/// Graphics protocol forced instead of the detected one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Graphics {
    Sixel,
    Kitty,
    Iterm2,
    Halfblocks,
}

/// Which recent lists drop finished reads; the history itself keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoveDone {
    /// The dashboard and the Recent screen.
    All,
    /// The dashboard only.
    Home,
    Off,
}

/// Persisted user configuration, stored as TOML at
/// `$XDG_CONFIG_HOME/tankobon/config.toml` (falling back to
/// `$HOME/.config/tankobon/config.toml`).
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Config {
    /// Root directory of the manga library. `None` until the user picks one in
    /// the first-run setup screen.
    #[serde(default)]
    pub library: Option<PathBuf>,
    /// Cap on the displayed page's long edge in pixels. Lower renders fewer
    /// pixels (faster on slow protocols like sixel) at the cost of a smaller,
    /// softer image. `None` = uncapped (full viewport).
    #[serde(default)]
    pub render_max_edge: Option<u32>,
    /// Gray levels for black-and-white pages on sixel (2-256, default 32).
    /// Fewer encode faster and send less data; 16 is still fine for most
    /// line art, more smooths gradients.
    #[serde(default)]
    pub sixel_gray_levels: Option<u16>,
    /// Preview pane in the lists on wide terminals (default on).
    #[serde(default)]
    pub preview: Option<bool>,
    /// Fit a newly opened folder starts with (default height).
    #[serde(default)]
    pub fit: Option<FitMode>,
    /// Pages decoded ahead of and behind the current one (default 2).
    #[serde(default)]
    pub preload: Option<usize>,
    /// Graphics protocol; `None` keeps what the terminal query detected.
    #[serde(default)]
    pub protocol: Option<Graphics>,
    /// Drop finished reads from the recent lists (default all).
    #[serde(default)]
    pub remove_done: Option<RemoveDone>,
    /// File to save to; `None` (tests, defaults) never writes.
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl Config {
    pub fn preview(&self) -> bool {
        self.preview.unwrap_or(true)
    }

    pub fn fit(&self) -> FitMode {
        self.fit.unwrap_or(FitMode::Height)
    }

    pub fn preload(&self) -> usize {
        self.preload.unwrap_or(2)
    }

    pub fn remove_done(&self) -> RemoveDone {
        self.remove_done.unwrap_or(RemoveDone::All)
    }

    /// Write the config to the file it was loaded from, creating its
    /// directory if needed.
    pub fn save(&self) -> io::Result<()> {
        self.path
            .as_ref()
            .map_or(Ok(()), |path| state::write(path, self))
    }
}

/// Directory holding tankobon's config, honoring `$XDG_CONFIG_HOME`.
pub fn config_dir() -> PathBuf {
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(xdg).join("tankobon")
    } else if let Some(home) = env::var_os("HOME") {
        PathBuf::from(home).join(".config").join("tankobon")
    } else {
        PathBuf::from(".config").join("tankobon")
    }
}

/// Load the config. A missing or unparseable file yields the default, so
/// startup never fails on a bad config; it still saves to the same file.
pub fn load() -> Config {
    load_from(config_dir().join("config.toml"))
}

fn load_from(path: PathBuf) -> Config {
    let mut cfg: Config = state::read(&path);
    cfg.path = Some(path);
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn old_files_load_and_settings_round_trip() {
        let dir = env::temp_dir().join(format!("tankobon-config-{}", std::process::id()));
        let path = dir.join("config.toml");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "library = \"/m\"\nrender_max_edge = 1600\n").unwrap();
        let mut cfg = load_from(path.clone());
        assert_eq!(cfg.library, Some(PathBuf::from("/m")));
        assert!(cfg.preview() && cfg.preload() == 2 && cfg.fit() == FitMode::Height);
        assert_eq!(cfg.remove_done(), RemoveDone::All);

        cfg.preview = Some(false);
        cfg.fit = Some(FitMode::Width);
        cfg.protocol = Some(Graphics::Halfblocks);
        cfg.remove_done = Some(RemoveDone::Home);
        cfg.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("fit = \"width\"") && text.contains("protocol = \"halfblocks\""));
        let back = load_from(path);
        assert_eq!((back.preview(), back.fit()), (false, FitMode::Width));
        assert_eq!(back.protocol, Some(Graphics::Halfblocks));
        assert_eq!(back.remove_done(), RemoveDone::Home);
        let _ = fs::remove_dir_all(&dir);
    }
}
