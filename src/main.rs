mod app;
mod scan;
mod ui;

use std::path::PathBuf;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui_image::picker::Picker;

use crate::app::App;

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

    while !app.quit {
        app.ensure_image(&mut picker);
        terminal.draw(|frame| ui::render(frame, &mut app))?;

        // Blocking read; Resize events fall through and the next draw reflows.
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => app.on_key(key),
            _ => {}
        }
    }
    Ok(())
}
