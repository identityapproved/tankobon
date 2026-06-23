mod app;
mod loader;
mod scan;
mod ui;

use std::path::PathBuf;
use std::time::Duration;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui_image::picker::Picker;

use crate::app::{App, Mode};
use crate::loader::Loader;

/// Pages ahead/behind the current one to keep decoded.
const PRELOAD_RADIUS: usize = 2;

fn main() -> std::io::Result<()> {
    // First positional arg is the directory to read; defaults to the cwd.
    let root = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    // ratatui::init() enables raw mode + alternate screen and installs a
    // panic hook that restores the terminal, so a panic won't wreck the shell.
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, App::new(root));
    ratatui::restore();
    result
}

fn run(terminal: &mut DefaultTerminal, mut app: App) -> std::io::Result<()> {
    // Query the terminal (now in raw mode) for font size + graphics protocol.
    let mut picker = Picker::from_query_stdio().map_err(std::io::Error::other)?;
    let mut loader = Loader::new();

    while !app.quit {
        loader.drain();
        loader.evict_far(app.page, PRELOAD_RADIUS + 1);
        app.refresh_image(&mut picker, &loader);
        terminal.draw(|frame| ui::render(frame, &mut app))?;
        schedule_preloads(&app, &mut loader);

        // If the current page is still decoding, poll briefly so its result
        // triggers a redraw; otherwise block until the next key/resize event.
        let waiting = app.mode == Mode::View && app.current_image.is_none() && !app.is_empty();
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
        if let Some(path) = app.entries.get(index) {
            loader.request(index, path);
        }
    }
}
