use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
    style::{Color, Modifier, Style},
    text::Line,
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
};
use ratatui_image::Image;

use crate::app::{App, MENU, Mode};
use crate::scan::{self, Entry, EntryKind};

/// Dashboard title art, largest first; the first that fits is drawn verbatim.
const TITLES: &[&str] = &[
    include_str!("../assets/title.txt"),
    include_str!("../assets/title-small.txt"),
];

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
        Mode::Dashboard => render_dashboard(frame, app, body),
        Mode::Browse => render_list(frame, app, body, " tankobon "),
        Mode::Setup => render_list(frame, app, body, " pick library "),
        Mode::View => render_view(frame, app, body),
    }

    render_status(frame, app, status);
}

/// Title art, menu, then recent reads, centered, with the free height shared
/// evenly between them. The art steps down to a smaller one, then to a plain
/// title, so it is never cut or wrapped.
fn render_dashboard(frame: &mut Frame, app: &App, area: Rect) {
    let menu_h = cells(MENU.len());
    let recent_h = 2;
    let fits = |art: &[&str], w: u16| {
        area.width >= w && area.height >= cells(art.len()) + menu_h + recent_h + 2
    };
    let (title, head_w) = TITLES
        .iter()
        .map(|t| {
            let art: Vec<&str> = t.trim_end().lines().map(str::trim_end).collect();
            let w = cells(art.iter().map(|l| l.len()).max().unwrap_or(0));
            (art, w)
        })
        .find(|(art, w)| fits(art, *w))
        .map_or_else(
            || {
                let plain =
                    Line::raw("tankobon").style(Style::default().add_modifier(Modifier::BOLD));
                (vec![plain], 8)
            },
            |(art, w)| (art.into_iter().map(Line::raw).collect(), w),
        );

    let [head, menu, recent] = Layout::vertical([
        Constraint::Length(cells(title.len())),
        Constraint::Length(menu_h),
        Constraint::Length(recent_h),
    ])
    .flex(Flex::SpaceAround)
    .areas(area);

    frame.render_widget(
        Paragraph::new(title),
        center_rect(head, (head_w, head.height)),
    );

    let items: Vec<ListItem> = MENU
        .iter()
        .map(|m| {
            let text = format!("{}  {}", m.key, m.label);
            if m.enabled {
                ListItem::new(text)
            } else {
                ListItem::new(format!("{text}  soon")).style(Style::default().fg(Color::DarkGray))
            }
        })
        .collect();
    let list = List::new(items)
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");
    let mut state = ListState::default().with_selected(Some(app.menu));
    frame.render_stateful_widget(list, center_rect(menu, (MENU_W, menu_h)), &mut state);

    let recent_text = vec![
        Line::raw("Recent").style(Style::default().add_modifier(Modifier::BOLD)),
        Line::raw("nothing yet").style(Style::default().fg(Color::DarkGray)),
    ];
    frame.render_widget(
        Paragraph::new(recent_text),
        center_rect(recent, (MENU_W, recent_h)),
    );
}

/// A count as terminal cells, saturating instead of wrapping.
fn cells(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

/// Width of the dashboard menu and recent column.
const MENU_W: u16 = 24;

/// Shared directory listing used by both Browse and Setup: directories (with a
/// trailing `/` and dimmed) above images.
fn render_list(frame: &mut Frame, app: &App, area: Rect, title: &str) {
    let items: Vec<ListItem> = app.entries.iter().map(list_item).collect();

    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(title))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");

    let mut state = ListState::default();
    if !app.entries.is_empty() {
        state.select(Some(app.selected));
    }

    frame.render_stateful_widget(list, area, &mut state);
}

fn list_item(entry: &Entry) -> ListItem<'static> {
    let name = scan::file_name(&entry.path).unwrap_or("<?>");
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

    let failed = app.current_failed();
    match &mut app.shown {
        // The worker encoded exactly `cells`, so this only places it.
        Some(shown) if !failed => {
            let target = center_rect(inner, shown.cells);
            frame.render_widget(Image::new(&mut shown.protocol), target);
        }
        _ => {
            let msg = if failed {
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
        Mode::Dashboard => " HOME  [j/k move, Enter open, b library, Q quit]".to_string(),
        Mode::Browse => format!(
            " BROWSE  {}  {} item(s)  [j/k move, Enter open, h up, q home, Q quit]",
            app.cwd.display(),
            app.len(),
        ),
        Mode::Setup => format!(
            " SETUP  {}  [j/k move, Enter open, h up, s set library, q home, Q quit]",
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use ratatui::{Terminal, backend::TestBackend};

    fn screen(w: u16, h: u16) -> String {
        let mut app = App::home(std::env::temp_dir(), Config::default());
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| render(f, &mut app)).unwrap();
        let buf = term.backend().buffer();
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n")
            .collect()
    }

    /// Row of the first screen line containing `needle`.
    fn row(screen: &str, needle: &str) -> usize {
        screen.lines().position(|l| l.contains(needle)).unwrap()
    }

    #[test]
    fn dashboard_art_steps_down_and_spacing_follows_height() {
        let line = |t: &str| t.lines().nth(4).unwrap().trim().to_string();
        let (big_art, small_art) = (line(TITLES[0]), line(TITLES[1]));

        let big = screen(100, 30);
        assert!(big.contains(&big_art), "{big}");
        assert!(big.contains("> b  Library") && big.contains("Open  soon"));
        let small = screen(60, 20);
        assert!(
            !small.contains(&big_art) && small.contains(&small_art),
            "{small}"
        );
        let tiny = screen(40, 14);
        assert!(
            !tiny.contains(&small_art) && tiny.contains("tankobon"),
            "{tiny}"
        );
        assert!(tiny.contains("nothing yet"));

        let gap = |s: &str| row(s, "nothing yet") - row(s, "q  Quit");
        let tall = screen(100, 50);
        assert!(gap(&tall) > gap(&big), "{tall}");
    }
}
