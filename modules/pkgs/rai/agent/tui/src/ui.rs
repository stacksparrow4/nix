use std::{sync::OnceLock, time::Instant};

use rai_protocol::{EndpointRow, SandboxState};
use rai_tree::SandboxMode;
use ratatui::{
    style::Style,
    text::{Line, Span},
};

use crate::{
    app::App,
    conversation::View,
    editor::ViMode,
    keymap::Mode,
    term::ansi,
    text::{truncate, width},
    theme::*,
};

const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const FRAME_MS: u128 = 80;
const TOP_PADDING: usize = 2;
const PICKER_ROWS: usize = 10;

const USD_TO_AUD: f64 = 1.44;

pub fn cost(usd: f64) -> String {
    let cost = usd * USD_TO_AUD;
    if cost == 0.0 {
        return "A$0".to_string();
    }
    if cost < 0.01 {
        format!("A${cost:.4}")
    } else if cost < 1.0 {
        format!("A${cost:.3}")
    } else {
        format!("A${cost:.2}")
    }
}

fn tps(tps: Option<f64>) -> String {
    match tps {
        Some(tps) => format!("{tps:.0}"),
        None => "?".to_string(),
    }
}

fn zdr(zdr: Option<bool>) -> String {
    match zdr {
        Some(true) => "yes".to_string(),
        Some(false) => "no".to_string(),
        None => "?".to_string(),
    }
}

pub fn spinner() -> &'static str {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let ms = ORIGIN.get_or_init(Instant::now).elapsed().as_millis();
    FRAMES[(ms / FRAME_MS) as usize % FRAMES.len()]
}

pub fn tokens(n: u64) -> String {
    let n = n as f64;
    let sig = |v: f64| {
        if v < 9.995 {
            format!("{v:.2}")
        } else if v < 99.95 {
            format!("{v:.1}")
        } else {
            format!("{v:.0}")
        }
    };
    if n < 1000.0 {
        format!("{n}")
    } else if n < 999_500.0 {
        format!("{}K", sig(n / 1e3))
    } else {
        format!("{}M", sig(n / 1e6))
    }
}

pub fn document(app: &mut App, width: usize) -> (Vec<String>, (usize, usize)) {
    let view = View {
        width,
        expanded: app.expanded,
        thinking: app.show_thinking,
    };
    let mut lines = vec![String::new(); TOP_PADDING];
    lines.extend(app.conv.lines(view, &app.tool_started));

    let bash_running = app
        .conv
        .nodes
        .last()
        .is_some_and(|n| n.user_bash().is_some() && n.status.is_running());
    if app.busy() && !bash_running {
        lines.push(String::new());
        let line = Line::from(vec![
            Span::raw(" "),
            Span::styled(spinner(), fg(ACCENT)),
            Span::raw(" "),
            Span::styled("Working", fg(MUTED)),
        ]);
        lines.push(ansi(&line, width));
    }

    if app.mode == Mode::Models {
        let cursor = model_picker(app, width, &mut lines);
        lines.push(ansi(&footer(app, width), width));
        return (lines, cursor);
    }

    if app.mode == Mode::Endpoints {
        let cursor = endpoint_picker(app, width, &mut lines);
        lines.push(ansi(&footer(app, width), width));
        return (lines, cursor);
    }

    let border = if app.editor.text().trim_start().starts_with('!') {
        fg(BASH_MODE)
    } else {
        fg(THINKING_OFF)
    };
    let (rows, cursor) = app
        .editor
        .layout(width.saturating_sub(1), Style::default().bg(SELECTED_BG));
    lines.push(String::new());
    lines.push(ansi(&Line::from(Span::styled("─".repeat(width), border)), width));
    let editor_top = lines.len();
    for row in rows {
        lines.push(ansi(&row.style(fg(TEXT)), width));
    }

    let name = match app.mode {
        Mode::Normal => Some("NORMAL"),
        Mode::Visual if app.editor.mode() == ViMode::VLine => Some("VISUAL LINE"),
        Mode::Visual => Some("VISUAL"),
        _ => None,
    };
    let bottom = match name {
        Some(name) => {
            let pending = app.editor.pending();
            let label = if pending.is_empty() {
                format!(" {name} ")
            } else {
                format!(" {name} {pending} ")
            };
            let lw = crate::text::width(&label);
            if width > lw + 2 {
                format!("{}{label}", "─".repeat(width - lw))
            } else {
                "─".repeat(width)
            }
        }
        None => "─".repeat(width),
    };
    lines.push(ansi(&Line::from(Span::styled(bottom, border)), width));
    lines.push(ansi(&footer(app, width), width));

    (lines, (editor_top + cursor.0, cursor.1))
}

fn model_picker(app: &App, w: usize, lines: &mut Vec<String>) -> (usize, usize) {
    let border = fg(BORDER_ACCENT);
    lines.push(String::new());
    lines.push(ansi(&Line::from(Span::styled("─".repeat(w), border)), w));

    let prompt = " model: ";
    let cursor = (
        lines.len(),
        (width(prompt) + width(&app.model_filter)).min(w.saturating_sub(1)),
    );
    lines.push(ansi(
        &Line::from(vec![
            Span::styled(prompt, fg(MUTED)),
            Span::styled(app.model_filter.clone(), fg(TEXT)),
        ]),
        w,
    ));

    let matches = app.model_matches();
    if matches.is_empty() {
        lines.push(ansi(
            &Line::from(Span::styled("   No matching models", fg(MUTED))),
            w,
        ));
    }
    let start = (app.model_sel + 1).saturating_sub(PICKER_ROWS);
    for (i, m) in matches.iter().enumerate().skip(start).take(PICKER_ROWS) {
        let key = m.key();
        let selected = i == app.model_sel;
        let mut spans = vec![
            Span::styled(if selected { " → " } else { "   " }, fg(ACCENT)),
            Span::styled(
                key.clone(),
                if selected { bold(ACCENT) } else { fg(TEXT) },
            ),
            Span::styled(format!("  {}", tokens(m.context_window)), fg(DIM)),
        ];
        if key == app.model {
            spans.push(Span::styled(" ✓", fg(SUCCESS)));
        }
        lines.push(ansi(&Line::from(spans), w));
    }
    if matches.len() > PICKER_ROWS {
        lines.push(ansi(
            &Line::from(Span::styled(
                format!("   ({}/{})", app.model_sel + 1, matches.len()),
                fg(DIM),
            )),
            w,
        ));
    }

    lines.push(ansi(&Line::from(Span::styled("─".repeat(w), border)), w));
    cursor
}


fn endpoint_picker(app: &App, w: usize, lines: &mut Vec<String>) -> (usize, usize) {
    let border = fg(BORDER_ACCENT);
    lines.push(String::new());
    lines.push(ansi(&Line::from(Span::styled("─".repeat(w), border)), w));

    let view_only = if app.endpoint_view_only {
        " (view only)"
    } else {
        ""
    };
    lines.push(ansi(
        &Line::from(Span::styled(
            format!(" openrouter endpoints — {}{view_only}", app.endpoint_model),
            bold(ACCENT),
        )),
        w,
    ));
    let note = if app.endpoint_view_only {
        "all quants · tool-capable · cheapest first · routing ignored by this transport"
    } else {
        "all quants · tool-capable · cheapest first"
    };
    lines.push(ansi(&Line::from(Span::styled(note, fg(MUTED))), w));

    let prompt = " filter: ";
    let cursor = (
        lines.len(),
        (width(prompt) + width(&app.endpoint_filter)).min(w.saturating_sub(1)),
    );
    lines.push(ansi(
        &Line::from(vec![
            Span::styled(prompt, fg(MUTED)),
            Span::styled(app.endpoint_filter.clone(), fg(TEXT)),
        ]),
        w,
    ));
    lines.push(String::new());

    let matches = app.endpoint_matches();
    if matches.is_empty() {
        lines.push(ansi(
            &Line::from(Span::styled("   no matching endpoints", fg(MUTED))),
            w,
        ));
    } else {
        let levels = EndpointRow::levels(&app.endpoints);
        let mut header = vec![
            "provider".to_string(),
            "quant".to_string(),
            "zdr".to_string(),
            "ctx".to_string(),
            "cost".to_string(),
        ];
        header.extend(levels.iter().map(|level| format!("{level} tok/s")));
        let cells: Vec<Vec<String>> = matches
            .iter()
            .map(|row| {
                let mut cells = vec![
                    row.provider.clone(),
                    row.quant.clone(),
                    zdr(row.zdr),
                    row.context.map(tokens).unwrap_or_else(|| "?".to_string()),
                    cost(row.cost()),
                ];
                cells.extend(levels.iter().map(|level| tps(row.tps(level))));
                cells
            })
            .collect();
        let widths: Vec<usize> = header
            .iter()
            .enumerate()
            .map(|(index, title)| {
                cells
                    .iter()
                    .map(|row| width(&row[index]))
                    .chain([width(title)])
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let line = |row: &[String]| -> String {
            row.iter()
                .enumerate()
                .map(|(index, cell)| match row.len() - index {
                    1 => cell.clone(),
                    _ => format!("{cell}{}", " ".repeat(widths[index].saturating_sub(width(cell)))),
                })
                .collect::<Vec<_>>()
                .join("  ")
        };

        lines.push(ansi(
            &Line::from(Span::styled(format!("  {}", line(&header)), fg(MUTED))),
            w,
        ));
        let total = matches.len();
        let start = (app.endpoint_sel + 1).saturating_sub(PICKER_ROWS);
        for index in start..(start + PICKER_ROWS).min(total) {
            let row = matches[index];
            let selected = index == app.endpoint_sel;
            let pinned = app
                .pins
                .get(&app.endpoint_model)
                .is_some_and(|pin| pin.tag == row.tag);
            let cursor = if selected { " → " } else { "   " };
            let marker = if pinned { "✓ " } else { "  " };
            let text = line(&cells[index]);
            let spans = vec![
                Span::styled(cursor, fg(ACCENT)),
                Span::styled(marker, fg(SUCCESS)),
                Span::styled(
                    text,
                    if selected { bold(ACCENT) } else { fg(TEXT) },
                ),
            ];
            lines.push(ansi(&Line::from(spans), w));
        }
        if total > PICKER_ROWS {
            lines.push(ansi(
                &Line::from(Span::styled(
                    format!("   ({}/{total})", app.endpoint_sel + 1),
                    fg(DIM),
                )),
                w,
            ));
        }
    }

    lines.push(String::new());
    let help = if app.endpoint_view_only {
        "type to filter · ↑↓ move · enter/esc close"
    } else {
        "type to filter · ↑↓ move · enter pin · esc cancel"
    };
    lines.push(ansi(&Line::from(Span::styled(help, fg(DIM))), w));
    lines.push(ansi(&Line::from(Span::styled("─".repeat(w), border)), w));
    cursor
}

fn footer(app: &App, w: usize) -> Line<'static> {
    let mut parts = vec![];
    let usage = app
        .conv
        .nodes
        .iter()
        .rev()
        .find_map(|n| n.turn().and_then(|t| t.message.usage()));
    if let Some(u) = &usage {
        let prompt = u.input + u.cache_read + u.cache_write;
        if prompt > 0 {
            parts.push(format!("CH{:.1}%", u.cache_read as f64 * 100.0 / prompt as f64));
        }
    }
    if let Some(m) = app.current_model() {
        let used = usage.as_ref().map_or(0, |u| u.total);
        parts.push(format!("{}/{}", tokens(used), tokens(m.context_window)));
    }
    if let Some(tps) = &app.tps {
        parts.push(tps.clone());
    }
    if !app.gens.is_empty() {
        parts.push(format!("{} running", app.gens.len()));
    }
    let left = parts.join(" ");

    let sandbox = match app.selected_sandbox() {
        Some(s) if s.mode == SandboxMode::None => None,
        Some(s) => Some(match s.state {
            SandboxState::Ready => s.mode.label().to_string(),
            SandboxState::Starting => format!("{} (starting)", s.mode.label()),
            SandboxState::Gone => format!("{} (gone)", s.mode.label()),
        }),
        None => Some("no sandbox".to_string()),
    };
    let model = match app.pin_label() {
        Some(pin) => format!("({pin}) {}", app.model),
        None => app.model.clone(),
    };
    let thinking = app
        .current_model()
        .filter(|m| m.reasoning())
        .map(|_| app.effective_thinking());
    let right = [sandbox, Some(model), thinking]
        .into_iter()
        .flatten()
        .collect::<Vec<String>>()
        .join(" · ");

    let lw = width(&left);
    let rw = width(&right);
    let dim = fg(DIM);
    if lw + 2 + rw <= w {
        return Line::from(vec![
            Span::styled(left, dim),
            Span::raw(" ".repeat(w - lw - rw)),
            Span::styled(right, dim),
        ]);
    }
    let avail = w.saturating_sub(lw + 2);
    if avail > 0 {
        let right = truncate(&right, avail);
        let pad = w.saturating_sub(lw + width(&right));
        return Line::from(vec![
            Span::styled(left, dim),
            Span::raw(" ".repeat(pad)),
            Span::styled(right, dim),
        ]);
    }
    Line::from(Span::styled(truncate(&left, w), dim))
}
