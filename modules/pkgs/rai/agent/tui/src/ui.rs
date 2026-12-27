use std::{borrow::Cow, ops::Range, sync::OnceLock, time::Instant};

use rai_protocol::{AuthEvent, AuthPrompt, AuthState, QueueKind, SandboxState, UsageSource, UsageWindow, percentiles};
use rai_protocol::{SandboxMode, SubagentLimit, context_percent, context_used, now_ms, one_line};
use ratatui::{
    style::Style,
    text::{Line, Span},
};

use crate::{
    app::{App, AuthMode, EndpointPicker, LoginFlow, ModelPicker, ModelTarget, ProviderPicker, Screen},
    complete,
    conversation::View,
    editor::ViMode,
    term::ansi,
    text::{truncate, width, wrap_styled},
    theme::*,
};

const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const FRAME_MS: u128 = 80;
const TOP_PADDING: usize = 2;
const PICKER_ROWS: usize = 10;
const COMMAND_ROWS: usize = 5;
const COMMAND_COLUMN: (usize, usize) = (12, 32);
const COMMAND_GAP: usize = 2;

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

fn push<'a>(lines: &mut Vec<String>, w: usize, text: impl Into<Cow<'a, str>>, style: Style) {
    lines.push(ansi(&Line::from(Span::styled(text, style)), w));
}

fn rule(lines: &mut Vec<String>, w: usize, style: Style) {
    push(lines, w, "─".repeat(w), style);
}

fn list_window(sel: usize, total: usize, rows: usize) -> Range<usize> {
    let start = (sel + 1).saturating_sub(rows);
    start..(start + rows).min(total)
}

fn counter(lines: &mut Vec<String>, w: usize, indent: &str, sel: usize, total: usize, rows: usize, style: Style) {
    if total > rows {
        push(lines, w, format!("{indent}({}/{total})", sel + 1), style);
    }
}

fn filter_row(lines: &mut Vec<String>, w: usize, prompt: &str, filter: &str) -> (usize, usize) {
    let cursor = (
        lines.len(),
        (width(prompt) + width(filter)).min(w.saturating_sub(1)),
    );
    lines.push(ansi(
        &Line::from(vec![
            Span::styled(prompt, fg(MUTED)),
            Span::styled(filter, fg(TEXT)),
        ]),
        w,
    ));
    cursor
}

fn arrow(selected: bool) -> &'static str {
    if selected { " → " } else { "   " }
}

pub fn document(app: &App, width: usize) -> (Vec<String>, (usize, usize)) {
    let view = View {
        width,
        expanded: app.chat.expanded,
        thinking: app.chat.show_thinking,
    };
    let mut lines = vec![String::new(); TOP_PADDING];
    let tasks = app.task_progress();
    lines.extend(app.chat.conv.lines(view, &app.chat.tool_started, &tasks));

    let bash_running = app
        .chat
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

    let queue = app.viewed_queue();
    if !queue.is_empty() {
        lines.push(String::new());
        for queued in queue {
            let label = match queued.kind {
                QueueKind::Steer => "Steering",
                QueueKind::FollowUp => "Follow-up",
            };
            push(&mut lines, width, format!(" {label}: {}", one_line(&queued.text, width)), fg(MUTED));
        }
        push(&mut lines, width, " ↳ Alt+Up to edit queued messages", fg(DIM));
    }

    let cursor = match &app.screen {
        Screen::Models(p) => model_picker(app, p, width, &mut lines),
        Screen::Endpoints(p) => endpoint_picker(app, p, width, &mut lines),
        Screen::Providers(p) => provider_picker(p, width, &mut lines),
        Screen::Login(flow) => login_flow(flow, width, &mut lines),
        _ => prompt(app, width, &mut lines),
    };
    lines.push(ansi(&footer(app, width), width));
    (lines, cursor)
}

fn prompt(app: &App, w: usize, lines: &mut Vec<String>) -> (usize, usize) {
    let bash = app.editor.chars().iter().find(|c| !c.is_whitespace()) == Some(&'!');
    let border = fg(if bash { BASH_MODE } else { THINKING_OFF });
    let (rows, cursor) = app
        .editor
        .layout(w.saturating_sub(1), Style::default().bg(SELECTED_BG));
    lines.push(String::new());
    rule(lines, w, border);
    let editor_top = lines.len();
    for row in rows {
        lines.push(ansi(&row.style(fg(TEXT)), w));
    }

    let name = match app.vi_mode() {
        Some(ViMode::Normal) => Some("NORMAL"),
        Some(ViMode::VLine) => Some("VISUAL LINE"),
        Some(ViMode::Visual) => Some("VISUAL"),
        _ => None,
    };
    let label = name.map(|name| match app.editor.pending() {
        pending if pending.is_empty() => format!(" {name} "),
        pending => format!(" {name} {pending} "),
    });
    let bottom = match label {
        Some(label) if w > width(&label) + 2 => {
            format!("{}{label}", "─".repeat(w - width(&label)))
        }
        _ => "─".repeat(w),
    };
    push(lines, w, bottom, border);
    if let Some(menu) = app.path_menu() {
        let entries: Vec<(String, &str)> =
            menu.items.iter().map(|item| (complete::label(item), "")).collect();
        command_menu(&entries, menu.selected, w, lines);
    } else if let Some(menu) = app.command_menu() {
        let entries: Vec<(String, &str)> = menu
            .matches
            .iter()
            .map(|c| (c.name.to_string(), c.description))
            .collect();
        command_menu(&entries, menu.selected, w, lines);
    }
    (editor_top + cursor.0, cursor.1)
}

fn command_menu(entries: &[(String, &str)], selected_idx: usize, w: usize, lines: &mut Vec<String>) {
    let total = entries.len();
    let start = selected_idx
        .saturating_sub(COMMAND_ROWS / 2)
        .min(total.saturating_sub(COMMAND_ROWS));
    let column = entries
        .iter()
        .map(|(name, _)| width(name) + COMMAND_GAP)
        .max()
        .unwrap_or(0)
        .clamp(COMMAND_COLUMN.0, COMMAND_COLUMN.1);
    for (i, (entry_name, entry_description)) in entries.iter().enumerate().skip(start).take(COMMAND_ROWS) {
        let selected = i == selected_idx;
        let arrow = if selected { "→ " } else { "  " };
        let name = truncate(entry_name, column - COMMAND_GAP);
        let room = w.saturating_sub(width(arrow) + column + 2);
        let description = if w > 40 && room > 10 {
            format!(
                "{}{}",
                " ".repeat(column - width(&name)),
                truncate(entry_description, room)
            )
        } else {
            String::new()
        };
        let spans = if selected {
            vec![Span::styled(format!("{arrow}{name}{description}"), fg(ACCENT))]
        } else {
            vec![
                Span::raw(arrow),
                Span::styled(name, fg(TEXT)),
                Span::styled(description, fg(MUTED)),
            ]
        };
        lines.push(ansi(&Line::from(spans), w));
    }
    counter(lines, w, "  ", selected_idx, total, COMMAND_ROWS, fg(MUTED));
}

fn model_picker(app: &App, p: &ModelPicker, w: usize, lines: &mut Vec<String>) -> (usize, usize) {
    let border = fg(BORDER_ACCENT);
    lines.push(String::new());
    rule(lines, w, border);
    let prompt = match p.target {
        ModelTarget::Main => " model: ",
        ModelTarget::Subagent => " subagent model: ",
    };
    let cursor = filter_row(lines, w, prompt, &p.picker.filter);

    let matches = p.matches(&app.server.models);
    if matches.is_empty() {
        push(lines, w, "   No matching models", fg(MUTED));
    }
    let current = app.model_selected(p.target);
    for i in list_window(p.picker.sel, matches.len(), PICKER_ROWS) {
        let m = &matches[i];
        let selected = i == p.picker.sel;
        let detail = match m.info {
            Some(info) => format!("  {}", tokens(info.context_window)),
            None => format!("  same as {}", app.model_label()),
        };
        let mut spans = vec![
            Span::styled(arrow(selected), fg(ACCENT)),
            Span::styled(
                m.choice.label().to_string(),
                if selected { bold(ACCENT) } else { fg(TEXT) },
            ),
            Span::styled(detail, fg(DIM)),
        ];
        if Some(&m.choice) == current.as_ref() {
            spans.push(Span::styled(" ✓", fg(SUCCESS)));
        }
        lines.push(ansi(&Line::from(spans), w));
    }
    counter(lines, w, "   ", p.picker.sel, matches.len(), PICKER_ROWS, fg(DIM));
    rule(lines, w, border);
    cursor
}

fn wrapped(lines: &mut Vec<String>, w: usize, indent: &str, text: &str, style: Style) {
    let room = w.saturating_sub(width(indent)).max(1);
    for row in wrap_styled(&[Span::styled(text.to_string(), style)], room) {
        let mut spans = vec![Span::raw(indent.to_string())];
        spans.extend(row.spans);
        lines.push(ansi(&Line::from(spans), w));
    }
}

fn provider_picker(p: &ProviderPicker, w: usize, lines: &mut Vec<String>) -> (usize, usize) {
    let border = fg(BORDER_ACCENT);
    lines.push(String::new());
    rule(lines, w, border);
    let prompt = match p.mode {
        AuthMode::Login => " log in to: ",
        AuthMode::Logout => " log out of: ",
    };
    let cursor = filter_row(lines, w, prompt, &p.picker.filter);

    let matches = p.matches();
    if matches.is_empty() {
        push(lines, w, "   No matching providers", fg(MUTED));
    }
    for i in list_window(p.picker.sel, matches.len(), PICKER_ROWS) {
        let entry = matches[i];
        let selected = i == p.picker.sel;
        let detail = match entry.detail() {
            Some(detail) => format!("  {} · {detail}", entry.method.label()),
            None => format!("  {}", entry.method.label()),
        };
        let mut spans = vec![
            Span::styled(arrow(selected), fg(ACCENT)),
            Span::styled(
                entry.provider.name.clone(),
                if selected { bold(ACCENT) } else { fg(TEXT) },
            ),
            Span::styled(detail, fg(DIM)),
        ];
        if p.mode == AuthMode::Login {
            if entry.configured() {
                spans.push(Span::styled(" ✓", fg(SUCCESS)));
            } else if entry.provider.status == Some(AuthState::Unresolved) {
                spans.push(Span::styled(" (stored credential not working)", fg(MUTED)));
            }
        }
        lines.push(ansi(&Line::from(spans), w));
    }
    counter(lines, w, "   ", p.picker.sel, matches.len(), PICKER_ROWS, fg(DIM));
    let help = match p.mode {
        AuthMode::Login => "type to filter · ↑↓ move · enter log in · esc cancel",
        AuthMode::Logout => "type to filter · ↑↓ move · enter log out · esc cancel",
    };
    push(lines, w, help, fg(DIM));
    rule(lines, w, border);
    cursor
}

fn login_flow(flow: &LoginFlow, w: usize, lines: &mut Vec<String>) -> (usize, usize) {
    let border = fg(BORDER_ACCENT);
    lines.push(String::new());
    rule(lines, w, border);
    push(
        lines,
        w,
        format!(" Log in to {} ({})", flow.name, flow.method.label()),
        bold(ACCENT),
    );

    for event in &flow.events {
        match event {
            AuthEvent::AuthUrl { url, instructions } => {
                push(lines, w, " Open this URL in your browser:", fg(TEXT));
                wrapped(lines, w, "   ", url, fg(ACCENT));
                if let Some(instructions) = instructions {
                    wrapped(lines, w, " ", instructions, fg(MUTED));
                }
            }
            AuthEvent::DeviceCode {
                user_code,
                verification_uri,
            } => {
                push(lines, w, " Open this URL in your browser:", fg(TEXT));
                wrapped(lines, w, "   ", verification_uri, fg(ACCENT));
                lines.push(ansi(
                    &Line::from(vec![
                        Span::styled(" Enter code: ", fg(TEXT)),
                        Span::styled(user_code.clone(), bold(ACCENT)),
                    ]),
                    w,
                ));
            }
            AuthEvent::Info { message, links } => {
                wrapped(lines, w, " ", message, fg(TEXT));
                for link in links {
                    let text = match &link.label {
                        Some(label) => format!("{label}: {}", link.url),
                        None => link.url.clone(),
                    };
                    wrapped(lines, w, "   ", &text, fg(ACCENT));
                }
            }
            AuthEvent::Progress { message } => wrapped(lines, w, " ", message, fg(MUTED)),
        }
    }

    let mut cursor = None;
    match &flow.prompt {
        None => {
            lines.push(ansi(
                &Line::from(vec![
                    Span::raw(" "),
                    Span::styled(spinner(), fg(ACCENT)),
                    Span::styled(" Waiting…", fg(MUTED)),
                ]),
                w,
            ));
        }
        Some(prompt) => {
            lines.push(String::new());
            wrapped(lines, w, " ", prompt.request.message(), fg(TEXT));
            match &prompt.request {
                AuthPrompt::Select { .. } => {
                    cursor = Some(filter_row(lines, w, " filter: ", &prompt.picker.filter));
                    let options = prompt.options();
                    if options.is_empty() {
                        push(lines, w, "   No matching options", fg(MUTED));
                    }
                    for i in list_window(prompt.picker.sel, options.len(), PICKER_ROWS) {
                        let option = options[i];
                        let selected = i == prompt.picker.sel;
                        let mut spans = vec![
                            Span::styled(arrow(selected), fg(ACCENT)),
                            Span::styled(
                                option.label.clone(),
                                if selected { bold(ACCENT) } else { fg(TEXT) },
                            ),
                        ];
                        if let Some(description) = &option.description {
                            spans.push(Span::styled(format!("  {description}"), fg(DIM)));
                        }
                        lines.push(ansi(&Line::from(spans), w));
                    }
                    counter(lines, w, "   ", prompt.picker.sel, options.len(), PICKER_ROWS, fg(DIM));
                }
                request => {
                    let value = match request {
                        AuthPrompt::Secret { .. } => "•".repeat(prompt.picker.filter.chars().count()),
                        _ => prompt.picker.filter.clone(),
                    };
                    let row = lines.len();
                    let shown = truncate(&value, w.saturating_sub(4));
                    let col = (3 + width(&shown)).min(w.saturating_sub(1));
                    let mut spans = vec![Span::styled(" > ", fg(ACCENT)), Span::styled(shown, fg(TEXT))];
                    if value.is_empty()
                        && let Some(placeholder) = request.placeholder()
                    {
                        spans.push(Span::styled(placeholder.to_string(), fg(DIM)));
                    }
                    lines.push(ansi(&Line::from(spans), w));
                    cursor = Some((row, col));
                }
            }
        }
    }

    lines.push(String::new());
    let mut help = vec![];
    if prompt_is_select(flow) {
        help.push("↑↓ move · enter select");
    } else if flow.prompt.is_some() {
        help.push("enter submit");
    }
    if flow.link.is_some() {
        help.push(if flow.copied { "ctrl+x copied" } else { "ctrl+x copy link" });
    }
    help.push("esc cancel");
    let help_row = lines.len();
    push(lines, w, format!(" {}", help.join(" · ")), fg(DIM));
    rule(lines, w, border);
    cursor.unwrap_or((help_row, 0))
}

fn prompt_is_select(flow: &LoginFlow) -> bool {
    flow.prompt
        .as_ref()
        .is_some_and(|p| matches!(p.request, AuthPrompt::Select { .. }))
}

fn endpoint_picker(app: &App, p: &EndpointPicker, w: usize, lines: &mut Vec<String>) -> (usize, usize) {
    let border = fg(BORDER_ACCENT);
    lines.push(String::new());
    rule(lines, w, border);
    let view_only = if p.view_only { " (view only)" } else { "" };
    push(lines, w, format!(" openrouter endpoints — {}{view_only}", p.model), bold(ACCENT));
    let note = match p.view_only {
        true => "all quants · tool-capable · cheapest first · routing ignored by this transport",
        false => "all quants · tool-capable · cheapest first",
    };
    push(lines, w, note, fg(MUTED));
    let cursor = filter_row(lines, w, " filter: ", &p.picker.filter);
    lines.push(String::new());

    let matches = p.matches();
    if matches.is_empty() {
        push(lines, w, "   no matching endpoints", fg(MUTED));
    } else {
        let levels = percentiles(&p.rows);
        let mut header = vec![
            "provider".to_string(),
            "quant".to_string(),
            "zdr".to_string(),
            "ctx".to_string(),
            "cost".to_string(),
        ];
        header.extend(levels.iter().map(|level| format!("p{level} tok/s")));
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
                cells.extend(levels.iter().map(|level| tps(row.tps(*level))));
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

        push(lines, w, format!("  {}", line(&header)), fg(MUTED));
        let pinned = app.server.pins.get(&p.model);
        for index in list_window(p.picker.sel, matches.len(), PICKER_ROWS) {
            let selected = index == p.picker.sel;
            let marker = match pinned.is_some_and(|pin| pin.tag == matches[index].tag) {
                true => "✓ ",
                false => "  ",
            };
            let spans = vec![
                Span::styled(arrow(selected), fg(ACCENT)),
                Span::styled(marker, fg(SUCCESS)),
                Span::styled(
                    line(&cells[index]),
                    if selected { bold(ACCENT) } else { fg(TEXT) },
                ),
            ];
            lines.push(ansi(&Line::from(spans), w));
        }
        counter(lines, w, "   ", p.picker.sel, matches.len(), PICKER_ROWS, fg(DIM));
    }

    lines.push(String::new());
    let help = match p.view_only {
        true => "type to filter · ↑↓ move · enter/esc close",
        false => "type to filter · ↑↓ move · enter pin · esc cancel",
    };
    push(lines, w, help, fg(DIM));
    rule(lines, w, border);
    cursor
}

fn fixed(x: f64, digits: usize) -> String {
    let scale = 10f64.powi(digits as i32);
    format!("{:.digits$}", (x * scale).round() / scale)
}

fn context_tokens(n: u64) -> String {
    let n = n as f64;
    if n < 1e3 {
        format!("{n}")
    } else if n < 1e4 {
        format!("{}k", fixed(n / 1e3, 1))
    } else if n < 1e6 {
        format!("{}k", (n / 1e3).round())
    } else if n < 1e7 {
        format!("{}M", fixed(n / 1e6, 1))
    } else {
        format!("{}M", (n / 1e6).round())
    }
}

fn context(app: &App) -> Span<'static> {
    let window = app.current_model().map_or(0, |m| m.context_window);
    let used = context_used(&app.chat.conv.nodes);
    let (text, percent) = match context_percent(used, window) {
        Some(percent) => (
            format!("{used}/{} ({}%)", context_tokens(window), fixed(percent, 1)),
            percent,
        ),
        None => (format!("?/{} (?)", context_tokens(window)), 0.0),
    };
    let color = if percent > 90.0 {
        ERROR
    } else if percent > 70.0 {
        WARNING
    } else {
        DIM
    };
    Span::styled(text, fg(color))
}

fn truncate_spans(spans: Vec<Span<'static>>, max: usize) -> Vec<Span<'static>> {
    let total: usize = spans.iter().map(|s| width(&s.content)).sum();
    if total <= max {
        return spans;
    }
    let mut out = vec![];
    let mut used = 0;
    for span in spans {
        let w = width(&span.content);
        if used + w < max {
            used += w;
            out.push(span);
            continue;
        }
        let keep = truncate(&span.content, max - used);
        out.push(Span::styled(keep.trim_end_matches('…').to_string(), span.style));
        break;
    }
    out.push(Span::styled("…", fg(DIM)));
    out
}

fn usage_delta(resets_at: Option<i64>) -> Option<String> {
    let resets_at = resets_at?;
    let ms = resets_at.saturating_sub(now_ms());
    if ms <= 0 {
        return Some("now".to_string());
    }
    let mins = ms / 60_000;
    let days = mins / 1440;
    let hours = (mins % 1440) / 60;
    let minutes = mins % 60;
    Some(if days > 0 {
        if hours > 0 {
            format!("{days}d{hours}h")
        } else {
            format!("{days}d")
        }
    } else if hours > 0 {
        if minutes > 0 {
            format!("{hours}h{minutes}m")
        } else {
            format!("{hours}h")
        }
    } else {
        format!("{minutes}m")
    })
}

fn usage_window(window: &UsageWindow) -> String {
    let reset = usage_delta(window.resets_at)
        .map(|delta| format!(" (reset {delta})"))
        .unwrap_or_default();
    format!("{}%{reset}", window.percent.round() as i64)
}

fn usage_span(app: &App, available: usize) -> Option<Span<'static>> {
    let info = app
        .usage
        .info
        .as_ref()
        .filter(|info| Some(&info.model) == app.settings.model.as_ref())?;
    match info.source {
        UsageSource::Openrouter => {
            let credits = info.usage.credits.as_ref()?;
            let remaining = credits.total_credits - credits.total_usage;
            Some(Span::styled(
                format!("{} used ({} left)", cost(app.session_cost()), cost(remaining)),
                fg(DIM),
            ))
        }
        UsageSource::Anthropic | UsageSource::Openai => {
            let primary = usage_window(info.usage.primary.as_ref()?);
            if matches!(app.screen, Screen::Prompt) && app.chat.conv.nodes.is_empty() {
                if let Some(weekly) = &info.usage.secondary {
                    let both = format!("hourly {primary} weekly {}", usage_window(weekly));
                    if width(&both) <= available {
                        return Some(Span::styled(both, fg(DIM)));
                    }
                }
            }
            Some(Span::styled(format!("usage {primary}"), fg(DIM)))
        }
    }
}

fn footer(app: &App, w: usize) -> Line<'static> {
    let dim = fg(DIM);
    let mut parts: Vec<Span<'static>> = vec![];
    let usage = app
        .chat
        .conv
        .nodes
        .iter()
        .rev()
        .find_map(|n| n.turn().and_then(|t| t.message.usage()));
    if let Some(u) = &usage {
        let prompt = u.input + u.cache_read + u.cache_write;
        if prompt > 0 {
            parts.push(Span::styled(
                format!("CH{:.1}%", u.cache_read as f64 * 100.0 / prompt as f64),
                dim,
            ));
        }
    }
    parts.push(context(app));
    if let Some(tps) = &app.chat.tps {
        parts.push(Span::styled(tps.clone(), dim));
    }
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
        Some(pin) => format!("({pin}) {}", app.model_label()),
        None => app.model_label().to_string(),
    };
    let thinking = app
        .current_model()
        .filter(|m| m.reasoning())
        .map(|_| app.effective_thinking().to_string());
    let subagent = app
        .settings
        .subagent_model
        .key()
        .map(|key| format!("sub:{key}"));
    let subagent_limit = match app.settings.subagent_limit {
        SubagentLimit::Inherit => None,
        limit => Some(format!("sub limit: {}", limit.label())),
    };
    let viewing = app.chat.conv.spawned_by().map(|_| "subagent (ctrl+g to return)".to_string());
    let right = [
        viewing,
        app.goal_label(),
        app.chat.clear_next.then(|| "clear next".to_string()),
        app.daybreak_label(),
        sandbox,
        Some(model),
        subagent,
        subagent_limit,
        thinking,
    ]
        .into_iter()
        .flatten()
        .collect::<Vec<String>>()
        .join(" · ");

    let rw = width(&right);
    let usage_index = parts.len();
    if !app.server.gens.is_empty() {
        parts.push(Span::styled(format!("{} running", app.server.gens.len()), dim));
    }
    let reserved = parts.iter().map(|part| width(&part.content) + 1).sum::<usize>() + rw + 2;
    if let Some(usage) = usage_span(app, w.saturating_sub(reserved)) {
        parts.insert(usage_index, usage);
    }
    let mut left: Vec<Span<'static>> = vec![];
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            left.push(Span::styled(" ", dim));
        }
        left.push(part);
    }

    let lw: usize = left.iter().map(|s| width(&s.content)).sum();
    if lw + 2 + rw <= w {
        left.push(Span::raw(" ".repeat(w - lw - rw)));
        left.push(Span::styled(right, dim));
        return Line::from(left);
    }
    let avail = w.saturating_sub(lw + 2);
    if avail > 0 {
        let right = truncate(&right, avail);
        let pad = w.saturating_sub(lw + width(&right));
        left.push(Span::raw(" ".repeat(pad)));
        left.push(Span::styled(right, dim));
        return Line::from(left);
    }
    Line::from(truncate_spans(left, w))
}
