use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::Line,
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
};
use image::imageops::FilterType;
use ratatui_image::{Resize, StatefulImage};

use crate::app::{App, Mode};
use crate::scan::{Entry, EntryKind};

/// Split the screen into the body area and the one-line status bar.
fn split(area: Rect) -> (Rect, Rect) {
    let chunks = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(area);
    (chunks[0], chunks[1])
}

/// The bordered View body inner rect for `area` (full screen). Shared with
/// `main` so its viewport math can't drift from what `render_view` draws.
pub fn view_image_inner(area: Rect) -> Rect {
    let (body, _) = split(area);
    Block::default().borders(Borders::ALL).inner(body)
}

/// Top-level render entry point: body area plus a one-line status bar.
pub fn render(frame: &mut Frame, app: &mut App) {
    let (body, status) = split(frame.area());

    match app.mode {
        Mode::Browse => render_list(frame, app, body, " tankobon "),
        Mode::Setup => render_list(frame, app, body, " pick library "),
        Mode::View => render_view(frame, app, body),
    }

    render_status(frame, app, status);
}

/// Shared directory listing used by both Browse and Setup: directories (with a
/// trailing `/` and dimmed) above images.
fn render_list(frame: &mut Frame, app: &App, area: Rect, title: &str) {
    let items: Vec<ListItem> = app.entries.iter().map(list_item).collect();

    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(title.to_string()))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");

    let mut state = ListState::default();
    if !app.entries.is_empty() {
        state.select(Some(app.selected));
    }

    frame.render_stateful_widget(list, area, &mut state);
}

fn list_item(entry: &Entry) -> ListItem<'static> {
    let name = entry
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("<?>");
    match entry.kind {
        EntryKind::Dir => ListItem::new(format!("{name}/"))
            .style(Style::default().fg(Color::Cyan)),
        EntryKind::Image => ListItem::new(name.to_string()),
    }
}

fn render_view(frame: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::default().borders(Borders::ALL).title(" view ");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let target = center_rect(inner, app.view_cells);
    match &mut app.current_image {
        Some(protocol) => {
            // The protocol holds the cropped source window; Scale resizes it
            // once to fill `target`, up or down. Triangle (bilinear) keeps
            // gradients smooth instead of the blocky squares of Nearest.
            let image =
                StatefulImage::default().resize(Resize::Scale(Some(FilterType::Triangle)));
            frame.render_stateful_widget(image, target, protocol);
        }
        None => {
            let msg = if app.current_failed() {
                "failed to decode page"
            } else {
                "loading…"
            };
            frame.render_widget(Paragraph::new(msg), inner);
        }
    }
}

/// A rect of `cells` (w,h) centered within `area`, clamped to `area`.
fn center_rect(area: Rect, cells: (u16, u16)) -> Rect {
    let w = cells.0.min(area.width);
    let h = cells.1.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

fn render_status(frame: &mut Frame, app: &App, area: Rect) {
    let status = match app.mode {
        Mode::Browse => format!(
            " BROWSE  {}  {} item(s)  [j/k move, Enter open, h up, q quit]",
            app.cwd.display(),
            app.len(),
        ),
        Mode::Setup => format!(
            " SETUP  {}  [j/k move, Enter open, h up, s set library, q quit]",
            app.cwd.display(),
        ),
        Mode::View => format!(
            " VIEW  page {}/{}  fit:{} {}%  [n/p page, hjkl pan, f fit, +/- zoom, 0 reset, q back, Q quit]",
            app.page + 1,
            app.images.len().max(1),
            app.view_fit.tag(),
            app.zoom_percent(),
        ),
    };

    let line = Paragraph::new(Line::from(status))
        .style(Style::default().add_modifier(Modifier::REVERSED));

    frame.render_widget(line, area);
}
