mod app;
mod bookmarks;
mod config;
mod debug;
mod geometry;
mod history;
mod loader;
mod options;
mod render;
mod resample;
mod scan;
mod sixel;
mod state;
mod ui;

use std::path::PathBuf;
use std::time::Duration;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::layout::Rect;
use ratatui_image::picker::{Picker, ProtocolType};

use crate::app::{App, Mode, home_dir};
use crate::bookmarks::Bookmarks;
use crate::config::{Config, Graphics};
use crate::loader::Loader;
use crate::render::Renderer;

const USAGE: &str = "usage: tankobon [--debug] [PATH]
       tankobon -h | --help | -V | --version

PATH is a folder of pages or one page to open; without it the dashboard opens.
--debug writes a log for bug hunting and prints where it is on exit.";

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
enum Cli {
    Run { path: Option<PathBuf>, debug: bool },
    Help,
    Version,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Cli, String> {
    let (mut path, mut debug) = (None, false);
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Cli::Help),
            "-V" | "--version" => return Ok(Cli::Version),
            "--debug" => debug = true,
            s if s.starts_with('-') => return Err(format!("unknown option: {s}")),
            _ if path.is_some() => return Err("only one PATH is accepted".to_string()),
            _ => path = Some(PathBuf::from(arg)),
        }
    }
    Ok(Cli::Run { path, debug })
}

fn main() -> std::io::Result<()> {
    let (path, debug) = match parse_args(std::env::args().skip(1)) {
        Ok(Cli::Help) => {
            println!("{USAGE}");
            return Ok(());
        }
        Ok(Cli::Version) => {
            println!("tankobon {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Ok(Cli::Run { path, debug }) => (path, debug),
        Err(e) => exit_usage(&e),
    };
    let path = path.map(|p| {
        p.canonicalize()
            .unwrap_or_else(|e| exit_usage(&format!("{}: {e}", p.display())))
    });

    // Before anything is loaded, so a bad config or state file is logged too.
    let log = debug.then(|| state::state_dir().join("debug.log"));
    if let Some(log) = &log {
        if let Err(e) = debug::init(log) {
            eprintln!("tankobon: cannot write {}: {e}", log.display());
            std::process::exit(1);
        }
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        debug!("tankobon {} {args:?}", env!("CARGO_PKG_VERSION"));
    }

    // Start from the persisted library; with none configured yet, drop into the
    // first-run picker rooted at $HOME so the user can choose and save one.
    let cfg = config::load();
    debug!("{cfg:?}");
    let history = history::History::load();
    let mut app = match cfg.library.clone() {
        Some(library) => App::home(library, cfg, history),
        None => App::setup(home_dir(), cfg, history),
    };
    app.bookmarks = Bookmarks::load();
    if let Some(path) = path {
        app.open_path(&path);
    }
    debug!("start in {:?}, {}", app.mode, app.cwd.display());

    // ratatui::init() enables raw mode + alternate screen and installs a
    // panic hook that restores the terminal, so a panic won't wreck the shell.
    let mut terminal = ratatui::init();
    if debug {
        let restore = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            debug!("{info}");
            restore(info);
        }));
    }
    let result = run(&mut terminal, app);
    ratatui::restore();
    if let Err(e) = &result {
        debug!("exit: {e}");
    }
    if let Some(log) = &log {
        eprintln!("debug log: {}", log.display());
    }
    result
}

/// Report a command-line error with the usage text and exit with status 2.
fn exit_usage(msg: &str) -> ! {
    eprintln!("tankobon: {msg}\n{USAGE}");
    std::process::exit(2)
}

fn run(terminal: &mut DefaultTerminal, mut app: App) -> std::io::Result<()> {
    // Query the terminal (now in raw mode) for font size + graphics protocol.
    let picker = Picker::from_query_stdio().map_err(std::io::Error::other)?;
    let font = picker.font_size();
    debug!(
        "terminal: {:?} detected, font {font:?} px, tmux {}, TERM {:?}",
        picker.protocol_type(),
        std::env::var_os("TMUX").is_some(),
        std::env::var_os("TERM").unwrap_or_default()
    );
    let mut renderer = new_renderer(picker, app.config());
    let mut loader = Loader::new();
    let mut preview_renderer = new_renderer(picker, app.config());
    let mut preview_loader = Loader::latest_only();

    while !app.quit {
        if app.take_settings_changed() {
            // Gray levels and protocol live in the render workers.
            renderer = new_renderer(picker, app.config());
            preview_renderer = new_renderer(picker, app.config());
        }
        if app.take_dir_changed() {
            // The loader cache is keyed by page index, which repeats across
            // directories; drop it so a new directory can't show stale pages.
            loader.clear();
        }
        loader.drain();
        loader.evict_far(app.page, app.config().preload() + 1);
        if let Some(done) = renderer.take_latest() {
            app.view.accept(done);
        }
        let size = terminal.size()?;
        let inner = ui::view_image_inner(Rect::new(0, 0, size.width, size.height));
        app.refresh_view(font, &loader, &mut renderer, inner);
        let preview = ui::preview_inner(Rect::new(0, 0, size.width, size.height))
            .filter(|_| app.wants_preview());
        if let Some(inner) = preview {
            if app.sync_preview() {
                preview_loader.clear();
                preview_renderer.discard_pending();
                if let Some(path) = &app.preview.path {
                    preview_loader.request(0, path);
                }
            }
            preview_loader.drain();
            if let Some(done) = preview_renderer.take_latest() {
                app.preview.pane.accept(done);
            }
            app.refresh_preview(font, &preview_loader, &mut preview_renderer, inner);
        }
        terminal.draw(|frame| ui::render(frame, &mut app))?;
        schedule_preloads(&app, &mut loader);

        // Poll while a decode or render is in flight (their results trigger a
        // redraw); otherwise block on input.
        let decoding = app.mode == Mode::View
            && !app.is_empty()
            && loader.get(app.page).is_none()
            && !app.view.failed;
        let previewing = preview.is_some()
            && (preview_renderer.busy()
                || app.preview.path.is_some()
                    && preview_loader.get(0).is_none()
                    && !preview_loader.failed(0));
        if (decoding || previewing || renderer.busy()) && !event::poll(POLL_INTERVAL)? {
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
    let _ = app.history.save();
    Ok(())
}

/// A render worker for the configured gray levels and graphics protocol
/// (the detected one unless forced).
fn new_renderer(mut picker: Picker, cfg: &Config) -> Renderer {
    if let Some(g) = cfg.protocol {
        picker.set_protocol_type(match g {
            Graphics::Sixel => ProtocolType::Sixel,
            Graphics::Kitty => ProtocolType::Kitty,
            Graphics::Iterm2 => ProtocolType::Iterm2,
            Graphics::Halfblocks => ProtocolType::Halfblocks,
        });
    }
    Renderer::new(picker, cfg.sixel_gray_levels)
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
    for step in 1..=app.config().preload() {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, String> {
        parse_args(args.iter().map(ToString::to_string))
    }

    #[test]
    fn parses_args() {
        let run = |path: Option<&str>, debug| {
            let path = path.map(PathBuf::from);
            Ok(Cli::Run { path, debug })
        };
        assert_eq!(parse(&[]), run(None, false));
        assert_eq!(parse(&["vol 1"]), run(Some("vol 1"), false));
        assert_eq!(parse(&["--debug"]), run(None, true));
        assert_eq!(parse(&["vol 1", "--debug"]), run(Some("vol 1"), true));
        assert_eq!(parse(&["x", "--help"]), Ok(Cli::Help));
        assert_eq!(parse(&["-V"]), Ok(Cli::Version));
        assert_eq!(parse(&["-x"]), Err("unknown option: -x".to_string()));
        assert_eq!(
            parse(&["a", "b"]),
            Err("only one PATH is accepted".to_string())
        );
    }
}
