mod app;
mod config;
mod loader;
mod render;
mod scan;
mod sixel;
mod ui;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::layout::Rect;
use ratatui_image::picker::Picker;

use crate::app::{App, Mode};
use crate::loader::Loader;
use crate::render::Renderer;

/// Pages ahead/behind the current one to keep decoded.
const PRELOAD_RADIUS: usize = 2;

fn main() -> std::io::Result<()> {
    // Start from the persisted library; with none configured yet, drop into the
    // first-run picker rooted at $HOME so the user can choose and save one.
    let cfg = config::load();
    let gray_levels = cfg.sixel_gray_levels;
    let app = match cfg.library.clone() {
        Some(library) => App::browse(library, cfg),
        None => App::setup(home_dir(), cfg),
    };

    // ratatui::init() enables raw mode + alternate screen and installs a
    // panic hook that restores the terminal, so a panic won't wreck the shell.
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, app, gray_levels);
    ratatui::restore();
    result
}

/// Best-effort home directory for the first-run picker, falling back to cwd.
fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn run(
    terminal: &mut DefaultTerminal,
    mut app: App,
    gray_levels: Option<u16>,
) -> std::io::Result<()> {
    // Query the terminal (now in raw mode) for font size + graphics protocol.
    let picker = Picker::from_query_stdio().map_err(std::io::Error::other)?;
    let font = picker.font_size();
    let mut renderer = Renderer::new(picker, gray_levels);
    let mut loader = Loader::new();

    while !app.quit {
        if app.take_dir_changed() {
            // The loader cache is keyed by page index, which repeats across
            // directories; drop it so a new directory can't show stale pages.
            loader.clear();
        }
        loader.drain();
        loader.evict_far(app.page, PRELOAD_RADIUS + 1);
        if let Some(done) = renderer.take_latest() {
            app.accept(done);
        }
        let size = terminal.size()?;
        let inner = ui::view_image_inner(Rect::new(0, 0, size.width, size.height));
        app.refresh_view(font, &loader, &mut renderer, inner, Instant::now());
        terminal.draw(|frame| ui::render(frame, &mut app))?;
        schedule_preloads(&app, &mut loader);

        // Poll while a decode or render is in flight (their results trigger a
        // redraw) and until a pending Fine redraw; otherwise block on input.
        let decoding = app.mode == Mode::View
            && !app.is_empty()
            && loader.get(app.page).is_none()
            && !app.current_failed();
        let timeout = if decoding || renderer.busy() {
            Some(POLL_INTERVAL)
        } else {
            app.fine_due()
                .map(|due| due.saturating_duration_since(Instant::now()))
        };
        if let Some(timeout) = timeout
            && !event::poll(timeout)?
        {
            continue;
        }
        handle_event(&mut app, event::read()?);
        // Apply every already-queued event before the next rebuild, so held-key
        // repeats cost one render per frame instead of one render each.
        let mut drained = 0;
        while drained < MAX_COALESCED_EVENTS && event::poll(Duration::ZERO)? {
            handle_event(&mut app, event::read()?);
            drained += 1;
        }
    }
    Ok(())
}

/// How often the loop checks for decode/render results while waiting.
const POLL_INTERVAL: Duration = Duration::from_millis(16);

/// Upper bound on events applied per frame, so a flood can't starve redraws.
const MAX_COALESCED_EVENTS: usize = 256;

fn handle_event(app: &mut App, ev: Event) {
    if let Event::Key(key) = ev
        && key.kind == KeyEventKind::Press
    {
        app.on_key(key);
    }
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
