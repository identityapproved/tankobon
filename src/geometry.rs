/// Largest pre-scaled page (pixels) the worker keeps in memory.
const PRESCALE_MAX_PIXELS: u64 = 12_000_000;
/// Pre-scale only when the page is at most this many windows big, so the
/// one-off resize at a new zoom level costs a few pans, not dozens.
const PRESCALE_MAX_WINDOWS: u64 = 4;

/// How a page is scaled to the viewport before zoom is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FitMode {
    /// Scale so the page width fills the viewport width.
    Width,
    /// Scale so the page height fills the viewport height.
    Height,
}

impl FitMode {
    pub fn toggle(self) -> Self {
        match self {
            FitMode::Width => FitMode::Height,
            FitMode::Height => FitMode::Width,
        }
    }

    /// Short tag for the status bar.
    pub fn tag(self) -> &'static str {
        match self {
            FitMode::Width => "W",
            FitMode::Height => "H",
        }
    }
}

/// Where the visible window sits for one view state, all in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    /// Page size scaled by fit * zoom (the virtual canvas panning moves over).
    pub scaled: (u32, u32),
    /// Pan offset into `scaled`, clamped so the window stays on the page.
    pub off: (i64, i64),
    /// Visible window in `scaled` pixels (viewport clipped to the page).
    pub win: (u32, u32),
    /// Pre-scaled page size after the `render_max_edge` cap.
    pub pre: (u32, u32),
    /// Window offset inside `pre`.
    pub pre_off: (u32, u32),
    /// Pixels actually encoded (window after the cap).
    pub out: (u32, u32),
}

/// Compute the visible window for page `src` in viewport `vp` (both px).
/// `cap` limits the encoded long edge; it scales the whole page so a pan
/// never needs a second resize.
pub fn geometry(
    src: (u32, u32),
    vp: (u32, u32),
    fit: FitMode,
    zoom: f32,
    off: (i64, i64),
    cap: Option<u32>,
) -> Geometry {
    let (w, h) = (src.0.max(1), src.1.max(1));
    let (vw, vh) = (vp.0.max(1), vp.1.max(1));
    let base = match fit {
        FitMode::Width => vw as f32 / w as f32,
        FitMode::Height => vh as f32 / h as f32,
    };
    let scale = (base * zoom).max(f32::MIN_POSITIVE);
    let sw = ((w as f32 * scale).round() as u32).max(1);
    let sh = ((h as f32 * scale).round() as u32).max(1);
    let cw = vw.min(sw);
    let ch = vh.min(sh);
    let ox = off.0.clamp(0, (sw - cw) as i64);
    let oy = off.1.clamp(0, (sh - ch) as i64);

    let long = cw.max(ch);
    let r = match cap {
        Some(c) if long > c.max(1) => c.max(1) as f32 / long as f32,
        _ => 1.0,
    };
    let s = |v: u32| ((v as f32 * r).round() as u32).max(1);
    let pre = (s(sw), s(sh));
    let out = (s(cw).min(pre.0), s(ch).min(pre.1));
    let pre_off = (
        ((ox as f32 * r).round() as u32).min(pre.0 - out.0),
        ((oy as f32 * r).round() as u32).min(pre.1 - out.1),
    );

    Geometry {
        scaled: (sw, sh),
        off: (ox, oy),
        win: (cw, ch),
        pre,
        pre_off,
        out,
    }
}

impl Geometry {
    /// Whether the worker should cache the whole pre-scaled page.
    pub fn prescalable(&self) -> bool {
        let pre = self.pre.0 as u64 * self.pre.1 as u64;
        let out = self.out.0 as u64 * self.out.1 as u64;
        pre <= PRESCALE_MAX_PIXELS && pre <= out * PRESCALE_MAX_WINDOWS
    }

    /// Cells needed to show `out` at font size `font` (w,h px).
    pub fn cells(&self, font: (u16, u16)) -> (u16, u16) {
        (
            self.out.0.div_ceil(font.0.max(1) as u32) as u16,
            self.out.1.div_ceil(font.1.max(1) as u32) as u16,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: (u32, u32) = (1600, 2400);
    const VP: (u32, u32) = (1800, 1000);

    #[test]
    fn height_fit_shows_whole_page() {
        let g = geometry(PAGE, VP, FitMode::Height, 1.0, (0, 0), None);
        assert_eq!(g.scaled, (667, 1000));
        assert_eq!(g.win, (667, 1000));
        assert_eq!(g.out, g.win);
        assert_eq!(g.off, (0, 0));
    }

    #[test]
    fn pan_is_clamped_to_page() {
        let g = geometry(PAGE, VP, FitMode::Width, 1.0, (-50, 1_000_000), None);
        assert_eq!(g.scaled, (1800, 2700));
        assert_eq!(g.off, (0, 1700));
        assert_eq!(g.pre_off, (0, 1700));
    }

    #[test]
    fn cap_scales_page_and_window_together() {
        let g = geometry(PAGE, VP, FitMode::Width, 1.0, (0, 850), Some(900));
        assert_eq!(g.win, (1800, 1000));
        assert_eq!(g.out, (900, 500));
        assert_eq!(g.pre, (900, 1350));
        assert_eq!(g.pre_off, (0, 425));
        assert!(g.pre_off.1 + g.out.1 <= g.pre.1);
    }

    #[test]
    fn prescale_only_when_page_is_a_few_windows() {
        assert!(geometry(PAGE, VP, FitMode::Width, 1.0, (0, 0), None).prescalable());
        assert!(!geometry(PAGE, VP, FitMode::Width, 2.0, (0, 0), None).prescalable());
        assert!(!geometry(PAGE, VP, FitMode::Width, 8.0, (0, 0), None).prescalable());
    }
}
