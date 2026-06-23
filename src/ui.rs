use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::Line,
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
};

use crate::app::{App, Mode};

/// Top-level render entry point: body area plus a one-line status bar.
pub fn render(frame: &mut Frame, app: &App) {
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

fn render_view(frame: &mut Frame, app: &App, area: Rect) {
    // Placeholder until ratatui-image / kitty rendering lands.
    let body = match app.entries.get(app.page) {
        Some(path) => format!("[image view placeholder]\n\n{}", path.display()),
        None => "no pages found".to_string(),
    };

    let paragraph =
        Paragraph::new(body).block(Block::default().borders(Borders::ALL).title(" view "));

    frame.render_widget(paragraph, area);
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
