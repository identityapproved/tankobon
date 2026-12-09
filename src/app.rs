use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;

use crate::config::{self, Config};
use crate::loader::Loader;
use crate::scan::{self, Entry, EntryKind};

/// How a page is scaled to the viewport before zoom is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitMode {
    /// Scale so the page width fills the viewport width.
    Width,
    /// Scale so the page height fills the viewport height (default).
    Height,
}

impl FitMode {
    fn toggle(self) -> Self {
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

const ZOOM_MIN: f32 = 0.25;
const ZOOM_MAX: f32 = 8.0;
const ZOOM_STEP: f32 = 1.25;

/// Which screen the app is currently showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Library file browser: subdirectories and pages of the current directory.
    Browse,
    /// A single page, shown full-screen.
    View,
    /// First-run picker: free filesystem navigation to choose the library root.
    Setup,
}

/// Whole application state.
pub struct App {
    pub mode: Mode,
    /// Library root, the boundary Browse cannot escape above. `None` in Setup.
    pub library_root: Option<PathBuf>,
    /// Directory currently shown in Browse/Setup.
    pub cwd: PathBuf,
    /// Browse rows for `cwd`: directories first, then images.
    pub entries: Vec<Entry>,
    /// Just the image paths of `cwd`, indexed by `page` in View.
    pub images: Vec<PathBuf>,
    pub selected: usize,
    pub page: usize,
    pub quit: bool,
    /// Decoded image protocol for the page currently shown in View mode.
    pub current_image: Option<StatefulProtocol>,
    /// Fit strategy for the current page.
    pub view_fit: FitMode,
    /// Zoom multiplier on top of the fit scale.
    view_zoom: f32,
    /// Pan offset into the scaled image, in scaled-image pixels.
    view_off: (i64, i64),
    /// Set when the displayed protocol must be rebuilt next refresh.
    view_dirty: bool,
    /// Last built protocol's page, so a settled View doesn't rebuild per frame.
    image_page: Option<usize>,
    /// True after a lone `g`, so the next `g` (gg) pans to the top.
    pending_g: bool,
    /// Last viewport size in pixels, used to size pan steps and clamp offsets.
    view_vp: (u32, u32),
    /// Cell size of the windowed image, used to center it in View.
    pub view_cells: (u16, u16),
    /// Configured cap on the displayed long edge (px); persisted back on save.
    render_max_edge: Option<u32>,
    /// Set when `cwd` changed, so the loader's index-keyed cache can be cleared.
    dir_changed: bool,
    /// True when the current page's decode failed (drives the View error text).
    view_failed: bool,
}

impl App {
    /// Open the library browser rooted at `library_root`.
    pub fn browse(library_root: PathBuf, render_max_edge: Option<u32>) -> Self {
        Self::with(
            Mode::Browse,
            Some(library_root.clone()),
            library_root,
            render_max_edge,
        )
    }

    /// Open the first-run picker, free to roam the filesystem from `start`.
    pub fn setup(start: PathBuf, render_max_edge: Option<u32>) -> Self {
        Self::with(Mode::Setup, None, start, render_max_edge)
    }

    fn with(
        mode: Mode,
        library_root: Option<PathBuf>,
        cwd: PathBuf,
        render_max_edge: Option<u32>,
    ) -> Self {
        let mut app = Self {
            mode,
            library_root,
            cwd,
            entries: Vec::new(),
            images: Vec::new(),
            selected: 0,
            page: 0,
            quit: false,
            current_image: None,
            view_fit: FitMode::Height,
            view_zoom: 1.0,
            view_off: (0, 0),
            view_dirty: true,
            image_page: None,
            pending_g: false,
            view_vp: (0, 0),
            view_cells: (0, 0),
            render_max_edge,
            dir_changed: false,
            view_failed: false,
        };
        app.rescan();
        app
    }

    /// Whether `cwd` changed since the last check; consumes the flag so the
    /// caller (which owns the loader) can clear its index-keyed cache once.
    pub fn take_dir_changed(&mut self) -> bool {
        std::mem::take(&mut self.dir_changed)
    }

    /// Rebuild `entries` + `images` from the current `cwd` and reset selection.
    fn rescan(&mut self) {
        let listing = scan::scan_dir(&self.cwd);
        self.entries = listing.entries();
        self.images = listing.images;
        self.selected = 0;
    }

    /// Rebuild `current_image` for the current page, applying fit, zoom and pan
    /// into `inner` (the viewport in cells). Cheap when settled: it only rebuilds
    /// when the page changed or a view parameter is dirty. Leaves `None`
    /// (loading) until the background decode lands. Call before drawing in View.
    pub fn refresh_view(&mut self, picker: &mut Picker, loader: &Loader, inner: Rect) {
        if self.mode != Mode::View {
            return;
        }

        let (fw, fh) = picker.font_size();
        let vw = inner.width as u32 * fw as u32;
        let vh = inner.height as u32 * fh as u32;
        self.view_vp = (vw, vh);

        if !self.view_dirty && self.image_page == Some(self.page) {
            return;
        }
        if vw == 0 || vh == 0 {
            return;
        }

        let Some(source) = loader.get(self.page) else {
            // Not decoded yet (or the decode failed): show the loading/error
            // fallback and retry next frame.
            self.current_image = None;
            self.view_failed = loader.failed(self.page);
            return;
        };
        self.view_failed = false;

        // Virtual scaled-image size for the current fit + zoom. We never build it
        // in full: instead we map the visible window back to a source region,
        // crop that (cheap), and scale only those pixels — so the work is bounded
        // by the viewport, not by the zoom level.
        let (w, h) = (source.width().max(1), source.height().max(1));
        let base = match self.view_fit {
            FitMode::Width => vw as f32 / w as f32,
            FitMode::Height => vh as f32 / h as f32,
        };
        let scale = (base * self.view_zoom).max(f32::MIN_POSITIVE);
        let sw = ((w as f32 * scale).round() as u32).max(1);
        let sh = ((h as f32 * scale).round() as u32).max(1);

        // Visible window in scaled pixels at the clamped pan offset.
        let cw = vw.min(sw);
        let ch = vh.min(sh);
        let ox = self.view_off.0.clamp(0, sw.saturating_sub(cw) as i64);
        let oy = self.view_off.1.clamp(0, sh.saturating_sub(ch) as i64);
        self.view_off = (ox, oy);

        // Corresponding region in source pixels. We hand this sub-image to the
        // protocol untouched; the protocol resizes it once to the render area
        // (see `render_view`'s Resize::Scale), so we avoid a second full resize.
        let rx = ((ox as f32 / scale) as u32).min(w - 1);
        let ry = ((oy as f32 / scale) as u32).min(h - 1);
        let rw = ((cw as f32 / scale).ceil() as u32).clamp(1, w - rx);
        let rh = ((ch as f32 / scale).ceil() as u32).clamp(1, h - ry);
        let region = source.crop_imm(rx, ry, rw, rh);

        // Cap the displayed long edge: encode fewer pixels (faster on sixel) at
        // the cost of a smaller image. `render_view`'s Scale resizes the region
        // to these cells, so the encode size follows the cap.
        let cap = self.render_max_edge.unwrap_or(u32::MAX).max(1);
        let (ow, oh) = match cw.max(ch) {
            long if long > cap => {
                let r = cap as f32 / long as f32;
                (
                    ((cw as f32 * r).round() as u32).max(1),
                    ((ch as f32 * r).round() as u32).max(1),
                )
            }
            _ => (cw, ch),
        };
        self.view_cells = (ow.div_ceil(fw as u32) as u16, oh.div_ceil(fh as u32) as u16);
        self.current_image = Some(picker.new_resize_protocol(region));
        self.image_page = Some(self.page);
        self.view_dirty = false;
    }

    /// Number of browse rows.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the current directory has no pages to view.
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// Current zoom as a whole percentage, for the status bar.
    pub fn zoom_percent(&self) -> u32 {
        (self.view_zoom * 100.0).round() as u32
    }

    /// True when the current page failed to decode (vs. still loading).
    pub fn current_failed(&self) -> bool {
        self.view_failed
    }

    /// Dispatch a key press to the handler for the current mode.
    pub fn on_key(&mut self, key: KeyEvent) {
        match self.mode {
            Mode::Browse => self.on_key_browse(key.code),
            Mode::View => self.on_key_view(key.code),
            Mode::Setup => self.on_key_setup(key.code),
        }
    }

    fn on_key_browse(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('q') | KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.select_next(),
            KeyCode::Char('k') | KeyCode::Up => self.select_prev(),
            KeyCode::Char('g') | KeyCode::Home => self.selected = 0,
            KeyCode::Char('G') | KeyCode::End => {
                self.selected = self.len().saturating_sub(1);
            }
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => self.activate_selected(),
            KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => self.go_parent(),
            _ => {}
        }
    }

    fn on_key_view(&mut self, code: KeyCode) {
        // `gg` (a second `g`) pans to the top; a lone `g` arms it.
        let was_g = self.pending_g;
        self.pending_g = false;
        match code {
            KeyCode::Char('Q') => self.quit = true,
            KeyCode::Esc | KeyCode::Char('q') => self.mode = Mode::Browse,
            KeyCode::Char('n') | KeyCode::Char(' ') => self.page_next(),
            KeyCode::Char('p') => self.page_prev(),
            KeyCode::Home => self.goto_page(0),
            KeyCode::End => self.goto_page(self.images.len().saturating_sub(1)),
            KeyCode::Char('g') => {
                if was_g {
                    self.pan_vertical_extreme(false);
                } else {
                    self.pending_g = true;
                }
            }
            KeyCode::Char('G') => self.pan_vertical_extreme(true),
            KeyCode::Char('h') | KeyCode::Left => self.pan(-1, 0),
            KeyCode::Char('l') | KeyCode::Right => self.pan(1, 0),
            KeyCode::Char('k') | KeyCode::Up => self.pan(0, -1),
            KeyCode::Char('j') | KeyCode::Down => self.pan(0, 1),
            KeyCode::Char('f') => self.toggle_fit(),
            KeyCode::Char('+') | KeyCode::Char('=') => self.zoom_by(ZOOM_STEP),
            KeyCode::Char('-') | KeyCode::Char('_') => self.zoom_by(1.0 / ZOOM_STEP),
            KeyCode::Char('0') => self.reset_view(),
            _ => {}
        }
    }

    /// Pan to the bottom (`to_bottom`) or top of the image; offset is clamped to
    /// the real bounds on the next refresh.
    fn pan_vertical_extreme(&mut self, to_bottom: bool) {
        self.view_off.1 = if to_bottom { i64::MAX / 2 } else { 0 };
        self.view_dirty = true;
    }

    /// Pan by a tenth of the viewport in the given direction (clamped on refresh).
    fn pan(&mut self, dx: i32, dy: i32) {
        let step_x = (self.view_vp.0 / 10).max(1) as i64;
        let step_y = (self.view_vp.1 / 10).max(1) as i64;
        self.view_off.0 += dx as i64 * step_x;
        self.view_off.1 += dy as i64 * step_y;
        self.view_dirty = true;
    }

    fn toggle_fit(&mut self) {
        self.view_fit = self.view_fit.toggle();
        self.view_zoom = 1.0;
        self.view_off = (0, 0);
        self.view_dirty = true;
    }

    fn zoom_by(&mut self, factor: f32) {
        let new_zoom = (self.view_zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        // Keep the viewport center fixed on the same image point: offsets live in
        // scaled pixels, which grow by `f` with the zoom.
        let f = new_zoom / self.view_zoom;
        let (vw, vh) = self.view_vp;
        let remap = |off: i64, vp: u32| {
            ((off as f32 + vp as f32 / 2.0) * f - vp as f32 / 2.0).round() as i64
        };
        self.view_off = (remap(self.view_off.0, vw), remap(self.view_off.1, vh));
        self.view_zoom = new_zoom;
        self.view_dirty = true;
    }

    /// Reset zoom to fit and recenter; keeps the current fit mode.
    fn reset_view(&mut self) {
        self.view_zoom = 1.0;
        self.view_off = (0, 0);
        self.view_dirty = true;
    }

    fn on_key_setup(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('q') | KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.select_next(),
            KeyCode::Char('k') | KeyCode::Up => self.select_prev(),
            KeyCode::Char('g') | KeyCode::Home => self.selected = 0,
            KeyCode::Char('G') | KeyCode::End => {
                self.selected = self.len().saturating_sub(1);
            }
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => self.enter_selected_dir(),
            KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => self.go_parent(),
            KeyCode::Char('s') => self.set_library_here(),
            _ => {}
        }
    }

    fn select_next(&mut self) {
        if self.selected + 1 < self.len() {
            self.selected += 1;
        }
    }

    fn select_prev(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    /// Browse: enter a subdirectory, or open the selected page in View.
    fn activate_selected(&mut self) {
        let Some(entry) = self.entries.get(self.selected) else {
            return;
        };
        match entry.kind {
            EntryKind::Dir => {
                let path = entry.path.clone();
                self.enter_dir(path);
            }
            EntryKind::Image => {
                let path = &entry.path;
                if let Some(index) = self.images.iter().position(|p| p == path) {
                    self.mode = Mode::View;
                    self.goto_page(index);
                }
            }
        }
    }

    /// Setup: enter a subdirectory only (images are not openable here).
    fn enter_selected_dir(&mut self) {
        if let Some(entry) = self.entries.get(self.selected)
            && entry.kind == EntryKind::Dir
        {
            let path = entry.path.clone();
            self.enter_dir(path);
        }
    }

    fn enter_dir(&mut self, path: PathBuf) {
        self.cwd = path;
        self.dir_changed = true;
        self.rescan();
    }

    /// Step up to the parent directory. In Browse, refuse to go above the
    /// library root; in Setup, free up to the filesystem root.
    fn go_parent(&mut self) {
        if self.mode == Mode::Browse && self.library_root.as_deref() == Some(self.cwd.as_path()) {
            return;
        }
        if let Some(parent) = self.cwd.parent() {
            let parent = parent.to_path_buf();
            self.enter_dir(parent);
        }
    }

    /// Setup: adopt the current directory as the library, persist it, and switch
    /// to the library browser.
    fn set_library_here(&mut self) {
        let library = self.cwd.clone();
        let _ = config::save(&Config {
            library: Some(library.clone()),
            render_max_edge: self.render_max_edge,
        });
        self.library_root = Some(library);
        self.mode = Mode::Browse;
        self.rescan();
    }

    fn page_next(&mut self) {
        if self.page + 1 < self.images.len() {
            self.goto_page(self.page + 1);
        }
    }

    fn page_prev(&mut self) {
        if self.page > 0 {
            self.goto_page(self.page - 1);
        }
    }

    /// Jump to `page`, keeping the current fit and zoom but resetting the pan to
    /// the top-left of the new page.
    fn goto_page(&mut self, page: usize) {
        self.page = page;
        self.view_off = (0, 0);
        self.view_dirty = true;
    }
}
