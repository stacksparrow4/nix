use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use rai_client::{CancellationToken, Connection, Incoming, Runner, Submitted};
use rai_protocol::{Event, Hello, Request, Response};
use rai_tree::{Generation, GenerationState, Node, NodeId, NodeKind, NodeSummary};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    conversation::Conversation,
    editor::Editor,
    editor::ViMode,
    keymap::{Action, Key, Keymap, Mode, Resolved},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CacheKey {
    Children(Option<NodeId>),
    Exchange(NodeId),
    Ancestors(NodeId),
}

enum Pending {
    Cache(CacheKey, u64),
    Path(NodeId),
    Search,
    EditResend,
}

pub enum Local {
    Submitted {
        text: String,
        result: Result<Submitted, String>,
    },
}

#[derive(Clone, Default)]
pub struct Exchange {
    pub chain: Vec<NodeId>,
    pub forks: Vec<NodeId>,
}

#[derive(Default)]
pub struct Cache {
    pub nodes: HashMap<NodeId, NodeSummary>,
    pub children: HashMap<Option<NodeId>, Vec<NodeId>>,
    pub exchanges: HashMap<NodeId, Exchange>,
    pub ancestors: HashMap<NodeId, Vec<NodeId>>,
    inflight: HashSet<CacheKey>,
    epochs: HashMap<CacheKey, u64>,
}

impl Cache {
    fn invalidate(&mut self, key: CacheKey) {
        match &key {
            CacheKey::Children(p) => {
                self.children.remove(p);
            }
            CacheKey::Exchange(id) => {
                self.exchanges.remove(id);
            }
            CacheKey::Ancestors(id) => {
                self.ancestors.remove(id);
            }
        }
        self.inflight.remove(&key);
        *self.epochs.entry(key).or_default() += 1;
    }

    fn invalidate_all_exchanges(&mut self) {
        let keys: Vec<NodeId> = self.exchanges.keys().cloned().collect();
        for id in keys {
            self.invalidate(CacheKey::Exchange(id));
        }
        let inflight: Vec<CacheKey> = self
            .inflight
            .iter()
            .filter(|k| matches!(k, CacheKey::Exchange(_)))
            .cloned()
            .collect();
        for key in inflight {
            self.invalidate(key);
        }
    }

    fn clear(&mut self) {
        self.nodes.clear();
        self.children.clear();
        self.exchanges.clear();
        self.ancestors.clear();
        self.inflight.clear();
        for epoch in self.epochs.values_mut() {
            *epoch += 1;
        }
    }

    fn put(&mut self, s: NodeSummary) {
        self.nodes.insert(s.id.clone(), s);
    }
}

pub struct App {
    conn: Arc<Connection>,
    runner: Runner,
    local: UnboundedSender<Local>,
    pending: HashMap<u64, Pending>,
    own: HashMap<String, CancellationToken>,
    pub keymap: Keymap,
    pub mode: Mode,
    pub detailed: bool,
    pub cursor: Option<NodeId>,
    pub follow: bool,
    pub conv: Conversation,
    pub editor: Editor,
    pub tree_sel: Option<NodeId>,
    pub search_input: String,
    pub hits: Vec<NodeSummary>,
    pub hit_idx: usize,
    pub cache: Cache,
    pub gens: HashMap<String, Generation>,
    finished_leaf: HashMap<String, NodeId>,
    pub workspace: String,
    pub model: String,
    pub label: String,
    pub message: Option<(String, bool)>,
    pub quit: bool,
    pub yank: Option<String>,
    pub conv_height: usize,
}

impl App {
    pub fn new(
        conn: Arc<Connection>,
        runner: Runner,
        local: UnboundedSender<Local>,
        label: String,
    ) -> App {
        App {
            conn,
            runner,
            local,
            pending: HashMap::new(),
            own: HashMap::new(),
            keymap: Keymap::new(),
            mode: Mode::Insert,
            detailed: false,
            cursor: None,
            follow: false,
            conv: Conversation::default(),
            editor: Editor::default(),
            tree_sel: None,
            search_input: String::new(),
            hits: vec![],
            hit_idx: 0,
            cache: Cache::default(),
            gens: HashMap::new(),
            finished_leaf: HashMap::new(),
            workspace: String::new(),
            model: String::new(),
            label,
            message: None,
            quit: false,
            yank: None,
            conv_height: 10,
        }
    }

    fn send(&mut self, request: Request, pending: Pending) {
        let id = self.conn.send(request);
        self.pending.insert(id, pending);
    }

    fn info(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), false));
    }

    fn error(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), true));
    }

    fn request(&mut self, key: CacheKey) {
        if self.cache.inflight.contains(&key) {
            return;
        }
        self.cache.inflight.insert(key.clone());
        let epoch = *self.cache.epochs.entry(key.clone()).or_default();
        let request = match &key {
            CacheKey::Children(parent) => Request::Children {
                parent: parent.clone(),
            },
            CacheKey::Exchange(id) => Request::Exchange {
                user_id: id.clone(),
            },
            CacheKey::Ancestors(id) => Request::PathSummaries { node: id.clone() },
        };
        self.send(request, Pending::Cache(key, epoch));
    }

    pub fn children_of(&mut self, parent: Option<&NodeId>) -> Option<Vec<NodeId>> {
        let key = parent.cloned();
        match self.cache.children.get(&key) {
            Some(c) => Some(c.clone()),
            None => {
                self.request(CacheKey::Children(key));
                None
            }
        }
    }

    pub fn exchange(&mut self, id: &NodeId) -> Option<Exchange> {
        match self.cache.exchanges.get(id) {
            Some(e) => Some(e.clone()),
            None => {
                self.request(CacheKey::Exchange(id.clone()));
                None
            }
        }
    }

    pub fn ancestors(&mut self, id: &NodeId) -> Option<Vec<NodeId>> {
        match self.cache.ancestors.get(id) {
            Some(a) => Some(a.clone()),
            None => {
                self.request(CacheKey::Ancestors(id.clone()));
                None
            }
        }
    }

    pub fn tree_parent(&mut self, id: &NodeId) -> Option<Option<NodeId>> {
        let Some(s) = self.cache.nodes.get(id) else {
            self.ancestors(id);
            return None;
        };
        let Some(parent) = s.parent_id.clone() else {
            return Some(None);
        };
        if self.detailed {
            return Some(Some(parent));
        }
        match self.cache.nodes.get(&parent) {
            Some(p) => Some(Some(p.exchange_root_id.clone())),
            None => {
                self.ancestors(id);
                None
            }
        }
    }

    pub fn tree_children(&mut self, item: Option<&NodeId>) -> Option<Vec<NodeId>> {
        match item {
            None => self.children_of(None),
            Some(id) if self.detailed => self.children_of(Some(id)),
            Some(id) => self.exchange(id).map(|e| e.forks),
        }
    }

    fn tree_siblings(&mut self, id: &NodeId) -> Option<Vec<NodeId>> {
        let parent = self.tree_parent(id)?;
        self.tree_children(parent.as_ref())
    }

    pub fn active_generation(&self) -> Option<&Generation> {
        self.gens.values().next()
    }

    pub fn active_markers(&mut self) -> HashSet<NodeId> {
        let roots: Vec<NodeId> = self.gens.values().map(|g| g.root_user_id.clone()).collect();
        let mut set = HashSet::new();
        for root in roots {
            if let Some(anc) = self.ancestors(&root) {
                set.extend(anc);
            }
        }
        set
    }

    fn load_path(&mut self) {
        self.conv.jump_bottom = true;
        match self.cursor.clone() {
            None => self.conv.set(None, vec![]),
            Some(id) => {
                self.conv.loading_for(Some(id.clone()));
                self.send(Request::Path { node: id.clone() }, Pending::Path(id));
            }
        }
    }

    fn set_cursor(&mut self, cursor: Option<NodeId>, follow: bool) {
        self.follow = follow;
        if self.cursor != cursor || !self.conv.is_loaded_for(&cursor) {
            self.cursor = cursor;
            self.load_path();
        }
    }

    pub fn on_hello(&mut self, hello: Hello) {
        self.workspace = hello.workspace;
        self.model = hello.model.model;
        self.gens = hello
            .generations
            .into_iter()
            .map(|g| (g.id.clone(), g))
            .collect();
        self.children_of(None);
        self.load_path();
    }

    pub fn on_incoming(&mut self, msg: Incoming) -> Option<String> {
        match msg {
            Incoming::Response { id, result } => {
                if let Some(pending) = self.pending.remove(&id) {
                    self.on_response(pending, result);
                }
            }
            Incoming::Event(event) => self.on_event(event),
            Incoming::Error(e) => return Some(e),
        }
        None
    }

    pub fn on_local(&mut self, msg: Local) {
        match msg {
            Local::Submitted {
                result: Ok(submitted),
                ..
            } => self.on_submitted(submitted),
            Local::Submitted {
                text,
                result: Err(e),
            } => {
                if self.editor.is_empty() {
                    self.editor.set(&text);
                }
                self.error(e);
            }
        }
    }

    fn on_submitted(&mut self, submitted: Submitted) {
        let Submitted {
            user,
            generation,
            cancel,
        } = submitted;
        if !self.finished_leaf.contains_key(&generation.id) {
            self.own.insert(generation.id.clone(), cancel);
        }
        self.cache.put(user.summary());
        let leaf = self
            .gens
            .get(&generation.id)
            .map(|g| g.leaf_node_id.clone())
            .or_else(|| self.finished_leaf.get(&generation.id).cloned())
            .unwrap_or_else(|| user.id.clone());
        self.follow = true;
        if leaf == user.id && self.conv.is_loaded_for(&user.parent_id) {
            let mut nodes = self.conv.nodes.clone();
            nodes.push(user.clone());
            self.cursor = Some(user.id.clone());
            self.conv.set(Some(user.id), nodes);
            self.conv.jump_bottom = true;
        } else {
            self.cursor = Some(leaf);
            self.load_path();
        }
    }

    fn on_response(&mut self, pending: Pending, result: Result<Response, String>) {
        match (pending, result) {
            (Pending::Cache(key, epoch), result) => {
                if self.cache.epochs.get(&key).copied().unwrap_or(0) != epoch {
                    return;
                }
                self.cache.inflight.remove(&key);
                match (key, result) {
                    (CacheKey::Children(parent), Ok(Response::Summaries(list))) => {
                        let ids = list.iter().map(|s| s.id.clone()).collect();
                        for s in list {
                            self.cache.put(s);
                        }
                        self.cache.children.insert(parent, ids);
                    }
                    (CacheKey::Exchange(id), Ok(Response::Exchange(view))) => {
                        let ex = Exchange {
                            chain: view.chain.iter().map(|s| s.id.clone()).collect(),
                            forks: view.forks.iter().map(|s| s.id.clone()).collect(),
                        };
                        for s in view.chain.into_iter().chain(view.forks) {
                            self.cache.put(s);
                        }
                        self.cache.exchanges.insert(id, ex);
                    }
                    (CacheKey::Ancestors(id), Ok(Response::Summaries(list))) => {
                        let ids = list.iter().map(|s| s.id.clone()).collect();
                        for s in list {
                            self.cache.put(s);
                        }
                        self.cache.ancestors.insert(id, ids);
                    }
                    (key, result) => {
                        if let Err(e) = result {
                            self.error(e);
                        }
                        match key {
                            CacheKey::Children(p) => {
                                self.cache.children.insert(p, vec![]);
                            }
                            CacheKey::Exchange(id) => {
                                self.cache.exchanges.insert(id, Exchange::default());
                            }
                            CacheKey::Ancestors(id) => {
                                self.cache.ancestors.insert(id, vec![]);
                            }
                        }
                    }
                }
            }
            (Pending::Path(id), Ok(Response::Path(nodes))) => {
                for n in &nodes {
                    self.cache.put(n.summary());
                }
                if self.cursor.as_ref() == Some(&id) {
                    self.conv.set(Some(id), nodes);
                }
            }
            (Pending::Search, Ok(Response::Summaries(hits))) => {
                for s in &hits {
                    self.cache.put(s.clone());
                }
                self.hits = hits;
                self.hit_idx = 0;
                if self.hits.is_empty() {
                    self.info("No matches");
                } else {
                    self.jump_to_hit();
                }
            }
            (Pending::EditResend, Ok(Response::Node(Some(node)))) => {
                if let Some(text) = node.user_text() {
                    self.editor.set(text);
                }
            }
            (_, Err(e)) => self.error(e),
            _ => {}
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::NodeCreated(node) => self.on_created(node),
            Event::NodeUpdated(node) => {
                self.cache.put(node.summary());
                self.conv.update(node);
            }
            Event::GenerationStarted(g) => {
                self.gens.insert(g.id.clone(), g);
            }
            Event::GenerationFinished(g) => {
                self.gens.remove(&g.id);
                self.own.remove(&g.id);
                self.finished_leaf.insert(g.id.clone(), g.leaf_node_id.clone());
                match g.state {
                    GenerationState::Error => {
                        self.error(g.error.unwrap_or_else(|| "Generation failed".to_string()))
                    }
                    GenerationState::Aborted => self.info("Generation aborted"),
                    _ => {}
                }
            }
            Event::Resync => {
                self.cache.clear();
                self.children_of(None);
                self.load_path();
            }
        }
    }

    fn on_created(&mut self, node: Node) {
        if let Some(list) = self.cache.children.get_mut(&node.parent_id)
            && !list.contains(&node.id)
        {
            list.push(node.id.clone());
        }

        match node.kind() {
            NodeKind::Turn => {
                if let Some(ex) = self.cache.exchanges.get_mut(&node.exchange_root_id)
                    && !ex.chain.contains(&node.id)
                {
                    ex.chain.push(node.id.clone());
                }
                for g in self.gens.values_mut() {
                    if g.root_user_id == node.exchange_root_id {
                        g.leaf_node_id = node.id.clone();
                    }
                }
            }
            NodeKind::User => match &node.parent_id {
                Some(parent) => match self.cache.nodes.get(parent) {
                    Some(p) => {
                        let root = p.exchange_root_id.clone();
                        self.cache.invalidate(CacheKey::Exchange(root));
                    }
                    None => self.cache.invalidate_all_exchanges(),
                },
                None => {}
            },
        }

        self.cache.put(node.summary());

        if self.follow && node.kind() == NodeKind::Turn && node.parent_id == self.cursor {
            self.cursor = Some(node.id.clone());
            if self.conv.nodes.last().map(|n| &n.id) == node.parent_id.as_ref() {
                let mut nodes = std::mem::take(&mut self.conv.nodes);
                nodes.push(node);
                self.conv.set(self.cursor.clone(), nodes);
            } else {
                self.load_path();
            }
        }
    }

    pub fn on_key(&mut self, ev: KeyEvent) {
        if matches!(self.mode, Mode::Normal | Mode::Visual) && self.editor.has_pending() {
            self.editor.normal_key(ev);
            self.sync_mode();
            return;
        }
        let key = Key::from_event(ev);
        match self.keymap.resolve(self.mode, key) {
            Resolved::Action(action) => self.act(action),
            Resolved::Pending => {}
            Resolved::Unbound => match self.mode {
                Mode::Insert => {
                    self.editor.insert_key(ev);
                }
                Mode::Normal | Mode::Visual => {
                    self.editor.normal_key(ev);
                    self.sync_mode();
                }
                Mode::Search => match ev.code {
                    KeyCode::Char(c) => self.search_input.push(c),
                    KeyCode::Backspace => {
                        self.search_input.pop();
                    }
                    _ => {}
                },
                _ => {}
            },
        }
    }

    fn sync_mode(&mut self) {
        if matches!(self.mode, Mode::Insert | Mode::Normal | Mode::Visual) {
            self.mode = match self.editor.mode() {
                ViMode::Insert => Mode::Insert,
                ViMode::Normal => Mode::Normal,
                ViMode::Visual | ViMode::VLine => Mode::Visual,
            };
        }
    }

    fn set_mode(&mut self, mode: Mode) {
        self.keymap.reset();
        if mode == Mode::Tree && self.mode != Mode::Search {
            self.tree_sel = self.cursor_tree_item();
        }
        match mode {
            Mode::Insert if self.editor.mode() != ViMode::Insert => self.editor.enter_insert(),
            Mode::Normal => self.editor.escape(),
            _ => {}
        }
        self.mode = mode;
    }

    fn scroll_by(&mut self, delta: isize) {
        if delta < 0 {
            self.follow = false;
            self.conv.scroll = self.conv.scroll.saturating_sub(delta.unsigned_abs());
            return;
        }
        let max = self.conv.lines.len().saturating_sub(self.conv_height);
        self.conv.scroll = self.conv.scroll.saturating_add(delta as usize).min(max);
        if self.conv.scroll == max {
            self.bottom();
        }
    }

    fn cursor_tree_item(&mut self) -> Option<NodeId> {
        let cursor = self.cursor.clone()?;
        if self.detailed {
            return Some(cursor);
        }
        let root = self
            .conv
            .nodes
            .iter()
            .find(|n| n.id == cursor)
            .map(|n| n.exchange_root_id.clone())
            .or_else(|| self.cache.nodes.get(&cursor).map(|s| s.exchange_root_id.clone()));
        Some(root.unwrap_or(cursor))
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Abort => {
                if !self.own.is_empty() {
                    for cancel in self.own.values() {
                        cancel.cancel();
                    }
                    self.info("Aborting…");
                } else if self.mode == Mode::Visual {
                    self.set_mode(Mode::Normal);
                } else if matches!(self.mode, Mode::Insert | Mode::Normal) && !self.editor.is_empty() {
                    self.editor.clear();
                    self.set_mode(Mode::Insert);
                } else if self.mode == Mode::Search {
                    self.set_mode(Mode::Tree);
                } else {
                    self.quit = true;
                }
            }
            Action::ToggleDetail => {
                self.detailed = !self.detailed;
                if !self.detailed
                    && let Some(sel) = &self.tree_sel
                    && let Some(s) = self.cache.nodes.get(sel)
                {
                    self.tree_sel = Some(s.exchange_root_id.clone());
                }
                self.info(if self.detailed {
                    "Detailed view"
                } else {
                    "Compact view"
                });
            }
            Action::ToInsert => self.set_mode(Mode::Insert),
            Action::ToNormal => self.set_mode(Mode::Normal),
            Action::ToTree => self.set_mode(Mode::Tree),
            Action::Submit => {
                self.submit();
                if self.mode == Mode::Normal && self.editor.is_empty() {
                    self.set_mode(Mode::Insert);
                }
            }
            Action::NewLine => self.editor.insert("\n"),
            Action::ScrollUp => self.scroll_by(-((self.conv_height / 2).max(1) as isize)),
            Action::ScrollDown => self.scroll_by((self.conv_height / 2).max(1) as isize),
            Action::LineUp => self.scroll_by(-1),
            Action::LineDown => self.scroll_by(1),
            Action::YankMessage => {
                if let Some(text) = self.conv.last_message() {
                    self.yank = Some(text);
                    self.info("Yanked message");
                }
            }
            Action::TreeParent => {
                if let Some(sel) = self.tree_sel.clone()
                    && let Some(Some(parent)) = self.tree_parent(&sel)
                {
                    self.tree_sel = Some(parent);
                }
            }
            Action::TreeChild => {
                let sel = self.tree_sel.clone();
                if let Some(children) = self.tree_children(sel.as_ref())
                    && let Some(first) = children.first()
                {
                    self.tree_sel = Some(first.clone());
                }
            }
            Action::TreeNext => self.move_sibling(1),
            Action::TreePrev => self.move_sibling(-1),
            Action::TreeEnter => self.tree_enter(),
            Action::StartSearch => {
                self.search_input.clear();
                self.set_mode(Mode::Search);
            }
            Action::RunSearch => {
                let query = self.search_input.trim().to_string();
                self.set_mode(Mode::Tree);
                if !query.is_empty() {
                    self.send(Request::Search { query }, Pending::Search);
                }
            }
            Action::CancelSearch => self.set_mode(Mode::Tree),
            Action::SearchNext => {
                if !self.hits.is_empty() {
                    self.hit_idx = (self.hit_idx + 1) % self.hits.len();
                    self.jump_to_hit();
                }
            }
            Action::SearchPrev => {
                if !self.hits.is_empty() {
                    self.hit_idx = (self.hit_idx + self.hits.len() - 1) % self.hits.len();
                    self.jump_to_hit();
                }
            }
        }
    }

    fn bottom(&mut self) {
        self.conv.scroll = usize::MAX;
        let root = self.conv.nodes.last().map(|n| n.exchange_root_id.clone());
        let leaf = root.and_then(|root| {
            self.gens
                .values()
                .find(|g| g.root_user_id == root)
                .map(|g| g.leaf_node_id.clone())
        });
        if let Some(leaf) = leaf {
            self.set_cursor(Some(leaf), true);
        } else if self
            .conv
            .nodes
            .last()
            .is_some_and(|n| n.status.is_running())
        {
            self.follow = true;
        }
    }

    fn jump_to_hit(&mut self) {
        let Some(hit) = self.hits.get(self.hit_idx) else {
            return;
        };
        let target = if self.detailed {
            hit.id.clone()
        } else {
            hit.exchange_root_id.clone()
        };
        let msg = format!("Match {}/{}: {}", self.hit_idx + 1, self.hits.len(), hit.label);
        self.tree_sel = Some(target);
        self.info(msg);
    }

    fn move_sibling(&mut self, delta: isize) {
        let Some(sel) = self.tree_sel.clone() else {
            return;
        };
        let Some(siblings) = self.tree_siblings(&sel) else {
            return;
        };
        let Some(pos) = siblings.iter().position(|s| *s == sel) else {
            return;
        };
        let next = pos as isize + delta;
        if next >= 0
            && let Some(id) = siblings.get(next as usize)
        {
            self.tree_sel = Some(id.clone());
        }
    }

    fn tree_enter(&mut self) {
        let Some(sel) = self.tree_sel.clone() else {
            return;
        };

        if !self.detailed {
            let Some(ex) = self.exchange(&sel) else {
                self.info("Loading…");
                return;
            };
            let last = ex.chain.last().cloned().unwrap_or(sel.clone());
            let running = self.cache.nodes.get(&last).is_some_and(|s| s.status.is_running())
                || self.gens.values().any(|g| g.root_user_id == sel);
            let target = if running {
                self.gens
                    .values()
                    .find(|g| g.root_user_id == sel)
                    .map(|g| g.leaf_node_id.clone())
                    .unwrap_or(last)
            } else {
                last
            };
            self.set_cursor(Some(target), running);
            self.set_mode(Mode::Normal);
            return;
        }

        let Some(s) = self.cache.nodes.get(&sel).cloned() else {
            return;
        };
        if s.kind == NodeKind::User {
            self.set_cursor(s.parent_id.clone(), false);
            self.editor.take();
            self.send(Request::Node { id: sel }, Pending::EditResend);
            self.set_mode(Mode::Insert);
        } else {
            self.set_cursor(Some(sel), s.status.is_running());
            self.set_mode(Mode::Normal);
        }
    }

    fn submit(&mut self) {
        if self.editor.text().trim().is_empty() {
            return;
        }
        if !self.own.is_empty() {
            self.error("A generation is already running (Ctrl-C aborts it)");
            return;
        }
        if let Some(last) = self.conv.nodes.last()
            && self.cursor.as_ref() == Some(&last.id)
            && last.status.is_running()
        {
            self.error("Cannot submit under a node that is still generating");
            return;
        }
        if !self.conv.is_loaded_for(&self.cursor) {
            self.error("Conversation is still loading");
            return;
        }
        let text = self.editor.take();
        let runner = self.runner.clone();
        let local = self.local.clone();
        let parent = self.cursor.clone();
        tokio::spawn(async move {
            let result = runner.submit(parent, text.clone()).await;
            let _ = local.send(Local::Submitted { text, result });
        });
        self.message = None;
    }
}
