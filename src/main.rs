mod app;
mod config;
mod loader;
mod scan;
mod ui;

use std::path::PathBuf;
use std::time::Duration;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::layout::Rect;
use ratatui_image::picker::Picker;

use crate::app::{App, Mode};
use crate::loader::Loader;

/// Pages ahead/behind the current one to keep decoded.
const PRELOAD_RADIUS: usize = 2;

fn main() -> std::io::Result<()> {
    // Start from the persisted library; with none configured yet, drop into the
    // first-run picker rooted at $HOME so the user can choose and save one.
    let cfg = config::load();
    let app = match cfg.library {
        Some(library) => App::browse(library, cfg.render_max_edge),
        None => App::setup(home_dir(), cfg.render_max_edge),
    };

    // ratatui::init() enables raw mode + alternate screen and installs a
    // panic hook that restores the terminal, so a panic won't wreck the shell.
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, app);
    ratatui::restore();
    result
}

/// Best-effort home directory for the first-run picker, falling back to cwd.
fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn run(terminal: &mut DefaultTerminal, mut app: App) -> std::io::Result<()> {
    // Query the terminal (now in raw mode) for font size + graphics protocol.
    let mut picker = Picker::from_query_stdio().map_err(std::io::Error::other)?;
    let mut loader = Loader::new();

    while !app.quit {
        if app.take_dir_changed() {
            // The loader cache is keyed by page index, which repeats across
            // directories; drop it so a new directory can't show stale pages.
            loader.clear();
        }
        loader.drain();
        loader.evict_far(app.page, PRELOAD_RADIUS + 1);
        let size = terminal.size()?;
        let inner = ui::view_image_inner(Rect::new(0, 0, size.width, size.height));
        app.refresh_view(&mut picker, &loader, inner);
        terminal.draw(|frame| ui::render(frame, &mut app))?;
        schedule_preloads(&app, &mut loader);

        // If the current page is still decoding, poll briefly so its result
        // triggers a redraw; otherwise block until the next key/resize event.
        let waiting = app.mode == Mode::View
            && app.current_image.is_none()
            && !app.is_empty()
            && !app.current_failed();
        if waiting && !event::poll(Duration::from_millis(50))? {
            continue;
        }
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => app.on_key(key),
            _ => {}
        }
    }
    Ok(())
}

/// Queue decodes for the current page first (highest priority), then nearby
/// pages, so navigation lands on already-decoded images.
fn schedule_preloads(app: &App, loader: &mut Loader) {
    if app.mode != Mode::View {
        return;
    }

    let mut indices = vec![app.page];
    for step in 1..=PRELOAD_RADIUS {
        indices.push(app.page + step);
        if app.page >= step {
            indices.push(app.page - step);
        }
    }

    for index in indices {
        if let Some(path) = app.images.get(index) {
            loader.request(index, path);
        }
    }
}
