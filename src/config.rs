use std::path::PathBuf;
use std::{env, fs, io};

use serde::{Deserialize, Serialize};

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

/// Full path to the config file.
fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Load the config. A missing or unparseable file yields the default, so
/// startup never fails on a bad config.
pub fn load() -> Config {
    match fs::read_to_string(config_path()) {
        Ok(text) => toml::from_str(&text).unwrap_or_default(),
        Err(_) => Config::default(),
    }
}

/// Write the config to disk, creating the config directory if needed.
pub fn save(cfg: &Config) -> io::Result<()> {
    fs::create_dir_all(config_dir())?;
    let text = toml::to_string_pretty(cfg).map_err(io::Error::other)?;
    fs::write(config_path(), text)
}
