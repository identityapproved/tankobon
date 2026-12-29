use std::path::Path;

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Flex, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
};
use ratatui_image::Image;

use crate::app::{App, DASHBOARD_BOOKMARKS, DASHBOARD_RECENT, MENU, Mode, Pane};
use crate::options::SETTINGS;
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

/// The preview pane for body `body`: the right half, when the body is wide
/// enough to spare it.
fn preview_pane(body: Rect) -> Option<Rect> {
    (body.width >= PREVIEW_MIN_W).then(|| {
        let width = body.width / 2;
        Rect {
            x: body.right() - width,
            width,
            ..body
        }
    })
}

/// Inner rect of the bordered preview pane for `area` (full screen). Shared
/// with `main`, like `view_image_inner`.
pub fn preview_inner(area: Rect) -> Option<Rect> {
    preview_pane(split(area).0).map(|pane| Block::default().borders(Borders::ALL).inner(pane))
}

/// Narrowest body that gets a preview pane.
const PREVIEW_MIN_W: u16 = 100;

/// Top-level render entry point: body area plus a one-line status bar.
pub fn render(frame: &mut Frame, app: &mut App) {
    let (body, status) = split(frame.area());

    match app.mode {
        Mode::Dashboard => render_dashboard(frame, app, body),
        Mode::Browse => render_list(frame, app, body, " tankobon "),
        Mode::Setup => render_list(frame, app, body, " pick library "),
        Mode::Open => render_list(frame, app, body, " open "),
        Mode::Recent => {
            let list = render_preview(frame, app, body);
            let reads = app.reads(Mode::Recent);
            let rows = reads.map(|r| (r.dir.as_path(), r.place()));
            render_saved(frame, list, " recent ", rows, app.saved);
        }
        Mode::Bookmarks => {
            let marks = app.bookmarks.list().iter();
            let rows = marks.map(|b| (b.dir.as_path(), b.mark()));
            render_saved(frame, body, " bookmarks ", rows, app.saved);
        }
        Mode::View => render_view(frame, app, body),
        Mode::Options => render_options(frame, app, body),
    }

    render_status(frame, app, status);
}

/// Title art, menu, then recent reads, centered, with the free height shared
/// evenly between them. The art steps down to a smaller one, then to a plain
/// title, so it is never cut or wrapped.
fn render_dashboard(frame: &mut Frame, app: &App, area: Rect) {
    let menu_h = cells(MENU.len());
    let reads: Vec<_> = app.reads(Mode::Dashboard).take(DASHBOARD_RECENT).collect();
    let recent_h = 1 + cells(reads.len().max(1));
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

    // Bookmarks only fill height the rest leaves over.
    let marks = app.bookmarks.list();
    let marks = &marks[..marks.len().min(DASHBOARD_BOOKMARKS)];
    let mut heights = vec![cells(title.len()), menu_h, recent_h];
    let marks_h = 1 + cells(marks.len());
    if !marks.is_empty() && area.height >= heights.iter().sum::<u16>() + marks_h + 3 {
        heights.push(marks_h);
    }
    let sections = Layout::vertical(heights.into_iter().map(Constraint::Length))
        .flex(Flex::SpaceAround)
        .split(area);
    let (head, menu, recent) = (sections[0], sections[1], sections[2]);

    frame.render_widget(
        Paragraph::new(title),
        center_rect(head, (head_w, head.height)),
    );

    let labels: Vec<(String, Style)> = MENU
        .iter()
        .map(|m| {
            let text = format!("{}  {}", m.key, m.label);
            let style = if app.menu_enabled(m) {
                Style::default()
            } else {
                dim()
            };
            (text, style)
        })
        .collect();

    let recent_rows = reads
        .iter()
        .enumerate()
        .map(|(i, r)| (format!("{}  ", i + 1), r.dir.as_path(), r.place()))
        .collect();
    let none = if app.history.is_empty() {
        "nothing yet"
    } else {
        "all done"
    };
    let recent_text = saved_section("Recent", recent_rows, none, area.width);

    let menu_w = labels.iter().map(|(t, _)| t.len()).max().unwrap_or(0) + GUTTER;
    let menu = center_rect(menu, (cells(menu_w), menu_h));

    let items: Vec<ListItem> = labels
        .into_iter()
        .map(|(t, style)| ListItem::new(t).style(style))
        .collect();
    let list = List::new(items)
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");
    let mut state = ListState::default().with_selected(Some(app.menu));
    frame.render_stateful_widget(list, menu, &mut state);
    frame.render_widget(
        Paragraph::new(recent_text).alignment(Alignment::Center),
        recent,
    );
    if let Some(&section) = sections.get(3) {
        let rows = marks
            .iter()
            .map(|b| (String::new(), b.dir.as_path(), b.mark()))
            .collect();
        let text = saved_section("Bookmarks", rows, "nothing yet", area.width);
        frame.render_widget(Paragraph::new(text).alignment(Alignment::Center), section);
    }
}

/// A dashboard section: bold `title`, then `(number, folder, mark)` rows.
/// Every row is padded to one width so numbers and marks line up in columns
/// while the block stays centered. `none` stands in for no rows.
fn saved_section(
    title: &'static str,
    rows: Vec<(String, &Path, String)>,
    none: &'static str,
    width: u16,
) -> Vec<Line<'static>> {
    let mut text = vec![Line::raw(title).style(Style::default().add_modifier(Modifier::BOLD))];
    if rows.is_empty() {
        text.push(Line::raw(none).style(dim()));
    }
    let num_w = rows.iter().map(|(num, ..)| num.len()).max().unwrap_or(0);
    let mark_w = rows.iter().map(|(.., mark)| mark.len()).max().unwrap_or(0);
    let room = usize::from(width).saturating_sub(num_w + 2 + mark_w + 2);
    let names: Vec<String> = rows
        .iter()
        .map(|(_, dir, _)| clip(dir_name(dir), room.min(RECENT_NAME)))
        .collect();
    let name_w = names
        .iter()
        .map(|n| Span::raw(n).width())
        .max()
        .unwrap_or(0);
    for ((num, _, mark), name) in rows.into_iter().zip(names) {
        let pad = " ".repeat(name_w - Span::raw(&name).width());
        text.push(Line::from(vec![
            Span::raw(format!("{num}{name}{pad}  ")),
            Span::styled(format!("{mark:mark_w$}"), dim()),
        ]));
    }
    text
}

/// A count as terminal cells, saturating instead of wrapping.
fn cells(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

/// Width of the menu's `> ` highlight symbol.
const GUTTER: usize = 2;

/// Most cells a folder name takes in the dashboard's recent rows.
const RECENT_NAME: usize = 40;

/// `s` cut to at most `max` cells, ending in `…` when cut.
fn clip(s: &str, max: usize) -> String {
    if Span::raw(s).width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 1;
    for c in s.chars() {
        w += Span::raw(c.to_string()).width();
        if w > max {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

/// Style for marks, hints and entries that cannot be picked.
fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}

/// Folder name for display.
fn dir_name(dir: &Path) -> &str {
    scan::file_name(dir).unwrap_or("<?>")
}

/// Settings as a centered name/value list, with the selected row's hint
/// below it.
fn render_options(frame: &mut Frame, app: &App, area: Rect) {
    let label_w = SETTINGS.iter().map(|s| s.label.len()).max().unwrap_or(0);
    let rows: Vec<String> = SETTINGS
        .iter()
        .map(|s| format!("{:label_w$}   {}", s.label, (s.get)(app.config())))
        .collect();
    let hint = SETTINGS[app.option].hint;
    let list_w = rows.iter().map(String::len).max().unwrap_or(0) + GUTTER;
    let width = cells(list_w.max(hint.len())).min(area.width);
    let block = center_rect(area, (width, cells(rows.len()) + 4));
    let [title, list, _, hint_row] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(cells(rows.len())),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(block);

    frame.render_widget(
        Paragraph::new(Line::raw("Options").style(Style::default().add_modifier(Modifier::BOLD)))
            .alignment(Alignment::Center),
        title,
    );
    let list_area = center_rect(list, (cells(list_w), list.height));
    let list_widget = List::new(rows)
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");
    let mut state = ListState::default().with_selected(Some(app.option));
    frame.render_stateful_widget(list_widget, list_area, &mut state);
    frame.render_widget(
        Paragraph::new(hint)
            .style(dim())
            .alignment(Alignment::Center),
        hint_row,
    );
}

/// A full-screen list of saved spots, Recent or Bookmarks: folder names with
/// their dimmed marks.
fn render_saved<'a>(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    rows: impl Iterator<Item = (&'a Path, String)>,
    selected: usize,
) {
    let items = rows.map(|(dir, mark)| {
        ListItem::new(Line::from(vec![
            Span::raw(format!("{}  ", dir_name(dir))),
            Span::styled(mark, dim()),
        ]))
    });
    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(title))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");
    let mut state = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(list, area, &mut state);
}

/// Draw the preview pane on the right of `area` when it is on and fits;
/// returns what is left for the list.
fn render_preview(frame: &mut Frame, app: &mut App, area: Rect) -> Rect {
    let Some(pane) = preview_pane(area).filter(|_| app.wants_preview()) else {
        return area;
    };
    let preview = &mut app.preview;
    if preview.path.is_some() {
        render_picture(frame, " preview ", &mut preview.pane, pane);
    } else {
        let block = Block::default().borders(Borders::ALL).title(" preview ");
        let inner = block.inner(pane);
        frame.render_widget(block, pane);
        frame.render_widget(Paragraph::new("no pages").style(dim()), inner);
    }
    Rect {
        width: area.width - pane.width,
        ..area
    }
}

/// Shared directory listing used by Browse, Open and Setup: directories (with
/// a trailing `/`) above images, and the preview pane.
fn render_list(frame: &mut Frame, app: &mut App, area: Rect, title: &str) {
    let area = render_preview(frame, app, area);
    let items: Vec<ListItem> = app.entries.iter().map(|e| list_item(app, e)).collect();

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

fn list_item(app: &App, entry: &Entry) -> ListItem<'static> {
    let name = scan::file_name(&entry.path).unwrap_or("<?>");
    match entry.kind {
        EntryKind::Dir => {
            let mut spans = vec![Span::styled(
                format!("{name}/"),
                Style::default().fg(Color::Cyan),
            )];
            if let Some(read) = app.history.get(&entry.path) {
                spans.push(Span::styled(format!("  {}", read.mark()), dim()));
            }
            ListItem::new(Line::from(spans))
        }
        EntryKind::Image => ListItem::new(name.to_string()),
    }
}

fn render_view(frame: &mut Frame, app: &mut App, area: Rect) {
    render_picture(frame, " view ", &mut app.view, area);
}

/// A bordered pane with a rendered page centered in it, or why there is none.
fn render_picture(frame: &mut Frame, title: &str, pane: &mut Pane, area: Rect) {
    let block = Block::default().borders(Borders::ALL).title(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let failed = pane.failed;
    match &mut pane.shown {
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
        _ if app.notice.is_some() => format!(" {}", app.notice.as_deref().unwrap_or_default()),
        Mode::Dashboard => {
            " HOME  [j/k move, Enter or its key opens, 1-5 open a recent read, Q quit]".to_string()
        }
        Mode::Recent => format!(
            " RECENT  {} read(s)  [j/k move, Enter open, q home, Q quit]",
            app.reads(Mode::Recent).count(),
        ),
        Mode::Browse | Mode::Open => format!(
            " {}  {}  {} item(s)  [j/k move, Enter open, h up, q home, Q quit]",
            if app.mode == Mode::Open {
                "OPEN"
            } else {
                "BROWSE"
            },
            app.cwd.display(),
            app.len(),
        ),
        Mode::Options => " OPTIONS  [j/k move, h/l change, r reset, q home, Q quit]".to_string(),
        Mode::Bookmarks => format!(
            " BOOKMARKS  {}  [j/k move, Enter open, d delete, q home, Q quit]",
            app.bookmarks.list().len(),
        ),
        Mode::Setup => format!(
            " SETUP  {}  [j/k move, Enter open, h up, s set library, q home, Q quit]",
            app.cwd.display(),
        ),
        Mode::View => format!(
            " VIEW  page {}/{}  fit:{} {}%  [n/p page, [/] chapter, m/M bookmark, hjkl pan, f fit, +/- zoom, 0 reset, q back, Q quit]",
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
    use crate::history::History;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};

    fn screen(w: u16, h: u16) -> String {
        let mut app = App::home(std::env::temp_dir(), Config::default(), History::default());
        draw(&mut app, w, h)
    }

    fn draw(app: &mut App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| render(f, app)).unwrap();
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
        assert!(big.contains("> b  Library") && !big.contains("soon"));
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

    #[test]
    fn options_rows_and_hint() {
        let mut app = App::home(std::env::temp_dir(), Config::default(), History::default());
        app.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        let s = draw(&mut app, 100, 20);
        assert!(s.contains("Preview             on"), "{s}");
        assert!(s.contains("> Fit                 height"), "{s}");
        assert!(s.contains("Graphics            auto"), "{s}");
        assert!(s.contains("how a newly opened folder fits pages"), "{s}");
        assert!(s.contains("OPTIONS  [j/k move"), "{s}");
    }

    #[test]
    fn bookmarks_on_the_dashboard_and_their_screen() {
        let mut app = App::home(std::env::temp_dir(), Config::default(), History::default());
        assert!(
            !draw(&mut app, 100, 40)
                .lines()
                .any(|l| l.trim() == "Bookmarks")
        );
        for page in [Some(0), Some(11), Some(2), None] {
            app.bookmarks.toggle(Path::new("/lib/Vol 03"), page);
        }
        let s = draw(&mut app, 100, 40);
        let title = s.lines().position(|l| l.trim() == "Bookmarks").unwrap();
        let rows: Vec<_> = s.lines().skip(title + 1).take(4).map(str::trim).collect();
        assert_eq!(
            rows,
            ["Vol 03  volume", "Vol 03  p.3", "Vol 03  p.12", ""],
            "{s}"
        );
        let low = draw(&mut app, 100, 20);
        assert!(!low.lines().any(|l| l.trim() == "Bookmarks"), "{low}");

        app.on_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
        let s = draw(&mut app, 100, 20);
        assert!(
            s.contains("> Vol 03  volume") && s.contains("Vol 03  p.1 "),
            "{s}"
        );
        assert!(s.contains("BOOKMARKS  4  "), "{s}");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let s = draw(&mut app, 100, 20);
        assert!(s.contains(" no pages in /lib/Vol 03"), "{s}");
    }

    #[test]
    fn preview_pane_on_wide_screens_only() {
        let root = crate::scan::fixture::tree("ui-preview", &["v"], &["v/1.png"]);
        let mut app = App::home(root.clone(), Config::default(), History::default());
        app.on_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
        app.sync_preview();
        let wide = draw(&mut app, 120, 20);
        let top = wide.lines().next().unwrap();
        assert_eq!(top.chars().nth(60), Some('┌'), "pane at column 60\n{wide}");
        assert!(top.contains(" preview "), "{wide}");
        assert!(
            wide.contains("loading…") && top.contains(" tankobon "),
            "{wide}"
        );
        let narrow = draw(&mut app, 99, 20);
        assert!(!narrow.contains(" preview "), "{narrow}");

        app.history.record(&root.join("v"), 0, 2);
        app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        app.sync_preview();
        let recent = draw(&mut app, 120, 20);
        let top = recent.lines().next().unwrap();
        assert!(
            top.contains(" recent ") && top.contains(" preview "),
            "{recent}"
        );

        for c in ['q', 's', 'l', 'q', 'r'] {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        let off = draw(&mut app, 120, 20);
        assert!(
            off.contains(" recent ") && !off.contains(" preview "),
            "{off}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recent_lines_are_centered_and_clipped() {
        let margins = |s: &str, needle: &str| {
            let l = s.lines().find(|l| l.trim().starts_with(needle)).unwrap();
            let t = l.trim_start();
            (l.len() - t.len(), t.len() - t.trim_end().len())
        };
        let long = "Kono Subarashii Sekai ni Shukufuku wo Vol 01 (Digital) (danke)";
        let mut history = History::default();
        history.record(&std::path::Path::new("/lib").join(long), 3, 9);
        history.record(std::path::Path::new("/lib/Short"), 11, 120);
        let mut app = App::home(std::env::temp_dir(), Config::default(), history);
        for w in [100, 50] {
            let s = draw(&mut app, w, 30);
            for needle in ["1  Short", "Recent"] {
                let (l, r) = margins(&s, needle);
                assert!(l.abs_diff(r) <= 1, "{needle}: {l} vs {r}\n{s}");
            }
            assert!(s.contains("…  p.4/9") && !s.contains("(danke)"), "{s}");
            let col = |n: &str| s.lines().find_map(|l| l.find(n)).unwrap();
            assert_eq!(col("1  Short"), col("2  Kono"), "{s}");
            assert_eq!(
                col("p.12/120") - col("1  Short"),
                {
                    let l = s.lines().find(|l| l.contains("2  Kono")).unwrap();
                    l[..l.find("p.4/9").unwrap()].chars().count() - col("2  Kono")
                },
                "{s}"
            );
        }
        assert_eq!(
            margins(&draw(&mut app, 100, 30), "q  Quit").0,
            margins(&screen(100, 30), "q  Quit").0
        );
    }

    #[test]
    fn recent_rows_and_read_marks() {
        let root = crate::scan::fixture::tree("ui-recent", &["Vol 01", "Vol 02"], &[]);
        let mut history = History::default();
        history.record(&root.join("Vol 01"), 11, 40);
        history.record(&root.join("Vol 02"), 39, 40);
        let mut app = App::home(root.clone(), Config::default(), history);

        let home = draw(&mut app, 100, 40);
        assert!(
            home.contains("1  Vol 01  p.12/40") && !home.contains("Vol 02"),
            "{home}"
        );
        app.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
        for _ in SETTINGS {
            app.on_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        }
        let options = draw(&mut app, 100, 20);
        assert!(
            options.contains("> Auto-remove done    everywhere"),
            "{options}"
        );
        app.on_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));

        let home = draw(&mut app, 100, 40);
        assert!(
            home.contains("1  Vol 02  done") && home.contains("2  Vol 01  p.12/40"),
            "{home}"
        );
        assert!(home.contains("> c  Continue"), "{home}");

        app.on_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
        let browse = draw(&mut app, 60, 10);
        assert!(
            browse.contains("Vol 01/  p.12/40") && browse.contains("Vol 02/  done"),
            "{browse}"
        );

        app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        let recent = draw(&mut app, 60, 10);
        assert!(
            recent.contains("> Vol 02  done") && recent.contains("RECENT  2 read(s)"),
            "{recent}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
