use ratatui::{
    Frame,
    layout::{Constraint, Layout, Position, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};

use crate::{app::App, keymap::Mode, text::truncate};

const MAX_EDITOR_ROWS: usize = 8;

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let inner_width = area.width.saturating_sub(2) as usize;
    let (editor_rows, editor_cursor) = app.editor.layout(inner_width);
    let editor_height = editor_rows.len().clamp(1, MAX_EDITOR_ROWS) as u16 + 2;

    let [main, editor, status] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(editor_height),
        Constraint::Length(1),
    ])
    .areas(area);

    if matches!(app.mode, Mode::Tree | Mode::Search) {
        let [tree, conv] =
            Layout::vertical([Constraint::Percentage(45), Constraint::Percentage(55)]).areas(main);
        draw_tree(f, tree, app);
        draw_conversation(f, conv, app);
    } else {
        draw_conversation(f, main, app);
    }

    draw_editor(f, editor, app, editor_rows, editor_cursor);
    draw_status(f, status, app);
}

fn draw_tree(f: &mut Frame, area: Rect, app: &mut App) {
    let title = if app.detailed {
        " tree · detailed "
    } else {
        " tree · compact "
    };
    let block = Block::default()
        .borders(Borders::BOTTOM)
        .title(title)
        .border_style(Style::default().fg(Color::DarkGray));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let lines = app.tree_lines(inner.height as usize, inner.width as usize);
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_conversation(f: &mut Frame, area: Rect, app: &mut App) {
    let height = area.height as usize;
    app.conv_height = height;

    if app.conv.nodes.is_empty() {
        let msg = if app.conv.is_loading() {
            "loading…"
        } else {
            "New conversation. Type a prompt and press Enter. Esc twice opens the tree."
        };
        f.render_widget(
            Paragraph::new(Span::styled(msg, Style::default().fg(Color::DarkGray))),
            area,
        );
        return;
    }

    app.conv.ensure_lines(area.width as usize);
    let total = app.conv.lines.len();

    if app.follow || (app.conv.jump_bottom && !app.conv.is_loading()) {
        app.conv.line = total.saturating_sub(1);
        app.conv.scroll = total.saturating_sub(height);
        app.conv.jump_bottom = false;
    }

    app.conv.line = app.conv.line.min(total.saturating_sub(1));
    if app.conv.line < app.conv.scroll {
        app.conv.scroll = app.conv.line;
    }
    if app.conv.line >= app.conv.scroll + height {
        app.conv.scroll = app.conv.line + 1 - height;
    }
    app.conv.scroll = app.conv.scroll.min(total.saturating_sub(1));

    let highlight = app.mode == Mode::Normal;
    let lines: Vec<Line> = app
        .conv
        .lines
        .iter()
        .enumerate()
        .skip(app.conv.scroll)
        .take(height)
        .map(|(i, l)| {
            if highlight && i == app.conv.line {
                l.line.clone().style(Style::default().bg(Color::Rgb(40, 40, 52)))
            } else {
                l.line.clone()
            }
        })
        .collect();

    f.render_widget(Paragraph::new(lines), area);
}

fn draw_editor(
    f: &mut Frame,
    area: Rect,
    app: &App,
    rows: Vec<String>,
    cursor: (usize, usize),
) {
    let title = match &app.cursor {
        None => " new conversation ".to_string(),
        Some(_) => {
            let fork = app
                .cache
                .children
                .get(&app.cursor)
                .is_some_and(|c| !c.is_empty());
            if fork {
                " prompt (fork) ".to_string()
            } else {
                " prompt ".to_string()
            }
        }
    };

    let border = if app.mode == Mode::Insert {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(border);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let visible = inner.height as usize;
    let skip = (cursor.0 + 1).saturating_sub(visible);
    let lines: Vec<Line> = rows
        .into_iter()
        .skip(skip)
        .take(visible)
        .map(Line::from)
        .collect();
    f.render_widget(Paragraph::new(lines), inner);

    if app.mode == Mode::Insert {
        f.set_cursor_position(Position::new(
            inner.x + cursor.1 as u16,
            inner.y + (cursor.0 - skip) as u16,
        ));
    }
}

fn draw_status(f: &mut Frame, area: Rect, app: &App) {
    let (label, color) = match app.mode {
        Mode::Insert => (" INSERT ", Color::Cyan),
        Mode::Normal => (" NORMAL ", Color::Green),
        Mode::Tree => (" TREE ", Color::Magenta),
        Mode::Search => (" SEARCH ", Color::Yellow),
    };

    let mut right = vec![];
    if app.active_generation().is_some() {
        right.push(Span::styled(
            "● generating ",
            Style::default().fg(Color::Yellow),
        ));
    }
    if !app.follow && app.active_generation().is_some() {
        right.push(Span::styled("(detached) ", Style::default().fg(Color::DarkGray)));
    }
    let mut info = vec![
        if app.detailed { "detailed" } else { "compact" },
        &app.workspace,
    ];
    if !app.label.is_empty() {
        info.push(&app.label);
    }
    info.push(&app.model);
    right.push(Span::styled(
        format!("{} ", info.join(" · ")),
        Style::default().fg(Color::DarkGray),
    ));
    let right_width: usize = right.iter().map(|s| crate::text::width(&s.content)).sum();

    let mut spans = vec![
        Span::styled(
            label,
            Style::default()
                .fg(Color::Black)
                .bg(color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];

    let budget = (area.width as usize).saturating_sub(label.len() + 1 + right_width + 1);
    let middle = if app.mode == Mode::Search {
        Span::raw(truncate(&format!("/{}", app.search_input), budget))
    } else if let Some((msg, is_error)) = &app.message {
        Span::styled(
            truncate(msg, budget),
            if *is_error {
                Style::default().fg(Color::Red)
            } else {
                Style::default()
            },
        )
    } else {
        Span::raw("")
    };
    let middle_width = crate::text::width(&middle.content);
    spans.push(middle);
    spans.push(Span::raw(" ".repeat(budget.saturating_sub(middle_width) + 1)));
    spans.extend(right);

    f.render_widget(Paragraph::new(Line::from(spans)), area);

    if app.mode == Mode::Search {
        let x = area.x + (label.len() + 2 + crate::text::width(&app.search_input)) as u16;
        f.set_cursor_position(Position::new(x.min(area.right().saturating_sub(1)), area.y));
    }
}
