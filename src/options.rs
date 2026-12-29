//! The Options screen's settings: one table row per config value, each able
//! to show, step and reset itself.

use crate::config::{Config, Graphics, RemoveDone};
use crate::geometry::FitMode;

/// One row of the Options screen.
pub struct Setting {
    pub label: &'static str,
    pub hint: &'static str,
    /// Current value as shown.
    pub get: fn(&Config) -> String,
    /// Move to the next (`1`) or previous (`-1`) value, wrapping.
    pub step: fn(&mut Config, isize),
    /// Back to the default (unset in the file).
    pub reset: fn(&mut Config),
}

const MAX_EDGES: &[Option<u32>] = &[
    None,
    Some(800),
    Some(1200),
    Some(1600),
    Some(2000),
    Some(2400),
    Some(3200),
];
const GRAY_LEVELS: &[u16] = &[8, 16, 32, 64, 128, 256];
const PROTOCOLS: &[Option<Graphics>] = &[
    None,
    Some(Graphics::Sixel),
    Some(Graphics::Kitty),
    Some(Graphics::Iterm2),
    Some(Graphics::Halfblocks),
];

const REMOVE_DONE: &[RemoveDone] = &[RemoveDone::All, RemoveDone::Home, RemoveDone::Off];

pub const SETTINGS: &[Setting] = &[
    Setting {
        label: "Preview",
        hint: "page preview beside the lists on wide terminals",
        get: |c| on_off(c.preview()),
        step: |c, d| c.preview = Some(cycle(&[true, false], c.preview(), d)),
        reset: |c| c.preview = None,
    },
    Setting {
        label: "Fit",
        hint: "how a newly opened folder fits pages; f still toggles in View",
        get: |c| fit_name(c.fit()).to_string(),
        step: |c, d| c.fit = Some(cycle(&[FitMode::Height, FitMode::Width], c.fit(), d)),
        reset: |c| c.fit = None,
    },
    Setting {
        label: "Preload pages",
        hint: "pages decoded ahead and behind; more is smoother, uses more memory",
        get: |c| c.preload().to_string(),
        step: |c, d| c.preload = Some(cycle(&[0, 1, 2, 3, 4, 5, 6], c.preload(), d)),
        reset: |c| c.preload = None,
    },
    Setting {
        label: "Max render edge",
        hint: "caps the encoded page's long edge in pixels; lower is faster",
        get: |c| {
            c.render_max_edge
                .map_or("off".to_string(), |e| e.to_string())
        },
        step: |c, d| c.render_max_edge = cycle(MAX_EDGES, c.render_max_edge, d),
        reset: |c| c.render_max_edge = None,
    },
    Setting {
        label: "Sixel gray levels",
        hint: "shades for black-and-white pages on sixel; fewer is faster",
        get: |c| gray_levels(c).to_string(),
        step: |c, d| c.sixel_gray_levels = Some(cycle(GRAY_LEVELS, gray_levels(c), d)),
        reset: |c| c.sixel_gray_levels = None,
    },
    Setting {
        label: "Graphics",
        hint: "image protocol; auto uses what the terminal reports",
        get: |c| c.protocol.map_or("auto", graphics_name).to_string(),
        step: |c, d| c.protocol = cycle(PROTOCOLS, c.protocol, d),
        reset: |c| c.protocol = None,
    },
    Setting {
        label: "Auto-remove done",
        hint: "drops finished reads from recent lists; Library still marks them done",
        get: |c| remove_done_name(c.remove_done()).to_string(),
        step: |c, d| c.remove_done = Some(cycle(REMOVE_DONE, c.remove_done(), d)),
        reset: |c| c.remove_done = None,
    },
];

/// The value `dir` places after `current` in `values`, wrapping both ways.
/// A value not in the list counts as the first.
fn cycle<T: PartialEq + Copy>(values: &[T], current: T, dir: isize) -> T {
    let i = values.iter().position(|v| *v == current).unwrap_or(0);
    let n = values.len().cast_signed();
    values[(i.cast_signed() + dir).rem_euclid(n).cast_unsigned()]
}

fn on_off(on: bool) -> String {
    (if on { "on" } else { "off" }).to_string()
}

fn fit_name(fit: FitMode) -> &'static str {
    match fit {
        FitMode::Height => "height",
        FitMode::Width => "width",
    }
}

fn graphics_name(g: Graphics) -> &'static str {
    match g {
        Graphics::Sixel => "sixel",
        Graphics::Kitty => "kitty",
        Graphics::Iterm2 => "iterm2",
        Graphics::Halfblocks => "halfblocks",
    }
}

fn remove_done_name(r: RemoveDone) -> &'static str {
    match r {
        RemoveDone::All => "everywhere",
        RemoveDone::Home => "home only",
        RemoveDone::Off => "off",
    }
}

/// Effective sixel gray levels, as the renderer uses them.
fn gray_levels(c: &Config) -> u16 {
    c.sixel_gray_levels.unwrap_or(crate::render::GRAY_LEVELS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_wraps_both_ways() {
        assert_eq!(cycle(&[1, 2, 3], 3, 1), 1);
        assert_eq!(cycle(&[1, 2, 3], 1, -1), 3);
        assert_eq!(cycle(&[1, 2, 3], 9, 1), 2, "unknown counts as the first");
    }

    #[test]
    fn every_setting_steps_and_resets() {
        let mut c = Config::default();
        let shown = |c: &Config| SETTINGS.iter().map(|s| (s.get)(c)).collect::<Vec<_>>();
        let defaults = ["on", "height", "2", "off", "32", "auto", "everywhere"];
        assert_eq!(shown(&c), defaults);
        for s in SETTINGS {
            (s.step)(&mut c, 1);
        }
        assert_eq!(
            shown(&c),
            ["off", "width", "3", "800", "64", "sixel", "home only"]
        );
        for s in SETTINGS {
            (s.step)(&mut c, -1);
            (s.step)(&mut c, -1);
        }
        assert_eq!(
            shown(&c),
            ["off", "width", "1", "3200", "16", "halfblocks", "off"]
        );
        for s in SETTINGS {
            (s.reset)(&mut c);
        }
        assert_eq!(shown(&c), defaults);
    }
}
