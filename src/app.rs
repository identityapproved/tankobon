use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;

use crate::scan;

/// Which screen the app is currently showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// List of pages in the chosen directory.
    Browse,
    /// A single page, shown full-screen.
    View,
}

/// Whole application state.
pub struct App {
    pub mode: Mode,
    pub root: PathBuf,
    pub entries: Vec<PathBuf>,
    pub selected: usize,
    pub page: usize,
    pub quit: bool,
    /// Decoded image protocol for the page currently shown in View mode.
    pub current_image: Option<StatefulProtocol>,
    /// Which page `current_image` was built for, to avoid re-decoding per frame.
    image_page: Option<usize>,
}

impl App {
    /// Build the app by scanning `root` for images.
    pub fn new(root: PathBuf) -> Self {
        let entries = scan::scan_images(&root);
        Self {
            mode: Mode::Browse,
            root,
            entries,
            selected: 0,
            page: 0,
            quit: false,
            current_image: None,
            image_page: None,
        }
    }

    /// Ensure `current_image` holds the decoded protocol for the current page.
    /// Cheap to call every frame: it only decodes when the page actually
    /// changed. Call before drawing while in View mode.
    pub fn ensure_image(&mut self, picker: &mut Picker) {
        if self.mode != Mode::View {
            return;
        }
        if self.image_page == Some(self.page) {
            return;
        }
        self.current_image = self
            .entries
            .get(self.page)
            .and_then(|path| load_protocol(picker, path));
        self.image_page = Some(self.page);
    }

    /// Number of pages found.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no pages were found in `root`.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Dispatch a key press to the handler for the current mode.
    pub fn on_key(&mut self, key: KeyEvent) {
        match self.mode {
            Mode::Browse => self.on_key_browse(key.code),
            Mode::View => self.on_key_view(key.code),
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
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => self.open_selected(),
            _ => {}
        }
    }

    fn on_key_view(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('Q') => self.quit = true,
            KeyCode::Esc | KeyCode::Char('q') => self.mode = Mode::Browse,
            KeyCode::Char('l') | KeyCode::Char('n') | KeyCode::Char(' ') | KeyCode::Right => {
                self.page_next();
            }
            KeyCode::Char('h') | KeyCode::Char('p') | KeyCode::Left => self.page_prev(),
            KeyCode::Char('g') | KeyCode::Home => self.page = 0,
            KeyCode::Char('G') | KeyCode::End => self.page = self.len().saturating_sub(1),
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

    fn open_selected(&mut self) {
        if !self.is_empty() {
            self.page = self.selected;
            self.mode = Mode::View;
        }
    }

    fn page_next(&mut self) {
        if self.page + 1 < self.len() {
            self.page += 1;
        }
    }

    fn page_prev(&mut self) {
        if self.page == 0 {
            // h / Left / p on the first page backs out to Browse.
            self.mode = Mode::Browse;
        } else {
            self.page -= 1;
        }
    }
}

/// Decode `path` into a resize-aware image protocol the picker can render.
/// Returns `None` if the file can't be opened or decoded.
fn load_protocol(picker: &mut Picker, path: &Path) -> Option<StatefulProtocol> {
    let img = image::ImageReader::open(path).ok()?.decode().ok()?;
    Some(picker.new_resize_protocol(img))
}
