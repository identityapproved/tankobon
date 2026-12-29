use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui_image::protocol::Protocol;

use crate::bookmarks::Bookmarks;
use crate::config::{Config, RemoveDone};
use crate::debug;
use crate::geometry::{self, FitMode, Geometry};
use crate::history::{History, Read};
use crate::loader::Loader;
use crate::options::SETTINGS;
use crate::render::{Job, Rendered, Renderer};
use crate::scan::{self, Entry, EntryKind, Listing};

const ZOOM_MIN: f32 = 0.25;
const ZOOM_MAX: f32 = 8.0;
const ZOOM_STEP: f32 = 1.25;

/// Which screen the app is currently showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Home screen: title art, menu, recent reads.
    Dashboard,
    /// Library file browser: subdirectories and pages of the current directory.
    Browse,
    /// A single page, shown full-screen.
    View,
    /// First-run picker: free filesystem navigation to choose the library root.
    Setup,
    /// Reading history, less what `remove_done` drops.
    Recent,
    /// Bookmarked pages and volumes.
    Bookmarks,
    /// Free file browser for folders outside the library.
    Open,
    /// Settings, saved to the config as they change.
    Options,
}

/// What a dashboard menu entry does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Continue,
    Library,
    Open,
    Recent,
    Bookmarks,
    Options,
    Quit,
}

/// One dashboard menu row; the UI draws from the same table.
pub struct MenuItem {
    pub action: Action,
    pub key: char,
    pub label: &'static str,
}

/// Recent reads the dashboard lists and opens with keys `1`..
pub const DASHBOARD_RECENT: usize = 5;

/// Newest bookmarks the dashboard lists when there is room.
pub const DASHBOARD_BOOKMARKS: usize = 3;

pub const MENU: &[MenuItem] = &[
    MenuItem::new(Action::Continue, 'c', "Continue"),
    MenuItem::new(Action::Library, 'b', "Library"),
    MenuItem::new(Action::Open, 'o', "Open"),
    MenuItem::new(Action::Recent, 'r', "Recent"),
    MenuItem::new(Action::Bookmarks, 'm', "Bookmarks"),
    MenuItem::new(Action::Options, 's', "Options"),
    MenuItem::new(Action::Quit, 'q', "Quit"),
];

impl MenuItem {
    const fn new(action: Action, key: char, label: &'static str) -> Self {
        Self { action, key, label }
    }
}

/// An encoded page window ready to draw.
pub struct Shown {
    pub protocol: Protocol,
    pub cells: (u16, u16),
}

/// One picture on screen, View's page or the preview: what it shows and
/// when it needs a new render.
#[derive(Default)]
pub struct Pane {
    /// Last encoded window from the render worker (may lag the state by one
    /// render; kept on screen instead of blanking).
    pub shown: Option<Shown>,
    /// True when the source failed to decode (vs. still loading).
    pub failed: bool,
    /// Set when a new render must be submitted next refresh.
    dirty: bool,
    /// Last viewport size in pixels.
    vp: (u32, u32),
    /// `render_max_edge` from the config: longest encoded edge.
    cap: Option<u32>,
}

impl Pane {
    fn new(cap: Option<u32>) -> Self {
        Self {
            dirty: true,
            cap,
            ..Self::default()
        }
    }

    /// Submit a render of loader entry `index` into `inner` when the viewport
    /// changed or a render was requested. `place` picks fit, zoom and offset
    /// from the source and viewport sizes (px). Returns the geometry used.
    fn refresh(
        &mut self,
        font: (u16, u16),
        inner: Rect,
        loader: &Loader,
        index: usize,
        renderer: &mut Renderer,
        place: impl FnOnce((u32, u32), (u32, u32)) -> (FitMode, f32, (i64, i64)),
    ) -> Option<Geometry> {
        let vp = (
            u32::from(inner.width) * u32::from(font.0),
            u32::from(inner.height) * u32::from(font.1),
        );
        if vp != self.vp {
            self.vp = vp;
            self.dirty = true;
        }
        if !self.dirty || vp.0 == 0 || vp.1 == 0 {
            return None;
        }
        let Some(source) = loader.get(index) else {
            // Not decoded yet (or failed): stay dirty and retry next frame.
            self.failed = loader.failed(index);
            return None;
        };
        self.failed = false;
        let src = (source.width(), source.height());
        let (fit, zoom, off) = place(src, vp);
        let geom = geometry::geometry(src, vp, fit, zoom, off, self.cap);
        renderer.submit(Job {
            source: source.clone(),
            geom,
            cells: geom.cells(font),
        });
        self.dirty = false;
        Some(geom)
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
}

/// Preview pane state for the list screens. Decoded and rendered by their
/// own loader and renderer, so View's page cache stays untouched.
#[derive(Default)]
pub struct Preview {
    /// Selected entry the preview was resolved for, with the page left at in
    /// Recent; rescans only on change.
    key: Option<(PathBuf, Option<usize>)>,
    /// Image shown for that entry, `None` when it has no pages.
    pub path: Option<PathBuf>,
    pub pane: Pane,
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
    /// Selected row of the Recent or Bookmarks screen.
    pub saved: usize,
    /// Selected row of the Options screen.
    pub option: usize,
    /// Outcome of the last key, shown in the status line until the next one.
    pub notice: Option<String>,
    /// Where each folder was left; saved on leaving View and on quit.
    pub history: History,
    /// Kept spots; saved on every change.
    pub bookmarks: Bookmarks,
    /// Folder each list screen (Browse, Open) was left in, so it reopens
    /// there.
    left_in: HashMap<Mode, PathBuf>,
    /// Entry the cursor was on in each visited folder, restored on return.
    cursors: HashMap<PathBuf, PathBuf>,
    pub preview: Preview,
    /// Screen View returns to; `None` is the list the folder belongs to.
    back: Option<Mode>,
    pub page: usize,
    pub quit: bool,
    /// The page shown in View.
    pub view: Pane,
    /// Fit strategy for the current page.
    pub view_fit: FitMode,
    /// Zoom multiplier on top of the fit scale.
    view_zoom: f32,
    /// Pan offset into the scaled image, in scaled-image pixels.
    view_off: (i64, i64),
    /// True after a lone `g`, so the next `g` (gg) pans to the top.
    pending_g: bool,
    /// Loaded config; saved back whole so unknown-to-this-screen fields survive.
    config: Config,
    /// Set when `cwd` changed, so the loader's index-keyed cache can be cleared.
    dir_changed: bool,
    /// Set when a setting changed, so `main` can rebuild its renderers.
    settings_changed: bool,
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
            saved: 0,
            option: 0,
            notice: None,
            settings_changed: false,
            history,
            bookmarks: Bookmarks::default(),
            left_in: HashMap::new(),
            cursors: HashMap::new(),
            preview: Preview::default(),
            back: None,
            page: 0,
            quit: false,
            view: Pane::new(config.render_max_edge),
            view_fit: config.fit(),
            view_zoom: 1.0,
            view_off: (0, 0),
            pending_g: false,
            config,
            dir_changed: false,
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

    /// Whether a setting changed since the last check; consumes the flag.
    pub fn take_settings_changed(&mut self) -> bool {
        std::mem::take(&mut self.settings_changed)
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// List row of the current page (images follow the folders).
    fn page_row(&self) -> usize {
        self.entries.len() - self.images.len() + self.page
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
        let place = (self.view_fit, self.view_zoom, self.view_off);
        if let Some(geom) = self
            .view
            .refresh(font, inner, loader, self.page, renderer, |_, _| place)
        {
            self.view_off = geom.off;
        }
    }

    /// Whether the current screen has a preview pane.
    pub fn wants_preview(&self) -> bool {
        self.config.preview()
            && matches!(
                self.mode,
                Mode::Browse | Mode::Open | Mode::Setup | Mode::Recent
            )
    }

    /// Resolve the preview for the selected entry: an image is itself, a
    /// folder its own first page (none for a folder of folders), a recent read
    /// the page it was left at. True when the selection changed, so the caller
    /// can restart the decode of `preview.path`.
    pub fn sync_preview(&mut self) -> bool {
        let (key, is_image) = if self.mode == Mode::Recent {
            let read = self.reads(Mode::Recent).nth(self.saved);
            (read.map(|r| (r.dir.clone(), Some(r.page))), false)
        } else {
            let entry = self.entries.get(self.selected);
            (
                entry.map(|e| (e.path.clone(), None)),
                entry.is_some_and(|e| e.kind == EntryKind::Image),
            )
        };
        if key == self.preview.key {
            return false;
        }
        let path = key.as_ref().and_then(|(path, page)| {
            if is_image {
                return Some(path.clone());
            }
            let mut images = scan::scan_dir(path).images;
            // Clamped like open_read: pages may have been removed since.
            let last = images.len().checked_sub(1)?;
            Some(images.swap_remove(page.unwrap_or(0).min(last)))
        });
        self.preview = Preview {
            key,
            path,
            pane: Pane::new(self.config.render_max_edge),
        };
        true
    }

    /// Submit a render of the decoded preview (loader index 0), fitted inside
    /// `inner` by whichever side binds.
    pub fn refresh_preview(
        &mut self,
        font: (u16, u16),
        loader: &Loader,
        renderer: &mut Renderer,
        inner: Rect,
    ) {
        self.preview
            .pane
            .refresh(font, inner, loader, 0, renderer, |(w, h), (vw, vh)| {
                let wide = u64::from(w) * u64::from(vh) > u64::from(h) * u64::from(vw);
                let fit = if wide {
                    FitMode::Width
                } else {
                    FitMode::Height
                };
                (fit, 1.0, (0, 0))
            });
    }

    /// Request a new render on the next refresh.
    fn mark(&mut self) {
        self.view.dirty = true;
    }

    /// Number of browse rows.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the current directory has no pages to view.
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// Reads listed on `screen` (Dashboard or Recent), newest first, without
    /// the finished ones where `remove_done` drops them.
    pub fn reads(&self, screen: Mode) -> impl Iterator<Item = &Read> {
        let drop_done = match self.config.remove_done() {
            RemoveDone::All => true,
            RemoveDone::Home => screen == Mode::Dashboard,
            RemoveDone::Off => false,
        };
        let reads = self.history.reads().iter();
        reads.filter(move |r| !(drop_done && r.finished()))
    }

    /// Current zoom as a whole percentage, for the status bar.
    pub fn zoom_percent(&self) -> u32 {
        (self.view_zoom * 100.0).round() as u32
    }

    /// Dispatch a key press to the handler for the current mode.
    pub fn on_key(&mut self, key: KeyEvent) {
        self.notice = None;
        let before = self.mode;
        match self.mode {
            Mode::Dashboard => self.on_key_dashboard(key.code),
            Mode::Browse | Mode::Setup | Mode::Open => self.on_key_list(key.code),
            Mode::Recent | Mode::Bookmarks => self.on_key_saved(key.code),
            Mode::View => self.on_key_view(key.code),
            Mode::Options => self.on_key_options(key.code),
        }
        if self.mode != before {
            debug!("mode {before:?} -> {:?} on {:?}", self.mode, key.code);
            if self.mode == Mode::Dashboard {
                // Reading or a setting may have emptied a recent list.
                self.menu_fix();
            }
        }
    }

    /// Browse, Setup and Open share list keys; Setup opens only directories
    /// and adds `s` to save the library.
    fn on_key_list(&mut self, code: KeyCode) {
        let setup = self.mode == Mode::Setup;
        match code {
            KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('q') | KeyCode::Esc => {
                self.left_in.insert(self.mode, self.cwd.clone());
                self.mode = Mode::Dashboard;
            }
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

    /// Whether `item` can be picked now: Continue and Recent need a read
    /// to list, Bookmarks something marked.
    pub fn menu_enabled(&self, item: &MenuItem) -> bool {
        match item.action {
            Action::Continue => self.reads(Mode::Dashboard).next().is_some(),
            Action::Recent => self.reads(Mode::Recent).next().is_some(),
            Action::Bookmarks => !self.bookmarks.list().is_empty(),
            _ => true,
        }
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
                self.saved = 0;
                self.mode = Mode::Recent;
            }
            Action::Bookmarks => {
                self.saved = 0;
                self.mode = Mode::Bookmarks;
            }
            Action::Library => match self.library_root.clone() {
                Some(root) => self.reopen(Mode::Browse, root),
                None => self.mode = Mode::Setup,
            },
            Action::Open => self.reopen(Mode::Open, home_dir()),
            Action::Options => self.mode = Mode::Options,
            Action::Quit => self.quit = true,
        }
    }

    /// Recent and Bookmarks share list keys; Bookmarks adds `d` to delete.
    fn on_key_saved(&mut self, code: KeyCode) {
        let last = self.saved_len().saturating_sub(1);
        match code {
            KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('q') | KeyCode::Esc => self.mode = Mode::Dashboard,
            KeyCode::Char('j') | KeyCode::Down => self.saved = (self.saved + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => self.saved = self.saved.saturating_sub(1),
            KeyCode::Char('g') | KeyCode::Home => self.saved = 0,
            KeyCode::Char('G') | KeyCode::End => self.saved = last,
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => {
                if self.mode == Mode::Bookmarks {
                    self.open_bookmark(self.saved);
                } else {
                    self.open_recent(self.saved);
                }
            }
            KeyCode::Char('d') if self.mode == Mode::Bookmarks => {
                self.bookmarks.remove(self.saved);
                self.save_bookmarks("bookmark removed".to_string());
            }
            _ => {}
        }
        // A missing folder or a delete may have shortened the list; View clamps
        // on the way back.
        if self.mode != Mode::View {
            self.clamp_saved();
        }
    }

    fn clamp_saved(&mut self) {
        self.saved = self.saved.min(self.saved_len().saturating_sub(1));
    }

    /// Rows of the saved list on screen, Recent or Bookmarks.
    fn saved_len(&self) -> usize {
        if self.mode == Mode::Bookmarks {
            self.bookmarks.list().len()
        } else {
            self.reads(Mode::Recent).count()
        }
    }

    /// Open the `i`th bookmark. One whose folder is gone stays listed: the
    /// drive may just not be mounted.
    fn open_bookmark(&mut self, i: usize) {
        let Some(mark) = self.bookmarks.list().get(i).cloned() else {
            return;
        };
        // Checked first: open_read forgets the history of a missing folder.
        if !mark.dir.is_dir() || !self.open_read(mark.dir.clone(), mark.page.unwrap_or(0)) {
            self.notice = Some(format!("no pages in {}", mark.dir.display()));
        }
    }

    /// Set or clear the bookmark on `page` of the open volume (`None`: on the
    /// volume itself).
    fn toggle_bookmark(&mut self, page: Option<usize>) {
        // Keep the Bookmarks cursor on its row for the way back.
        let row = self.bookmarks.list().get(self.saved).cloned();
        let set = self.bookmarks.toggle(&self.cwd, page);
        let moved = self
            .bookmarks
            .list()
            .iter()
            .position(|b| Some(b) == row.as_ref());
        self.saved = moved.unwrap_or(self.saved);
        self.save_bookmarks(match (set, page) {
            (true, Some(p)) => format!("bookmarked p.{}", p + 1),
            (true, None) => "bookmarked volume".to_string(),
            (false, _) => "bookmark removed".to_string(),
        });
    }

    /// Save after a change, reporting `done` or why it failed.
    fn save_bookmarks(&mut self, done: String) {
        self.notice = Some(match self.bookmarks.save() {
            Ok(()) => done,
            Err(e) => format!("not saved: {e}"),
        });
        self.menu_fix();
    }

    /// Open the `i`th read listed on the current screen, if there is one.
    fn open_recent(&mut self, i: usize) {
        let read = self.reads(self.mode).nth(i);
        if let Some((dir, page)) = read.map(|r| (r.dir.clone(), r.page)) {
            self.open_read(dir, page);
        }
    }

    /// Show list screen `mode` in the folder it was left in, else `start`.
    /// Browse never reopens outside the library.
    fn reopen(&mut self, mode: Mode, start: PathBuf) {
        let dir = match self.left_in.get(&mode) {
            Some(dir) if mode != Mode::Browse || dir.starts_with(&start) => dir.clone(),
            _ => start,
        };
        if dir != self.cwd {
            self.enter_dir(dir);
        }
        self.mode = mode;
    }

    fn on_key_options(&mut self, code: KeyCode) {
        let setting = &SETTINGS[self.option];
        match code {
            KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('q') | KeyCode::Esc => self.mode = Mode::Dashboard,
            KeyCode::Char('j') | KeyCode::Down => {
                self.option = (self.option + 1).min(SETTINGS.len() - 1);
            }
            KeyCode::Char('k') | KeyCode::Up => self.option = self.option.saturating_sub(1),
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Enter => {
                (setting.step)(&mut self.config, 1);
                self.apply_settings();
            }
            KeyCode::Char('h') | KeyCode::Left => {
                (setting.step)(&mut self.config, -1);
                self.apply_settings();
            }
            KeyCode::Char('r') => {
                (setting.reset)(&mut self.config);
                self.apply_settings();
            }
            _ => {}
        }
    }

    /// Save the changed config and push it into the running state; `main`
    /// rebuilds its renderers on `take_settings_changed`.
    fn apply_settings(&mut self) {
        let setting = &SETTINGS[self.option];
        debug!(
            "setting {} = {}",
            setting.label,
            (setting.get)(&self.config)
        );
        self.notice = self.config.save().err().map(|e| format!("not saved: {e}"));
        let cap = self.config.render_max_edge;
        for pane in [&mut self.view, &mut self.preview.pane] {
            pane.cap = cap;
            pane.dirty = true;
        }
        self.settings_changed = true;
    }

    /// Leave View for the screen it was opened from.
    fn close_view(&mut self) {
        self.selected = self.page_row();
        self.mode = self.back.take().unwrap_or_else(|| self.list_mode());
        if self.mode == Mode::Recent {
            // Reading moved the folder to the top, or off the list when done.
            let row = self.reads(Mode::Recent).position(|r| r.dir == self.cwd);
            self.saved = row.unwrap_or(self.saved);
        }
        if matches!(self.mode, Mode::Recent | Mode::Bookmarks) {
            self.clamp_saved();
            if self.saved_len() == 0 {
                self.mode = Mode::Dashboard;
            }
        }
        let _ = self.history.save();
    }

    /// The list a folder belongs to: Browse inside the library, Open outside.
    fn list_mode(&self) -> Mode {
        match &self.library_root {
            Some(root) if self.cwd.starts_with(root) => Mode::Browse,
            _ => Mode::Open,
        }
    }

    /// Open `path` from the command line: a folder with pages in View at its
    /// saved page, an image at its own page, anything else as an Open list.
    pub fn open_path(&mut self, path: &Path) {
        let (dir, page) = if path.is_file() {
            let Some(dir) = path.parent() else { return };
            let page = scan::scan_dir(dir).images.iter().position(|p| p == path);
            (dir.to_path_buf(), page)
        } else {
            (path.to_path_buf(), None)
        };
        let page = page.or_else(|| self.history.get(&dir).map(|r| r.page));
        if !self.open_read(dir.clone(), page.unwrap_or(0)) {
            self.enter_dir(dir);
            self.mode = Mode::Open;
        }
        self.back = None;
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
        self.switch_dir(dir, listing);
        self.page = page.min(self.images.len() - 1);
        self.selected = self.page_row();
        let page = self.page;
        // Chapter changes inside View keep where it was opened from.
        if self.mode != Mode::View {
            let screens = [Mode::Dashboard, Mode::Recent, Mode::Bookmarks];
            self.back = Some(self.mode).filter(|m| screens.contains(m));
        }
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
                self.close_view();
            }
            KeyCode::Char('n' | ' ') => self.page_next(),
            KeyCode::Char('p') => self.page_prev(),
            KeyCode::Char('m') => self.toggle_bookmark(Some(self.page)),
            KeyCode::Char('M') => self.toggle_bookmark(None),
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
        let step_x = (self.view.vp.0 / 10).max(1) as i64;
        let step_y = (self.view.vp.1 / 10).max(1) as i64;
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
        let (vw, vh) = self.view.vp;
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
                    self.back = None;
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
        let listing = scan::scan_dir(&path);
        self.switch_dir(path, listing);
    }

    /// Make `dir` (already scanned as `listing`) the current folder. The
    /// cursor goes back where it was in `dir`, or onto the folder just left
    /// when stepping up, as yazi does.
    fn switch_dir(&mut self, dir: PathBuf, listing: Listing) {
        if self.mode == Mode::View {
            self.selected = self.page_row();
        }
        if let Some(entry) = self.entries.get(self.selected) {
            self.cursors.insert(self.cwd.clone(), entry.path.clone());
        }
        let left = std::mem::replace(&mut self.cwd, dir);
        debug!(
            "folder {}: {} entries, {} pages",
            self.cwd.display(),
            listing.dirs.len() + listing.images.len(),
            listing.images.len()
        );
        self.dir_changed = true;
        // Page indices repeat across directories: forget renders of the old one.
        self.view.shown = None;
        self.view_fit = self.config.fit();
        self.apply(listing);
        let target = if left.parent() == Some(self.cwd.as_path()) {
            Some(&left)
        } else {
            self.cursors.get(&self.cwd)
        };
        if let Some(i) = target.and_then(|t| self.entries.iter().position(|e| e.path == *t)) {
            self.selected = i;
        }
    }

    /// Step up to the parent directory. In Browse, refuse to go above the
    /// library root; Setup and Open roam up to the filesystem root.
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
        let _ = self.config.save();
        self.library_root = Some(library);
        self.mode = Mode::Browse;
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

/// Best-effort home directory, falling back to the current directory.
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::Bookmark;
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
        assert_eq!(on(&app), Action::Open);
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(on(&app), Action::Options, "skips empty Recent");
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Down);
        assert_eq!(on(&app), Action::Quit);
        press(&mut app, KeyCode::Up);
        press(&mut app, KeyCode::Up);
        press(&mut app, KeyCode::Up);
        assert_eq!(on(&app), Action::Library);
        for c in ['c', 'r', '1'] {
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
            &["v1/1.png", "v1/2.png", "v1/3.png", "v2/1.png", "v2/2.png"],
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
        assert_eq!(app.mode, Mode::Dashboard, "back where Continue was");

        press(&mut app, KeyCode::Char('b'));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::Browse, root.clone()));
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
        assert_eq!(
            app.entries[app.selected].path,
            root.join("v2"),
            "lands on v2"
        );
        press(&mut app, KeyCode::Char('k'));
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

        press(&mut app, KeyCode::Char('r'));
        assert_eq!(app.mode, Mode::Recent);
        press(&mut app, KeyCode::Char('G'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.mode, Mode::Recent, "missing folder does not open");
        assert!(app.history.get(&root.join("gone")).is_none());
        assert_eq!(app.saved, 1);
        press(&mut app, KeyCode::Char('g'));
        press(&mut app, KeyCode::Char('l'));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::View, root.join("v2")));
        press(&mut app, KeyCode::Char('Q'));
        assert!(app.quit);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finished_reads_leave_the_recent_lists() {
        let pages = ["v1/1.png", "v1/2.png", "v2/1.png", "v2/2.png"];
        let root = scan::fixture::tree("finished", &["v1", "v2"], &pages);
        let (v1, v2) = (root.join("v1"), root.join("v2"));
        let mut history = History::default();
        history.record(&v1, 0, 2);
        history.record(&v2, 0, 2);
        let mut app = App::home(root.clone(), Config::default(), history);
        let listed = |app: &App, screen| -> Vec<PathBuf> {
            app.reads(screen).map(|r| r.dir.clone()).collect()
        };
        let both = vec![v2.clone(), v1.clone()];
        assert_eq!(listed(&app, Mode::Dashboard), both);

        press(&mut app, KeyCode::Char('c'));
        press(&mut app, KeyCode::Char('n'));
        press(&mut app, KeyCode::Char('q'));
        for screen in [Mode::Dashboard, Mode::Recent] {
            assert_eq!(listed(&app, screen), vec![v1.clone()], "{screen:?}");
        }
        assert!(app.history.get(&v2).unwrap().done, "history keeps it");

        app.config.remove_done = Some(RemoveDone::Home);
        assert_eq!(listed(&app, Mode::Dashboard), vec![v1.clone()]);
        assert_eq!(listed(&app, Mode::Recent), both);
        press(&mut app, KeyCode::Char('r'));
        app.sync_preview();
        assert_eq!(app.preview.path, Some(v2.join("2.png")));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.cwd, v2, "opens the row shown in Recent");
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('q'));

        app.config.remove_done = Some(RemoveDone::Off);
        assert_eq!(listed(&app, Mode::Dashboard), both);

        app.config.remove_done = None;
        press(&mut app, KeyCode::Char('1'));
        assert_eq!(app.cwd, v1, "1 opens the first row shown");
        press(&mut app, KeyCode::Char('n'));
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(listed(&app, Mode::Recent), Vec::<PathBuf>::new());
        assert_eq!(MENU[app.menu].action, Action::Library, "off Continue");
        for c in ['c', 'r', '1'] {
            press(&mut app, KeyCode::Char(c));
        }
        assert_eq!(app.mode, Mode::Dashboard, "nothing left to open");

        app.open_path(&v1);
        press(&mut app, KeyCode::Char('p'));
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(listed(&app, Mode::Recent), [v1], "rereading lists it");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn view_returns_to_where_it_was_opened() {
        let pages = ["v1/1.png", "v1/2.png", "v2/1.png", "v2/2.png", "v2/3.png"];
        let root = scan::fixture::tree("back", &["v1", "v2"], &pages);
        let (v1, v2) = (root.join("v1"), root.join("v2"));
        let mut history = History::default();
        history.record(&v1, 0, 2);
        history.record(&v2, 0, 3);
        let mut app = App::home(root.clone(), Config::default(), history);
        let at = |app: &App| (app.mode, app.saved);

        press(&mut app, KeyCode::Char('r'));
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Enter);
        assert_eq!((app.mode, app.cwd.clone()), (Mode::View, v1.clone()));
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(at(&app), (Mode::Recent, 0), "cursor follows v1 to the top");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char(']'));
        assert_eq!(app.cwd, v2);
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.mode, Mode::Recent, "also after a chapter change");
        press(&mut app, KeyCode::Char('G'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(at(&app), (Mode::Recent, 0), "finished v1 left the list");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(app.mode, Mode::Dashboard, "nothing left in Recent");

        for page in [2, 1, 0] {
            app.bookmarks.toggle(&v2, Some(page));
        }
        press(&mut app, KeyCode::Char('m'));
        press(&mut app, KeyCode::Char('G'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(at(&app), (Mode::Bookmarks, 2), "longer than Recent");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('M'));
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(at(&app), (Mode::Bookmarks, 3), "same row after an add");

        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('b'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(app.mode, Mode::Browse, "opened from the library");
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

    #[test]
    fn open_roams_and_returns() {
        let base = scan::fixture::tree(
            "open",
            &["lib/v1", "else/one"],
            &["lib/v1/1.png", "else/one/1.png", "else/one/2.png"],
        );
        let (lib, one) = (base.join("lib"), base.join("else/one"));
        let mut app = App::home(lib.clone(), Config::default(), History::default());
        app.left_in.insert(Mode::Open, base.join("else"));
        press(&mut app, KeyCode::Char('o'));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::Open, base.join("else")));
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.cwd, base, "Open roams freely");
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(app.mode, Mode::Dashboard);
        press(&mut app, KeyCode::Char('o'));
        assert_eq!(app.cwd, base, "Open resumes where it was left");

        app.open_path(&one);
        assert_eq!((app.mode, app.page), (Mode::View, 0));
        press(&mut app, KeyCode::Char('n'));
        press(&mut app, KeyCode::Char('q'));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::Open, one.clone()));
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('b'));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::Browse, lib.clone()));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(
            app.mode,
            Mode::Browse,
            "inside the library View returns to Browse"
        );

        app.open_path(&one.join("2.png"));
        assert_eq!(
            (app.mode, app.page, app.cwd.clone()),
            (Mode::View, 1, one.clone())
        );
        app.open_path(&one);
        assert_eq!(app.page, 1, "a folder resumes its saved page");
        app.open_path(&base.join("else"));
        assert_eq!((app.mode, app.cwd.clone()), (Mode::Open, base.join("else")));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn preview_targets() {
        let root = scan::fixture::tree(
            "preview",
            &["series/v1", "series/v2", "vol", "empty"],
            &["series/v2/1.png", "vol/a.png", "vol/b.png", "p.png"],
        );
        let mut app = App::home(root.clone(), Config::default(), History::default());
        press(&mut app, KeyCode::Char('b'));
        let mut target = || {
            assert!(app.sync_preview());
            let t = app.preview.path.clone();
            press(&mut app, KeyCode::Char('j'));
            t
        };
        assert_eq!(target(), None, "empty");
        assert_eq!(target(), None, "pages two levels down are not used");
        assert_eq!(target(), Some(root.join("vol/a.png")));
        assert_eq!(target(), Some(root.join("p.png")));
        assert!(!app.sync_preview(), "unchanged selection");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recent_previews_the_page_left_at() {
        let root = scan::fixture::tree(
            "preview-recent",
            &["v1", "v2"],
            &["v1/1.png", "v1/2.png", "v1/3.png", "v2/1.png"],
        );
        let mut history = History::default();
        history.record(&root.join("gone"), 1, 5);
        history.record(&root.join("v2"), 7, 9);
        history.record(&root.join("v1"), 1, 3);
        let mut app = App::home(root.clone(), Config::default(), history);
        press(&mut app, KeyCode::Char('b'));
        app.sync_preview();
        assert_eq!(app.preview.path, Some(root.join("v1/1.png")));
        press(&mut app, KeyCode::Char('q'));

        press(&mut app, KeyCode::Char('r'));
        assert!(app.wants_preview());
        assert!(app.sync_preview(), "same folder, other page");
        assert_eq!(app.preview.path, Some(root.join("v1/2.png")));
        assert!(!app.sync_preview(), "unchanged selection");
        press(&mut app, KeyCode::Char('j'));
        assert!(app.sync_preview());
        assert_eq!(app.preview.path, Some(root.join("v2/1.png")), "clamped");
        press(&mut app, KeyCode::Char('j'));
        assert!(app.sync_preview());
        assert_eq!(app.preview.path, None, "missing folder");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cursor_positions_are_remembered() {
        let root = scan::fixture::tree(
            "cursors",
            &["a", "b", "c/x", "c/y"],
            &["c/y/1.png", "c/y/2.png", "c/y/3.png"],
        );
        let mut app = App::home(root.clone(), Config::default(), History::default());
        let at = |app: &App| app.entries[app.selected].path.clone();
        press(&mut app, KeyCode::Char('b'));
        press(&mut app, KeyCode::Char('G'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('n'));
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(
            at(&app),
            root.join("c/y/3.png"),
            "back from View on the page read"
        );
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(at(&app), root.join("c/y"), "up lands on the folder left");
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(at(&app), root.join("c"));
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            at(&app),
            root.join("c/y"),
            "re-entering restores the cursor"
        );
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('b'));
        assert_eq!(at(&app), root.join("c/y"), "Library keeps its place");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('o'));
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('b'));
        assert_eq!(
            app.cwd,
            root.join("c/y"),
            "and its folder after a trip to Open"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn options_change_settings_live() {
        let root = scan::fixture::tree("options", &["v"], &["v/1.png"]);
        let mut app = App::home(root.clone(), Config::default(), History::default());
        press(&mut app, KeyCode::Char('s'));
        assert_eq!(app.mode, Mode::Options);
        press(&mut app, KeyCode::Char('l'));
        assert!(!app.config().preview() && app.take_settings_changed());
        assert!(!app.take_settings_changed(), "flag is consumed");
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.config().fit(), FitMode::Width);
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.view.cap, Some(800), "Max render edge reaches the pane");
        press(&mut app, KeyCode::Char('r'));
        assert_eq!(app.view.cap, None);
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('b'));
        assert!(!app.wants_preview(), "preview off in Browse");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Enter);
        assert_eq!((app.mode, app.view_fit), (Mode::View, FitMode::Width));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bookmarks_set_open_and_delete() {
        let root = scan::fixture::tree("bookmarks", &["v"], &["v/1.png", "v/2.png", "v/3.png"]);
        let vol = root.join("v");
        let mut app = App::home(root.clone(), Config::default(), History::default());
        press(&mut app, KeyCode::Char('m'));
        assert_eq!(app.mode, Mode::Dashboard, "no bookmarks yet");

        app.open_path(&vol.join("2.png"));
        press(&mut app, KeyCode::Char('m'));
        assert_eq!(app.notice.as_deref(), Some("bookmarked p.2"));
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.notice, None, "next key clears the notice");
        press(&mut app, KeyCode::Char('M'));
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('q'));

        press(&mut app, KeyCode::Char('m'));
        let marks: Vec<_> = app.bookmarks.list().iter().map(Bookmark::mark).collect();
        assert_eq!(
            (app.mode, marks),
            (Mode::Bookmarks, vec!["volume".into(), "p.2".into()])
        );
        press(&mut app, KeyCode::Char('j'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            (app.mode, app.page),
            (Mode::View, 1),
            "not the last read page"
        );
        press(&mut app, KeyCode::Char('m'));
        assert_eq!(app.bookmarks.list().len(), 1, "m again removes it");
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('q'));

        std::fs::remove_dir_all(&vol).unwrap();
        press(&mut app, KeyCode::Char('m'));
        press(&mut app, KeyCode::Enter);
        assert_eq!((app.mode, app.bookmarks.list().len()), (Mode::Bookmarks, 1));
        assert!(app.notice.is_some() && app.history.get(&vol).is_some());
        press(&mut app, KeyCode::Char('d'));
        assert!(app.bookmarks.list().is_empty());
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.mode, Mode::Bookmarks, "empty list ignores Enter");
        let _ = std::fs::remove_dir_all(&root);
    }
}
