use std::collections::HashSet;

use rai_tree::{ForkKind, one_line, NodeId, NodeKind, NodeStatus, NodeSummary, StopReason, ToolState};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthChar;

use crate::{
    app::App,
    keymap::Mode,
    text::{truncate, width},
    theme::*,
};

const BOX_W: usize = 34;
const INNER: usize = BOX_W - 4;
const GAP: usize = 3;
const EDGE_ROWS: usize = 3;
const MAX_NODES: usize = 2000;
const MAX_TOOLS: usize = 4;
const WINDOW: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GraphSel {
    Root,
    Node(NodeId),
    Subagents(NodeId),
}

#[derive(Clone, PartialEq, Eq)]
enum GItem {
    Sel(GraphSel),
    More(usize, bool),
}

fn window(list: Vec<GraphSel>, focus: &HashSet<GraphSel>, newest: bool) -> Vec<GItem> {
    let n = list.len();
    let fallback = if newest { n.saturating_sub(1) } else { 0 };
    let f = list.iter().position(|c| focus.contains(c)).unwrap_or(fallback);
    let start = f.saturating_sub(WINDOW).min(n.saturating_sub(2 * WINDOW + 1));
    let end = (start + 2 * WINDOW + 1).min(n);
    let mut out = vec![];
    if start > 0 {
        out.push(GItem::More(start, true));
    }
    out.extend(list[start..end].iter().cloned().map(GItem::Sel));
    if end < n {
        out.push(GItem::More(n - end, false));
    }
    out
}

#[derive(Clone)]
pub struct Slot {
    item: GItem,
    parent: GraphSel,
    depth: usize,
    cx: usize,
}

struct GNode {
    id: GItem,
    children: Vec<usize>,
    depth: usize,
    body: Vec<Line<'static>>,
    edge: Option<String>,
    spawned: bool,
    loading: bool,
    sw: usize,
    cx: usize,
    y: usize,
}

impl GNode {
    fn height(&self) -> usize {
        self.body.len() + 2
    }
}

#[derive(Clone, Copy, Default)]
struct Cell {
    ch: char,
    style: Style,
    skip: bool,
}

struct Grid {
    w: usize,
    h: usize,
    ox: isize,
    oy: isize,
    cells: Vec<Cell>,
}

impl Grid {
    fn put(&mut self, x: usize, y: usize, ch: char, style: Style) {
        let gx = x as isize - self.ox;
        let gy = y as isize - self.oy;
        if gx < 0 || gy < 0 || gx as usize >= self.w || gy as usize >= self.h {
            return;
        }
        let i = gy as usize * self.w + gx as usize;
        self.cells[i] = Cell {
            ch,
            style,
            skip: false,
        };
    }

    fn text(&mut self, x: usize, y: usize, spans: &[Span], max: usize) {
        let mut col = 0;
        for span in spans {
            for c in span.content.chars() {
                let cw = c.width().unwrap_or(0);
                if cw == 0 {
                    continue;
                }
                if col + cw > max {
                    return;
                }
                self.put(x + col, y, c, span.style);
                if cw == 2 {
                    let gx = (x + col + 1) as isize - self.ox;
                    let gy = y as isize - self.oy;
                    if gx >= 0 && gy >= 0 && (gx as usize) < self.w && (gy as usize) < self.h {
                        self.cells[gy as usize * self.w + gx as usize].skip = true;
                    }
                }
                col += cw;
            }
        }
    }

    fn lines(self) -> Vec<Line<'static>> {
        (0..self.h)
            .map(|y| {
                let mut spans: Vec<Span<'static>> = vec![];
                let mut text = String::new();
                let mut style = Style::default();
                for x in 0..self.w {
                    let cell = self.cells[y * self.w + x];
                    if cell.skip {
                        continue;
                    }
                    if cell.style != style && !text.is_empty() {
                        spans.push(Span::styled(std::mem::take(&mut text), style));
                    }
                    style = cell.style;
                    text.push(if cell.ch == '\0' { ' ' } else { cell.ch });
                }
                if !text.is_empty() {
                    spans.push(Span::styled(text, style));
                }
                Line::from(spans)
            })
            .collect()
    }
}

fn status_span(status: NodeStatus, stop: Option<StopReason>, kind: NodeKind) -> Span<'static> {
    match status {
        NodeStatus::Streaming | NodeStatus::RunningTools => Span::styled("● ", fg(WARNING)),
        NodeStatus::Error => Span::styled("✗ ", fg(ERROR)),
        NodeStatus::Aborted => Span::styled("◌ ", fg(WARNING)),
        NodeStatus::Complete if kind == NodeKind::User => Span::styled("› ", fg(ACCENT)),
        NodeStatus::Complete if stop == Some(StopReason::Length) => Span::styled("… ", fg(WARNING)),
        NodeStatus::Complete => Span::styled("✓ ", fg(SUCCESS)),
    }
}

fn tool_state_span(state: ToolState) -> Span<'static> {
    match state {
        ToolState::Ok => Span::styled("✓ ", fg(SUCCESS)),
        ToolState::Error => Span::styled("✗ ", fg(ERROR)),
        ToolState::Pending => Span::styled("● ", fg(WARNING)),
    }
}

fn tool_mark(state: ToolState) -> Span<'static> {
    match state {
        ToolState::Ok => Span::styled(" ✓", fg(SUCCESS)),
        ToolState::Error => Span::styled(" ✗", fg(ERROR)),
        ToolState::Pending => Span::styled(" …", fg(WARNING)),
    }
}

fn spawned(s: &NodeSummary) -> bool {
    s.parent_id.is_none() && s.spawned_by.is_some()
}

fn context_cleared() -> Line<'static> {
    Line::from(vec![
        Span::styled("⟲ ", fg(ACCENT)),
        Span::styled("subagent · context cleared", fg(MUTED)),
    ])
}

fn label_rows(mark: Span<'static>, label: &str, style: Style, rows: usize) -> Vec<Line<'static>> {
    let avail = INNER.saturating_sub(width(&mark.content));
    let wrapped = crate::text::wrap(label.lines().next().unwrap_or(""), avail);
    let mut out = vec![];
    for (i, row) in wrapped.iter().take(rows).enumerate() {
        let last = i + 1 == rows && wrapped.len() > rows;
        let text = if last { truncate(&format!("{row} …"), avail) } else { row.clone() };
        let lead = if i == 0 {
            mark.clone()
        } else {
            Span::raw(" ".repeat(width(&mark.content)))
        };
        out.push(Line::from(vec![lead, Span::styled(text, style)]));
    }
    if out.is_empty() {
        out.push(Line::from(vec![mark, Span::styled("(no text)", fg(MUTED))]));
    }
    out
}

impl App {
    fn compact_body(&mut self, s: &NodeSummary, marker: bool) -> Vec<Line<'static>> {
        let exchange = self.exchange(&s.id);
        let running = self.gens.values().any(|g| g.root_user_id == s.id);
        let last = exchange
            .as_ref()
            .and_then(|e| e.chain.last())
            .and_then(|id| self.cache.nodes.get(id))
            .cloned();
        let mark = match &last {
            _ if running => status_span(NodeStatus::Streaming, None, NodeKind::Turn),
            Some(l) if l.kind == NodeKind::Turn => status_span(l.status, l.stop_reason, l.kind),
            Some(l) if l.status != NodeStatus::Complete => {
                status_span(l.status, l.stop_reason, l.kind)
            }
            Some(l) if !l.tools.is_empty() => tool_state_span(l.tools[0].state),
            _ => Span::styled("· ", fg(DIM)),
        };
        let mut body = label_rows(mark, &s.label, fg(TEXT), 2);
        let mut info = vec![];
        if let Some(ex) = &exchange {
            let turns = ex.chain.len().saturating_sub(1);
            let tools: usize = ex
                .chain
                .iter()
                .filter_map(|id| self.cache.nodes.get(id))
                .map(|n| n.tools.len())
                .sum();
            if turns > 0 {
                info.push(format!("{turns} turn{}", if turns == 1 { "" } else { "s" }));
            }
            if tools > 0 {
                info.push(format!("{tools} tool{}", if tools == 1 { "" } else { "s" }));
            }
        }
        let mut spans = vec![Span::styled(info.join(" · "), fg(MUTED))];
        if marker {
            spans.push(Span::styled(" ◆", fg(WARNING)));
        }
        body.push(Line::from(spans));
        body
    }

    fn detailed_body(&self, s: &NodeSummary, marker: bool) -> Vec<Line<'static>> {
        let mark = status_span(s.status, s.stop_reason, s.kind);
        let mut body = label_rows(mark, &s.label, fg(TEXT), 2);
        for tool in s.tools.iter().take(MAX_TOOLS) {
            body.push(Line::from(vec![
                Span::styled(truncate(&tool.label, INNER - 2), fg(TOOL_OUTPUT)),
                tool_mark(tool.state),
            ]));
        }
        if s.tools.len() > MAX_TOOLS {
            body.push(Line::from(Span::styled(
                format!("+{} more", s.tools.len() - MAX_TOOLS),
                fg(MUTED),
            )));
        }
        if let Some(error) = &s.error {
            body.push(Line::from(Span::styled(truncate(error, INNER), fg(ERROR))));
        }
        if marker {
            body.push(Line::from(Span::styled("◆", fg(WARNING))));
        }
        body
    }

    fn edge_label(&self, s: &NodeSummary, parent: &NodeId) -> Option<String> {
        let spawn = s.spawned_by.as_ref().filter(|_| spawned(s));
        if self.detailed || (spawn.is_none() && s.fork_kind != Some(ForkKind::Interior)) {
            return None;
        }
        let pex = self.cache.exchanges.get(parent)?;
        let fork_point = s.parent_id.as_ref().or(spawn.map(|sp| &sp.turn_id))?;
        let pos = pex.chain.iter().position(|id| id == fork_point)?;
        if spawn.is_some() {
            return Some(format!("from turn {pos}"));
        }
        if pos == 0 {
            return Some("after prompt".to_string());
        }
        let tool = self
            .cache
            .nodes
            .get(fork_point)
            .and_then(|n| n.tools.last())
            .map(|t| format!(" ({})", one_line(&t.label, 60)))
            .unwrap_or_default();
        Some(format!("after turn {pos}{tool}"))
    }

    fn root_body(&mut self, running: bool) -> Vec<Line<'static>> {
        let mark = if running {
            Span::styled("● ", fg(WARNING))
        } else {
            Span::styled("◇ ", fg(ACCENT))
        };
        let name = if self.workspace.is_empty() { "workspace".to_string() } else { self.workspace.clone() };
        let info = match self.cache.children.get(&None).map(Vec::len) {
            None => "loading…".to_string(),
            Some(n) => format!("{n} conversation{}", if n == 1 { "" } else { "s" }),
        };
        vec![
            Line::from(vec![mark, Span::styled(truncate(&name, INNER - 2), bold(TEXT))]),
            Line::from(Span::styled(info, fg(MUTED))),
        ]
    }

    fn group_body(&mut self, owner: &NodeId) -> Vec<Line<'static>> {
        let ids = self.graph_subagents(owner).unwrap_or_default();
        let (mut running, mut done, mut failed) = (0, 0, 0);
        for id in &ids {
            let last = self
                .exchange(id)
                .and_then(|e| e.chain.last().cloned())
                .and_then(|l| self.cache.nodes.get(&l).cloned());
            match last {
                None => {}
                Some(l) if l.status.is_running() => running += 1,
                Some(l) if matches!(l.status, NodeStatus::Error | NodeStatus::Aborted) => failed += 1,
                Some(l) if l.kind == NodeKind::Turn => done += 1,
                Some(_) => running += 1,
            }
        }
        let n = ids.len();
        let mut counts = vec![];
        for (count, mark, color) in [(running, "●", WARNING), (done, "✓", SUCCESS), (failed, "✗", ERROR)] {
            if count > 0 {
                if !counts.is_empty() {
                    counts.push(Span::raw("  "));
                }
                counts.push(Span::styled(format!("{mark} {count}"), fg(color)));
            }
        }
        vec![
            Line::from(vec![
                Span::styled("⟲ ", fg(ACCENT)),
                Span::styled(format!("{n} subagent{}", if n == 1 { "" } else { "s" }), fg(TEXT)),
            ]),
            Line::from(counts),
        ]
    }

    fn graph_path(&mut self, sel: &GraphSel) -> HashSet<GraphSel> {
        let mut set = HashSet::from([sel.clone()]);
        if let GraphSel::Node(id) | GraphSel::Subagents(id) = sel {
            set.extend(self.ancestors(id).unwrap_or_default().into_iter().map(GraphSel::Node));
        }
        let mut cur = sel.clone();
        while let Some(parent) = self.tree_parent(&cur) {
            set.insert(parent.clone());
            cur = parent;
        }
        set
    }

    fn collapsed_body(&self, s: &NodeSummary, running: bool) -> Vec<Line<'static>> {
        let mark = if running {
            status_span(NodeStatus::Streaming, None, NodeKind::Turn)
        } else {
            Span::styled("· ", fg(DIM))
        };
        label_rows(mark, &s.label, fg(TEXT), 2)
    }

    fn build(&mut self, focus: &HashSet<GraphSel>, markers: &HashSet<NodeId>) -> Vec<GNode> {
        let mut nodes: Vec<GNode> = vec![];
        let mut stack = vec![(GItem::Sel(GraphSel::Root), None::<usize>, 0usize)];
        while let Some((item, parent, depth)) = stack.pop() {
            if nodes.len() >= MAX_NODES {
                break;
            }
            let (body, edge, children, spawned) = match &item {
                GItem::Sel(GraphSel::Root) => {
                    let running = !self.gens.is_empty();
                    let children = self.tree_children(&GraphSel::Root).map(|c| window(c, focus, true));
                    (self.root_body(running), None, children, false)
                }
                GItem::Sel(sel @ GraphSel::Subagents(owner)) => {
                    let children = match focus.contains(sel) {
                        true => self.tree_children(sel).map(|c| window(c, focus, false)),
                        false => Some(vec![]),
                    };
                    (self.group_body(owner), None, children, true)
                }
                GItem::More(n, left) => {
                    let text = if *left { format!("‹ {n} more") } else { format!("{n} more ›") };
                    (vec![Line::from(Span::styled(text, fg(MUTED)))], None, Some(vec![]), false)
                }
                GItem::Sel(sel @ GraphSel::Node(id)) => {
                    let summary = self.cache.nodes.get(id).cloned();
                    let running = markers.contains(id);
                    let collapsed = depth == 1 && !focus.contains(sel);
                    let marker = running && !summary.as_ref().is_some_and(|s| s.status.is_running());
                    let mut body = match &summary {
                        None => vec![Line::from(Span::styled("…", fg(MUTED)))],
                        Some(s) if collapsed => self.collapsed_body(s, running),
                        Some(s) if self.detailed => self.detailed_body(s, marker),
                        Some(s) => self.compact_body(s, marker),
                    };
                    let is_spawned = summary.as_ref().is_some_and(spawned);
                    if is_spawned {
                        body.insert(0, context_cleared());
                    }
                    let edge = match (&summary, parent.map(|p| nodes[p].id.clone())) {
                        (Some(s), Some(GItem::Sel(GraphSel::Node(pid) | GraphSel::Subagents(pid)))) => {
                            self.edge_label(s, &pid)
                        }
                        _ => None,
                    };
                    let children = if collapsed {
                        Some(vec![])
                    } else {
                        self.tree_children(sel).map(|c| window(c, focus, false))
                    };
                    (body, edge, children, is_spawned)
                }
            };
            let idx = nodes.len();
            nodes.push(GNode {
                id: item,
                children: vec![],
                depth,
                body,
                edge,
                spawned,
                loading: children.is_none(),
                sw: 0,
                cx: 0,
                y: 0,
            });
            if let Some(p) = parent {
                nodes[p].children.push(idx);
            }
            for child in children.unwrap_or_default().into_iter().rev() {
                stack.push((child, Some(idx), depth + 1));
            }
        }
        for n in &mut nodes {
            n.children.sort();
        }
        nodes
    }

    pub fn graph_lines(&mut self, w: usize, h: usize) -> (Vec<Line<'static>>, Option<(usize, usize)>) {
        let canvas_h = h.saturating_sub(1);
        let sel = self.tree_sel.clone();
        let mut out = self.graph_canvas(&sel, w, canvas_h);
        out.truncate(canvas_h);
        out.resize(canvas_h, Line::default());

        let mode = if self.detailed { "detailed" } else { "compact" };
        let (bar, cursor) = if self.mode == Mode::Search {
            let text = format!("/{}", self.search_input);
            let col = width(&text).min(w.saturating_sub(1));
            (Line::from(Span::styled(text, fg(TEXT))), Some((canvas_h, col)))
        } else {
            let mut spans = vec![Span::styled(format!(" {mode} "), bold(ACCENT))];
            match &self.graph_msg {
                Some((msg, error)) => spans.push(Span::styled(
                    msg.clone(),
                    fg(if *error { ERROR } else { MUTED }),
                )),
                None => spans.push(Span::styled(
                    "hjkl move · enter open · / search · ctrl+n/p running · ctrl+o detail · q close",
                    fg(DIM),
                )),
            }
            (Line::from(spans), None)
        };
        out.push(bar);
        (out, cursor)
    }

    fn graph_canvas(&mut self, sel: &GraphSel, w: usize, h: usize) -> Vec<Line<'static>> {
        let anchor = match sel {
            GraphSel::Root => self.cursor_tree_item().map(GraphSel::Node),
            sel => Some(sel.clone()),
        };
        let focus = anchor.map(|a| self.graph_path(&a)).unwrap_or_default();
        let sel = &GItem::Sel(sel.clone());

        let markers = self.active_markers();
        let path = match self.cursor.clone() {
            Some(c) => self.graph_path(&GraphSel::Node(c)),
            None => HashSet::new(),
        };

        let mut nodes = self.build(&focus, &markers);
        if nodes.is_empty() {
            return vec![];
        }

        for i in (0..nodes.len()).rev() {
            let kids: usize = nodes[i].children.iter().map(|&c| nodes[c].sw).sum::<usize>()
                + GAP * nodes[i].children.len().saturating_sub(1);
            nodes[i].sw = kids.max(BOX_W);
        }

        let mut levels: Vec<usize> = vec![];
        for n in &nodes {
            if levels.len() <= n.depth {
                levels.resize(n.depth + 1, 0);
            }
            levels[n.depth] = levels[n.depth].max(n.height());
        }
        let mut level_y = vec![0usize; levels.len()];
        for d in 1..levels.len() {
            level_y[d] = level_y[d - 1] + levels[d - 1] + EDGE_ROWS;
        }

        let mut stack = vec![(0usize, 0usize)];
        while let Some((i, left)) = stack.pop() {
            nodes[i].y = level_y[nodes[i].depth];
            let children = nodes[i].children.clone();
            if children.is_empty() {
                nodes[i].cx = left + nodes[i].sw / 2;
                continue;
            }
            let total: usize =
                children.iter().map(|&c| nodes[c].sw).sum::<usize>() + GAP * (children.len() - 1);
            let mut x = left + (nodes[i].sw - total) / 2;
            for &c in &children {
                stack.push((c, x));
                x += nodes[c].sw + GAP;
            }
        }
        for i in (0..nodes.len()).rev() {
            let children = &nodes[i].children;
            if let (Some(&first), Some(&last)) = (children.first(), children.last()) {
                nodes[i].cx = (nodes[first].cx + nodes[last].cx) / 2;
            }
        }

        let mut parents = vec![None; nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            for &c in &n.children {
                parents[c] = Some(i);
            }
        }
        self.graph_layout = nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.id != GItem::Sel(GraphSel::Root))
            .map(|(i, n)| Slot {
                item: n.id.clone(),
                parent: parents[i]
                    .and_then(|p| match &nodes[p].id {
                        GItem::Sel(s) => Some(s.clone()),
                        GItem::More(..) => None,
                    })
                    .unwrap_or(GraphSel::Root),
                depth: n.depth,
                cx: n.cx,
            })
            .collect();

        let selected = nodes.iter().position(|n| &n.id == sel);
        let (ox, oy) = match selected {
            Some(s) => (
                nodes[s].cx as isize - (w / 2) as isize,
                (nodes[s].y + nodes[s].height() / 2) as isize - (h / 2) as isize,
            ),
            None => self.graph_off,
        };
        self.graph_off = (ox, oy);

        let mut grid = Grid {
            w,
            h,
            ox,
            oy,
            cells: vec![Cell::default(); w * h],
        };

        let edge = fg(BORDER);
        for n in &nodes {
            if n.children.is_empty() {
                if n.loading {
                    grid.put(n.cx, n.y + n.height(), '┆', fg(DIM));
                }
                continue;
            }
            let bus = level_y[n.depth + 1] - 2;
            for y in n.y + n.height()..bus {
                grid.put(n.cx, y, '│', edge);
            }
            let xs: Vec<usize> = n.children.iter().map(|&c| nodes[c].cx).collect();
            let min = xs.iter().copied().min().unwrap().min(n.cx);
            let max = xs.iter().copied().max().unwrap().max(n.cx);
            for x in min..=max {
                let up = x == n.cx;
                let down = xs.contains(&x);
                let left = x > min;
                let right = x < max;
                let ch = match (up, down, left, right) {
                    (true, true, true, true) => '┼',
                    (true, false, true, true) => '┴',
                    (false, true, true, true) => '┬',
                    (true, true, false, true) => '├',
                    (true, true, true, false) => '┤',
                    (false, true, false, true) => '┌',
                    (false, true, true, false) => '┐',
                    (true, false, false, true) => '└',
                    (true, false, true, false) => '┘',
                    (true, true, false, false) => '│',
                    _ => '─',
                };
                grid.put(x, bus, ch, edge);
            }
            for &c in &n.children {
                let child = &nodes[c];
                grid.put(child.cx, bus + 1, if child.spawned { '┆' } else { '│' }, edge);
                if let Some(label) = &child.edge {
                    let max = (child.sw / 2).saturating_sub(1);
                    grid.text(child.cx + 2, bus + 1, &[Span::styled(truncate(label, max), fg(MUTED))], max);
                }
            }
        }

        for n in &nodes {
            let left = n.cx - BOX_W / 2;
            let is_sel = &n.id == sel;
            let style = if is_sel {
                bold(ACCENT)
            } else if match &n.id {
                GItem::Sel(GraphSel::Root) => self.cursor.is_some(),
                GItem::Sel(s) => path.contains(s),
                GItem::More(..) => false,
            } {
                fg(BORDER_ACCENT)
            } else {
                fg(BORDER)
            };
            let bottom = n.y + n.height() - 1;
            grid.put(left, n.y, '┌', style);
            grid.put(left + BOX_W - 1, n.y, '┐', style);
            grid.put(left, bottom, '└', style);
            grid.put(left + BOX_W - 1, bottom, '┘', style);
            for x in left + 1..left + BOX_W - 1 {
                grid.put(x, n.y, '─', style);
                grid.put(x, bottom, '─', style);
            }
            for (r, line) in n.body.iter().enumerate() {
                let y = n.y + 1 + r;
                grid.put(left, y, '│', style);
                grid.put(left + BOX_W - 1, y, '│', style);
                for x in left + 1..left + BOX_W - 1 {
                    grid.put(x, y, ' ', Style::default());
                }
                let spans: Vec<Span> = if is_sel {
                    line.spans
                        .iter()
                        .map(|s| Span::styled(s.content.clone(), s.style.add_modifier(Modifier::BOLD)))
                        .collect()
                } else {
                    line.spans.clone()
                };
                grid.text(left + 2, y, &spans, INNER);
            }
        }

        grid.lines()
    }

    pub fn graph_child(&mut self) {
        let sel = self.tree_sel.clone();
        let Some(children) = self.tree_children(&sel) else {
            return;
        };
        let path = match self.cursor.clone() {
            Some(c) => self.graph_path(&GraphSel::Node(c)),
            None => HashSet::new(),
        };
        let remembered = self.graph_memory.get(&sel).filter(|m| children.contains(m)).cloned();
        let on_path = children.iter().find(|c| path.contains(*c)).cloned();
        let below = self.slot(&sel).and_then(|cur| {
            self.graph_layout
                .iter()
                .filter(|c| c.parent == sel)
                .filter_map(|c| match &c.item {
                    GItem::Sel(s) if children.contains(s) => Some((s, c.cx)),
                    _ => None,
                })
                .min_by_key(|(_, cx)| cx.abs_diff(cur.cx))
                .map(|(s, _)| s.clone())
        });
        let fallback = if sel == GraphSel::Root { children.last() } else { children.first() }.cloned();
        if let Some(next) = remembered.or(on_path).or(below).or(fallback) {
            self.tree_sel = next;
        }
    }

    pub fn graph_bottom(&mut self) {
        if let Some(c) = self.cursor.clone()
            && self.ancestors(&c).is_none()
        {
            return;
        }
        loop {
            let sel = self.tree_sel.clone();
            let Some(children) = self.tree_children(&sel) else {
                return;
            };
            self.graph_child();
            if children.is_empty() || self.tree_sel == sel {
                self.graph_descend = false;
                return;
            }
        }
    }

    fn slot(&self, sel: &GraphSel) -> Option<Slot> {
        self.graph_layout
            .iter()
            .find(|s| matches!(&s.item, GItem::Sel(x) if x == sel))
            .cloned()
    }

    pub fn move_spatial(&mut self, delta: isize) {
        let sel = self.tree_sel.clone();
        if sel == GraphSel::Root {
            return;
        }
        let Some(cur) = self.slot(&sel) else {
            self.move_sibling(delta);
            return;
        };
        let mut lineage = HashSet::new();
        let mut up = Some(cur.parent.clone());
        while let Some(p) = up {
            up = self.slot(&p).map(|s| s.parent);
            lineage.insert(p);
        }
        let target = (1..=cur.depth).rev().find_map(|d| {
            self.graph_layout
                .iter()
                .filter(|s| s.depth == d)
                .filter(|s| if delta > 0 { s.cx > cur.cx } else { s.cx < cur.cx })
                .filter(|s| !matches!(&s.item, GItem::Sel(x) if lineage.contains(x)))
                .min_by_key(|s| s.cx.abs_diff(cur.cx))
                .cloned()
        });
        let Some(target) = target else {
            return;
        };
        match &target.item {
            GItem::Sel(s) => self.tree_sel = s.clone(),
            GItem::More(_, left) => self.reveal(&target, *left),
        }
    }

    fn reveal(&mut self, more: &Slot, left: bool) {
        let mut visible: Vec<(GraphSel, usize)> = self
            .graph_layout
            .iter()
            .filter(|s| s.depth == more.depth && s.parent == more.parent)
            .filter_map(|s| match &s.item {
                GItem::Sel(x) => Some((x.clone(), s.cx)),
                GItem::More(..) => None,
            })
            .collect();
        visible.sort_by_key(|(_, cx)| *cx);
        let edge = if left { visible.first() } else { visible.last() };
        let Some((edge, _)) = edge.cloned() else {
            return;
        };
        let Some(children) = self.tree_children(&more.parent) else {
            return;
        };
        let Some(pos) = children.iter().position(|c| *c == edge) else {
            return;
        };
        let next = if left { pos.checked_sub(1) } else { Some(pos + 1) };
        if let Some(next) = next.and_then(|i| children.get(i)) {
            self.tree_sel = next.clone();
        }
    }
}
