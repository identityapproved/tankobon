use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui_image::protocol::Protocol;

use crate::config::{self, Config};
use crate::geometry::{self, FitMode};
use crate::loader::Loader;
use crate::render::{Job, Rendered, Renderer};
use crate::scan::{self, Entry, EntryKind};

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

/// An encoded page window ready to draw.
pub struct Shown {
    pub protocol: Protocol,
    pub cells: (u16, u16),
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
    /// Last encoded window from the render worker (may lag the view state
    /// by one render; kept on screen instead of blanking).
    pub shown: Option<Shown>,
    /// Fit strategy for the current page.
    pub view_fit: FitMode,
    /// Zoom multiplier on top of the fit scale.
    view_zoom: f32,
    /// Pan offset into the scaled image, in scaled-image pixels.
    view_off: (i64, i64),
    /// Set when a new render must be submitted next refresh.
    view_dirty: bool,
    /// True after a lone `g`, so the next `g` (gg) pans to the top.
    pending_g: bool,
    /// Last viewport size in pixels, used to size pan steps and clamp offsets.
    view_vp: (u32, u32),
    /// Loaded config; saved back whole so unknown-to-this-screen fields survive.
    config: Config,
    /// Set when `cwd` changed, so the loader's index-keyed cache can be cleared.
    dir_changed: bool,
    /// True when the current page's decode failed (drives the View error text).
    view_failed: bool,
}

impl App {
    /// Open the library browser rooted at `library_root`.
    pub fn browse(library_root: PathBuf, config: Config) -> Self {
        Self::with(
            Mode::Browse,
            Some(library_root.clone()),
            library_root,
            config,
        )
    }

    /// Open the first-run picker, free to roam the filesystem from `start`.
    pub fn setup(start: PathBuf, config: Config) -> Self {
        Self::with(Mode::Setup, None, start, config)
    }

    fn with(
        mode: Mode,
        library_root: Option<PathBuf>,
        cwd: PathBuf,
        config: Config,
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
            shown: None,
            view_fit: FitMode::Height,
            view_zoom: 1.0,
            view_off: (0, 0),
            view_dirty: true,
            pending_g: false,
            view_vp: (0, 0),
            config,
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

    /// Submit a render for the current view state when it changed. Cheap when
    /// settled. Leaves the old image on screen until the worker answers.
    pub fn refresh_view(
        &mut self,
        font: (u16, u16),
        loader: &Loader,
        renderer: &mut Renderer,
        inner: Rect,
    ) {
        if self.mode != Mode::View {
            return;
        }
        let vp = (
            inner.width as u32 * font.0 as u32,
            inner.height as u32 * font.1 as u32,
        );
        if vp != self.view_vp {
            self.view_vp = vp;
            self.mark();
        }
        if !self.view_dirty || vp.0 == 0 || vp.1 == 0 {
            return;
        }
        let Some(source) = loader.get(self.page) else {
            // Not decoded yet (or failed): stay dirty and retry next frame.
            self.view_failed = loader.failed(self.page);
            return;
        };
        self.view_failed = false;

        let geom = geometry::geometry(
            (source.width(), source.height()),
            vp,
            self.view_fit,
            self.view_zoom,
            self.view_off,
            self.config.render_max_edge,
        );
        self.view_off = geom.off;

        renderer.submit(Job {
            source: source.clone(),
            geom,
            cells: geom.cells(font),
        });
        self.view_dirty = false;
    }

    /// Take a finished render; failed encodes keep the previous image.
    pub fn accept(&mut self, done: Rendered) {
        if let Some(protocol) = done.protocol {
            self.shown = Some(Shown {
                protocol,
                cells: done.cells,
            });
        }
    }

    /// Request a new render on the next refresh.
    fn mark(&mut self) {
        self.view_dirty = true;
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
            Mode::Browse | Mode::Setup => self.on_key_list(key.code),
            Mode::View => self.on_key_view(key.code),
        }
    }

    /// Browse and Setup share list keys; Setup opens only directories and
    /// adds `s` to save the library.
    fn on_key_list(&mut self, code: KeyCode) {
        let setup = self.mode == Mode::Setup;
        match code {
            KeyCode::Char('q' | 'Q') => self.quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.select_next(),
            KeyCode::Char('k') | KeyCode::Up => self.select_prev(),
            KeyCode::Char('g') | KeyCode::Home => self.selected = 0,
            KeyCode::Char('G') | KeyCode::End => {
                self.selected = self.len().saturating_sub(1);
            }
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right if setup => {
                self.enter_selected_dir();
            }
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => self.activate_selected(),
            KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => self.go_parent(),
            KeyCode::Char('s') if setup => self.set_library_here(),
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
            KeyCode::Char('n' | ' ') => self.page_next(),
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
            KeyCode::Char('+' | '=') => self.zoom_by(ZOOM_STEP),
            KeyCode::Char('-' | '_') => self.zoom_by(1.0 / ZOOM_STEP),
            KeyCode::Char('0') => self.reset_view(),
            _ => {}
        }
    }

    /// Pan to the bottom (`to_bottom`) or top of the image; offset is clamped to
    /// the real bounds on the next refresh.
    fn pan_vertical_extreme(&mut self, to_bottom: bool) {
        self.view_off.1 = if to_bottom { i64::MAX / 2 } else { 0 };
        self.mark();
    }

    /// Pan by a tenth of the viewport in the given direction (clamped on refresh).
    fn pan(&mut self, dx: i32, dy: i32) {
        let step_x = (self.view_vp.0 / 10).max(1) as i64;
        let step_y = (self.view_vp.1 / 10).max(1) as i64;
        self.view_off.0 += dx as i64 * step_x;
        self.view_off.1 += dy as i64 * step_y;
        self.mark();
    }

    fn toggle_fit(&mut self) {
        self.view_fit = self.view_fit.toggle();
        self.view_zoom = 1.0;
        self.view_off = (0, 0);
        self.mark();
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
        self.mark();
    }

    /// Reset zoom to fit and recenter; keeps the current fit mode.
    fn reset_view(&mut self) {
        self.view_zoom = 1.0;
        self.view_off = (0, 0);
        self.mark();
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
        if self
            .entries
            .get(self.selected)
            .is_some_and(|e| e.kind == EntryKind::Dir)
        {
            self.activate_selected();
        }
    }

    fn enter_dir(&mut self, path: PathBuf) {
        self.cwd = path;
        self.dir_changed = true;
        // Page indices repeat across directories: forget renders of the old one.
        self.shown = None;
        self.rescan();
    }

    /// Step up to the parent directory. In Browse, refuse to go above the
    /// library root; in Setup, free up to the filesystem root.
    fn go_parent(&mut self) {
        if self.mode == Mode::Browse && self.library_root.as_deref() == Some(self.cwd.as_path()) {
            return;
        }
        if let Some(parent) = self.cwd.parent().map(Path::to_path_buf) {
            self.enter_dir(parent);
        }
    }

    /// Setup: adopt the current directory as the library, persist it, and switch
    /// to the library browser.
    fn set_library_here(&mut self) {
        let library = self.cwd.clone();
        self.config.library = Some(library.clone());
        let _ = config::save(&self.config);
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
        self.mark();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::KeyModifiers;

    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn browse_keys() {
        let root = scan::fixture::tree("browse", &["a/inner", "b"], &["1.png", "2.png"]);
        let mut app = App::browse(root.clone(), Config::default());
        assert_eq!(app.len(), 4);
        press(&mut app, KeyCode::Char('k'));
        assert_eq!(app.selected, 0);
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.selected, 1);
        press(&mut app, KeyCode::Char('G'));
        assert_eq!(app.selected, 3);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.selected, 3);
        press(&mut app, KeyCode::Char('g'));
        assert_eq!(app.selected, 0);
        press(&mut app, KeyCode::Char('s'));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::Browse, root.clone()));

        press(&mut app, KeyCode::Enter);
        assert_eq!(app.cwd, root.join("a"));
        assert!(app.take_dir_changed());
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.cwd, root);
        press(&mut app, KeyCode::Backspace);
        assert_eq!(app.cwd, root, "library root bounds Browse");

        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Char('l'));
        assert_eq!((app.mode, app.page), (Mode::View, 1));
        press(&mut app, KeyCode::Char('p'));
        assert_eq!(app.page, 0);
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(app.mode, Mode::Browse);
        assert!(!app.quit);
        press(&mut app, KeyCode::Char('Q'));
        assert!(app.quit);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn setup_keys() {
        let root = scan::fixture::tree("setup", &["a"], &["1.png"]);
        let mut app = App::setup(root.clone(), Config::default());
        press(&mut app, KeyCode::Char('G'));
        assert_eq!(app.selected, 1);
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            (app.mode, app.cwd.clone()),
            (Mode::Setup, root.clone()),
            "images do not open"
        );
        press(&mut app, KeyCode::Home);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.cwd, root.join("a"));
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Left);
        assert_eq!(
            app.cwd,
            root.parent().unwrap(),
            "Setup roams above its start"
        );
        press(&mut app, KeyCode::Char('q'));
        assert!(app.quit);
        let _ = std::fs::remove_dir_all(&root);
    }
}
