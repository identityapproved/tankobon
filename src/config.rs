use std::path::PathBuf;
use std::{env, fs, io};

use serde::{Deserialize, Serialize};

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

    /// Write the config to the file it was loaded from, creating its
    /// directory if needed.
    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        fs::write(path, text)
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
    let mut cfg: Config = fs::read_to_string(&path)
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default();
    cfg.path = Some(path);
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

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

        cfg.preview = Some(false);
        cfg.fit = Some(FitMode::Width);
        cfg.protocol = Some(Graphics::Halfblocks);
        cfg.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("fit = \"width\"") && text.contains("protocol = \"halfblocks\""));
        let back = load_from(path);
        assert_eq!((back.preview(), back.fit()), (false, FitMode::Width));
        assert_eq!(back.protocol, Some(Graphics::Halfblocks));
        let _ = fs::remove_dir_all(&dir);
    }
}
