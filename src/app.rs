use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui_image::protocol::Protocol;

use crate::config::{self, Config};
use crate::geometry::{self, FitMode};
use crate::history::History;
use crate::loader::Loader;
use crate::render::{Job, Rendered, Renderer};
use crate::scan::{self, Entry, EntryKind, Listing};

const ZOOM_MIN: f32 = 0.25;
const ZOOM_MAX: f32 = 8.0;
const ZOOM_STEP: f32 = 1.25;

/// Which screen the app is currently showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Home screen: title art, menu, recent reads.
    Dashboard,
    /// Library file browser: subdirectories and pages of the current directory.
    Browse,
    /// A single page, shown full-screen.
    View,
    /// First-run picker: free filesystem navigation to choose the library root.
    Setup,
    /// Full reading history.
    Recent,
}

/// What a dashboard menu entry does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Continue,
    Library,
    Open,
    Recent,
    Options,
    Quit,
}

/// One dashboard menu row; the UI draws from the same table.
pub struct MenuItem {
    pub action: Action,
    pub key: char,
    pub label: &'static str,
    /// False for entries not built yet ("soon").
    pub enabled: bool,
}

/// Recent reads the dashboard lists and opens with keys `1`..
pub const DASHBOARD_RECENT: usize = 5;

pub const MENU: &[MenuItem] = &[
    MenuItem::new(Action::Continue, 'c', "Continue", true),
    MenuItem::new(Action::Library, 'b', "Library", true),
    MenuItem::new(Action::Open, 'o', "Open", false),
    MenuItem::new(Action::Recent, 'r', "Recent", true),
    MenuItem::new(Action::Options, 's', "Options", false),
    MenuItem::new(Action::Quit, 'q', "Quit", true),
];

impl MenuItem {
    const fn new(action: Action, key: char, label: &'static str, enabled: bool) -> Self {
        Self {
            action,
            key,
            label,
            enabled,
        }
    }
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
    /// Selected row of `MENU` on the dashboard.
    pub menu: usize,
    /// Selected row of the Recent screen.
    pub recent: usize,
    /// Where each folder was left; saved on leaving View and on quit.
    pub history: History,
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
    /// Open the dashboard, with the library browser rooted at `library_root`
    /// one key away.
    pub fn home(library_root: PathBuf, config: Config, history: History) -> Self {
        Self::with(
            Mode::Dashboard,
            Some(library_root.clone()),
            library_root,
            config,
            history,
        )
    }

    /// Open the first-run picker, free to roam the filesystem from `start`.
    pub fn setup(start: PathBuf, config: Config, history: History) -> Self {
        Self::with(Mode::Setup, None, start, config, history)
    }

    fn with(
        mode: Mode,
        library_root: Option<PathBuf>,
        cwd: PathBuf,
        config: Config,
        history: History,
    ) -> Self {
        let mut app = Self {
            mode,
            library_root,
            cwd,
            entries: Vec::new(),
            images: Vec::new(),
            selected: 0,
            menu: 0,
            recent: 0,
            history,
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
        app.menu_fix();
        app
    }

    /// Whether `cwd` changed since the last check; consumes the flag so the
    /// caller (which owns the loader) can clear its index-keyed cache once.
    pub fn take_dir_changed(&mut self) -> bool {
        std::mem::take(&mut self.dir_changed)
    }

    /// Rebuild `entries` + `images` from the current `cwd` and reset selection.
    fn rescan(&mut self) {
        self.apply(scan::scan_dir(&self.cwd));
    }

    fn apply(&mut self, listing: Listing) {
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
            Mode::Dashboard => self.on_key_dashboard(key.code),
            Mode::Browse | Mode::Setup => self.on_key_list(key.code),
            Mode::Recent => self.on_key_recent(key.code),
            Mode::View => self.on_key_view(key.code),
        }
    }

    /// Browse and Setup share list keys; Setup opens only directories and
    /// adds `s` to save the library.
    fn on_key_list(&mut self, code: KeyCode) {
        let setup = self.mode == Mode::Setup;
        match code {
            KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('q') | KeyCode::Esc => self.mode = Mode::Dashboard,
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

    fn on_key_dashboard(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.menu_move(1),
            KeyCode::Char('k') | KeyCode::Up => self.menu_move(-1),
            KeyCode::Char('g') | KeyCode::Home => self.menu = 0,
            KeyCode::Char('G') | KeyCode::End => self.menu = MENU.len() - 1,
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => {
                self.activate_menu(MENU[self.menu].action);
            }
            KeyCode::Char(c @ '1'..='9') => {
                let i = c as usize - '1' as usize;
                if i < DASHBOARD_RECENT {
                    self.open_recent(i);
                }
            }
            KeyCode::Char(c) => {
                if let Some(item) = MENU.iter().find(|m| m.key == c && self.menu_enabled(m)) {
                    self.activate_menu(item.action);
                }
            }
            _ => {}
        }
    }

    /// Step the menu selection by `step`, skipping disabled entries; stays put
    /// when no enabled entry lies that way.
    fn menu_move(&mut self, step: isize) {
        let mut i = self.menu;
        while let Some(next) = i.checked_add_signed(step).filter(|&n| n < MENU.len()) {
            i = next;
            if self.menu_enabled(&MENU[i]) {
                self.menu = i;
                return;
            }
        }
    }

    /// Whether `item` can be picked now: built, and for Continue and Recent,
    /// something has been read.
    pub fn menu_enabled(&self, item: &MenuItem) -> bool {
        item.enabled
            && !(matches!(item.action, Action::Continue | Action::Recent)
                && self.history.is_empty())
    }

    /// Move the menu cursor off a disabled entry, to the first enabled one.
    fn menu_fix(&mut self) {
        if !self.menu_enabled(&MENU[self.menu]) {
            self.menu = MENU.iter().position(|m| self.menu_enabled(m)).unwrap_or(0);
        }
    }

    fn activate_menu(&mut self, action: Action) {
        match action {
            Action::Continue => self.open_recent(0),
            Action::Recent => {
                self.recent = 0;
                self.mode = Mode::Recent;
            }
            Action::Library if self.library_root.is_some() => self.mode = Mode::Browse,
            Action::Library => self.mode = Mode::Setup,
            Action::Quit => self.quit = true,
            Action::Open | Action::Options => {}
        }
    }

    fn on_key_recent(&mut self, code: KeyCode) {
        let last = self.history.reads().len().saturating_sub(1);
        match code {
            KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('q') | KeyCode::Esc => self.mode = Mode::Dashboard,
            KeyCode::Char('j') | KeyCode::Down => self.recent = (self.recent + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => self.recent = self.recent.saturating_sub(1),
            KeyCode::Char('g') | KeyCode::Home => self.recent = 0,
            KeyCode::Char('G') | KeyCode::End => self.recent = last,
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => {
                self.open_recent(self.recent);
                self.recent = self
                    .recent
                    .min(self.history.reads().len().saturating_sub(1));
            }
            _ => {}
        }
    }

    /// Open the `i`th most recent read, if there is one.
    fn open_recent(&mut self, i: usize) {
        if let Some(read) = self.history.reads().get(i) {
            let (dir, page) = (read.dir.clone(), read.page);
            self.open_read(dir, page);
        }
    }

    /// Show `dir` in View at `page` (clamped), with the list cursor on that
    /// page. A folder that is gone or has no pages is dropped from the
    /// history instead, and nothing else changes; returns whether it opened.
    fn open_read(&mut self, dir: PathBuf, page: usize) -> bool {
        let listing = if dir.is_dir() {
            scan::scan_dir(&dir)
        } else {
            Listing::default()
        };
        if listing.images.is_empty() {
            self.history.remove(&dir);
            self.menu_fix();
            return false;
        }
        self.cwd = dir;
        self.dir_changed = true;
        self.shown = None;
        self.apply(listing);
        let page = page.min(self.images.len() - 1);
        self.selected = self.entries.len() - self.images.len() + page;
        self.mode = Mode::View;
        self.goto_page(page);
        true
    }

    fn on_key_view(&mut self, code: KeyCode) {
        // `gg` (a second `g`) pans to the top; a lone `g` arms it.
        let was_g = self.pending_g;
        self.pending_g = false;
        match code {
            KeyCode::Char('Q') => self.quit = true,
            KeyCode::Esc | KeyCode::Char('q') => {
                self.mode = Mode::Browse;
                let _ = self.history.save();
            }
            KeyCode::Char('n' | ' ') => self.page_next(),
            KeyCode::Char('p') => self.page_prev(),
            KeyCode::Char(']') => self.open_chapter(1, 0),
            KeyCode::Char('[') => self.open_chapter(-1, 0),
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
                let saved = self.history.get(&path).map(|r| r.page);
                if !saved.is_some_and(|page| self.open_read(path.clone(), page)) {
                    self.enter_dir(path);
                }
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

    /// Next page, rolling over into the next chapter at page 1.
    fn page_next(&mut self) {
        if self.page + 1 < self.images.len() {
            self.goto_page(self.page + 1);
        } else {
            self.open_chapter(1, 0);
        }
    }

    /// Previous page, rolling back into the previous chapter's last page.
    fn page_prev(&mut self) {
        if self.page > 0 {
            self.goto_page(self.page - 1);
        } else {
            self.open_chapter(-1, usize::MAX);
        }
    }

    /// The nearest sibling folder with pages, `step` places away in browse
    /// order; none at the library root, so chapters never leave the library.
    fn sibling(&self, step: isize) -> Option<PathBuf> {
        if self.library_root.as_deref() == Some(self.cwd.as_path()) {
            return None;
        }
        let dirs = scan::scan_dir(self.cwd.parent()?).dirs;
        let mut i = dirs.iter().position(|d| *d == self.cwd)?;
        while let Some(next) = i.checked_add_signed(step).filter(|&n| n < dirs.len()) {
            i = next;
            if !scan::scan_dir(&dirs[i]).images.is_empty() {
                return Some(dirs[i].clone());
            }
        }
        None
    }

    /// Open the chapter `step` folders away at `page` (clamped).
    fn open_chapter(&mut self, step: isize, page: usize) {
        if let Some(dir) = self.sibling(step) {
            self.open_read(dir, page);
        }
    }

    /// Jump to `page`, keeping the current fit and zoom but resetting the pan to
    /// the top-left of the new page.
    fn goto_page(&mut self, page: usize) {
        self.page = page;
        if self.mode == Mode::View {
            self.history.record(&self.cwd, page, self.images.len());
        }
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
        let mut app = App::home(root.clone(), Config::default(), History::default());
        press(&mut app, KeyCode::Char('b'));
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
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(app.mode, Mode::Dashboard);
        assert!(!app.quit);
        press(&mut app, KeyCode::Char('b'));
        press(&mut app, KeyCode::Char('Q'));
        assert!(app.quit);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dashboard_keys() {
        let root = scan::fixture::tree("dashboard", &["a"], &[]);
        let mut app = App::home(root.clone(), Config::default(), History::default());
        let on = |app: &App| MENU[app.menu].action;
        assert_eq!((app.mode, on(&app)), (Mode::Dashboard, Action::Library));
        press(&mut app, KeyCode::Char('k'));
        assert_eq!(on(&app), Action::Library, "Continue needs history");
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(on(&app), Action::Quit, "skips soon and empty Recent");
        press(&mut app, KeyCode::Down);
        assert_eq!(on(&app), Action::Quit);
        press(&mut app, KeyCode::Up);
        assert_eq!(on(&app), Action::Library);
        for c in ['c', 'o', 'r', 's', '1'] {
            press(&mut app, KeyCode::Char(c));
        }
        assert_eq!((app.mode, app.quit), (Mode::Dashboard, false));

        press(&mut app, KeyCode::Enter);
        assert_eq!(app.mode, Mode::Browse);
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.mode, Mode::Dashboard);
        press(&mut app, KeyCode::Char('b'));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::Browse, root.join("a")));
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('q'));
        assert!(app.quit);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn history_resumes_and_lists_reads() {
        let root = scan::fixture::tree(
            "history",
            &["v1", "v2"],
            &["v1/1.png", "v1/2.png", "v1/3.png", "v2/1.png"],
        );
        let mut history = History::default();
        history.record(&root.join("gone"), 0, 5);
        history.record(&root.join("v1"), 7, 9);
        let mut app = App::home(root.clone(), Config::default(), history);
        let on = |app: &App| MENU[app.menu].action;
        assert_eq!(on(&app), Action::Continue);

        press(&mut app, KeyCode::Char('c'));
        assert_eq!((app.mode, app.page), (Mode::View, 2), "page clamped");
        assert_eq!(app.selected, 2, "cursor on the resumed page");
        assert!(app.history.get(&root.join("v1")).unwrap().done);
        press(&mut app, KeyCode::Char('p'));
        press(&mut app, KeyCode::Char('q'));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::Browse, root.join("v1")));

        press(&mut app, KeyCode::Char('h'));
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            (app.mode, app.cwd.clone()),
            (Mode::Browse, root.join("v2")),
            "unread: list"
        );
        press(&mut app, KeyCode::Enter);
        assert_eq!((app.mode, app.page), (Mode::View, 0));
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('h'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            (app.mode, app.cwd.clone(), app.page),
            (Mode::View, root.join("v1"), 1),
            "read v1 resumes from Browse"
        );
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('q'));

        let dirs: Vec<_> = app.history.reads().iter().map(|r| r.dir.clone()).collect();
        assert_eq!(dirs, [root.join("v1"), root.join("v2"), root.join("gone")]);
        press(&mut app, KeyCode::Char('2'));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::View, root.join("v2")));
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('q'));

        press(&mut app, KeyCode::Char('r'));
        assert_eq!(app.mode, Mode::Recent);
        press(&mut app, KeyCode::Char('G'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.mode, Mode::Recent, "missing folder does not open");
        assert!(app.history.get(&root.join("gone")).is_none());
        assert_eq!(app.recent, 1);
        press(&mut app, KeyCode::Char('g'));
        press(&mut app, KeyCode::Char('l'));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::View, root.join("v2")));
        press(&mut app, KeyCode::Char('Q'));
        assert!(app.quit);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn chapter_keys() {
        let root = scan::fixture::tree(
            "chapters",
            &["ch1", "ch2", "ch3"],
            &["ch1/1.png", "ch1/2.png", "ch3/1.png", "cover.png"],
        );
        let mut app = App::home(root.clone(), Config::default(), History::default());
        press(&mut app, KeyCode::Char('b'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Enter);
        assert_eq!((app.mode, app.cwd.clone()), (Mode::View, root.join("ch1")));

        press(&mut app, KeyCode::Char('n'));
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(
            (app.cwd.clone(), app.page),
            (root.join("ch3"), 0),
            "skips empty ch2"
        );
        press(&mut app, KeyCode::Char('p'));
        assert_eq!(
            (app.cwd.clone(), app.page),
            (root.join("ch1"), 1),
            "last page"
        );
        press(&mut app, KeyCode::Char(']'));
        press(&mut app, KeyCode::Char(']'));
        assert_eq!((app.cwd.clone(), app.page), (root.join("ch3"), 0), "no ch4");
        press(&mut app, KeyCode::Char(' '));
        assert_eq!(app.cwd, root.join("ch3"));
        press(&mut app, KeyCode::Char('['));
        assert_eq!((app.cwd.clone(), app.page), (root.join("ch1"), 0));

        let dirs: Vec<_> = app.history.reads().iter().map(|r| r.dir.clone()).collect();
        assert_eq!(dirs, [root.join("ch1"), root.join("ch3")]);

        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('h'));
        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Enter);
        assert_eq!((app.mode, app.cwd.clone()), (Mode::View, root.clone()));
        for c in [']', '[', 'n', 'p'] {
            press(&mut app, KeyCode::Char(c));
        }
        assert_eq!(
            (app.cwd.clone(), app.page),
            (root.clone(), 0),
            "root has no chapters"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn setup_keys() {
        let root = scan::fixture::tree("setup", &["a"], &["1.png"]);
        let mut app = App::setup(root.clone(), Config::default(), History::default());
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
        assert_eq!(app.mode, Mode::Dashboard);
        press(&mut app, KeyCode::Char('b'));
        assert_eq!(app.mode, Mode::Setup, "no library yet");
        press(&mut app, KeyCode::Char('Q'));
        assert!(app.quit);
        let _ = std::fs::remove_dir_all(&root);
    }
}
