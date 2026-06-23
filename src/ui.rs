use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::Line,
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
};
use ratatui_image::StatefulImage;

use crate::app::{App, Mode};

/// Top-level render entry point: body area plus a one-line status bar.
pub fn render(frame: &mut Frame, app: &mut App) {
    let chunks =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(frame.area());

    match app.mode {
        Mode::Browse => render_browse(frame, app, chunks[0]),
        Mode::View => render_view(frame, app, chunks[0]),
    }

    render_status(frame, app, chunks[1]);
}

fn render_browse(frame: &mut Frame, app: &App, area: Rect) {
    let items: Vec<ListItem> = app
        .entries
        .iter()
        .map(|path| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("<?>");
            ListItem::new(name.to_string())
        })
        .collect();

    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(" tankobon "))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");

    let mut state = ListState::default();
    if !app.is_empty() {
        state.select(Some(app.selected));
    }

    frame.render_stateful_widget(list, area, &mut state);
}

fn render_view(frame: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::default().borders(Borders::ALL).title(" view ");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    match &mut app.current_image {
        Some(protocol) => {
            // StatefulImage resizes the source to fit `inner` and renders via
            // the detected terminal graphics protocol (kitty/sixel/iterm2).
            frame.render_stateful_widget(StatefulImage::default(), inner, protocol);
        }
        None => {
            // Page not decoded yet (or decode failed); the background loader
            // will fill it in shortly.
            let msg = Paragraph::new("loading…");
            frame.render_widget(msg, inner);
        }
    }
}

fn render_status(frame: &mut Frame, app: &App, area: Rect) {
    let status = match app.mode {
        Mode::Browse => format!(
            " BROWSE  {}  {} page(s)  [j/k move, Enter open, q quit]",
            app.root.display(),
            app.len(),
        ),
        Mode::View => format!(
            " VIEW  page {}/{}  [h/l prev/next, q back, Q quit]",
            app.page + 1,
            app.len().max(1),
        ),
    };

    let line = Paragraph::new(Line::from(status))
        .style(Style::default().add_modifier(Modifier::REVERSED));

    frame.render_widget(line, area);
}
