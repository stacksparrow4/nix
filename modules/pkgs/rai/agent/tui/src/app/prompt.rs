use rai_protocol::{
    Attachment, Completion, NodeId, QueueKind, Queued, Request, SubagentLimit, SubagentModel, parse_percent,
};
use ratatui::crossterm::event::KeyEvent;

use super::{App, ModelTarget, Pending, Snap};
use crate::{
    commands::{self, Command, Run},
    complete::{self, Word},
    editor::ViMode,
};

const READ_ONLY: &str = "Subagent conversations are read-only; press ctrl+g to return";

pub struct CommandMenu {
    query: String,
    pub matches: Vec<&'static Command>,
    pub selected: usize,
}

pub struct PathMenu {
    word: Word,
    snap: Snap,
    pub items: Vec<Completion>,
    pub selected: usize,
}

fn outgoing(message: &Queued) -> Queued {
    let mut outgoing = message.clone();
    if outgoing.text.starts_with(" /") {
        outgoing.text.remove(0);
        for attachment in &mut outgoing.images {
            attachment.offset -= 1;
        }
    }
    outgoing
}

impl App {
    fn inserting(&self) -> bool {
        self.vi_mode() == Some(ViMode::Insert)
    }

    pub fn command_menu(&self) -> Option<CommandMenu> {
        if !self.inserting() {
            return None;
        }
        let query: String = match self.editor.before_cursor() {
            ['/', rest @ ..] if !rest.iter().any(|c| c.is_whitespace()) => rest.iter().collect(),
            _ => return None,
        };
        let matches = commands::matching(&query);
        if matches.is_empty() {
            return None;
        }
        let selected = match &self.menus.command_sel {
            Some((q, i)) if *q == query => (*i).min(matches.len() - 1),
            _ => 0,
        };
        Some(CommandMenu {
            query,
            matches,
            selected,
        })
    }

    pub(super) fn move_command(&mut self, delta: isize) {
        let Some(menu) = self.command_menu() else {
            return;
        };
        let len = menu.matches.len() as isize;
        let selected = (menu.selected as isize + delta).rem_euclid(len) as usize;
        self.menus.command_sel = Some((menu.query, selected));
    }

    pub(super) fn complete_command(&mut self) {
        let Some(menu) = self.command_menu() else {
            return;
        };
        let name = menu.matches[menu.selected].name;
        self.editor.replace_from(0, &format!("/{name} "));
    }

    pub(super) fn complete_path(&mut self, ev: KeyEvent) {
        let bash = self.editor.chars().iter().find(|c| !c.is_whitespace()) == Some(&'!');
        let Some(word) = complete::word(self.editor.before_cursor(), bash) else {
            self.editor.insert_key(ev);
            return;
        };
        let Some(sandbox) = self.selected_sandbox().map(|s| s.id.clone()) else {
            return;
        };
        let prefix = word.prefix.clone();
        let pending = Pending::Complete {
            word,
            snap: Snap::of(&self.editor),
        };
        self.send(Request::Complete { sandbox, prefix }, pending);
    }

    pub(super) fn on_completions(&mut self, word: Word, snap: Snap, items: Vec<Completion>) {
        if !self.inserting() || !snap.fresh(&self.editor) {
            return;
        }
        match items.as_slice() {
            [] => {}
            [item] => {
                let text = complete::render(&item.value, &word, !item.dir);
                self.editor.replace_from(word.start, &text);
            }
            _ => {
                let common = complete::common_prefix(&items);
                if common.chars().count() > word.prefix.chars().count()
                    && common.starts_with(&word.prefix)
                {
                    self.editor
                        .replace_from(word.start, &complete::render(&common, &word, false));
                }
                self.menus.path = Some(PathMenu {
                    word,
                    snap: Snap::of(&self.editor),
                    items,
                    selected: 0,
                });
            }
        }
    }

    pub fn path_menu(&self) -> Option<&PathMenu> {
        self.menus
            .path
            .as_ref()
            .filter(|m| self.inserting() && m.snap.fresh(&self.editor))
    }

    pub(super) fn move_completion(&mut self, delta: isize) {
        if let Some(menu) = &mut self.menus.path {
            let len = menu.items.len() as isize;
            menu.selected = (menu.selected as isize + delta).rem_euclid(len) as usize;
        }
    }

    pub(super) fn accept_completion(&mut self) {
        if self.path_menu().is_none() {
            return;
        }
        let Some(menu) = self.menus.path.take() else {
            return;
        };
        let item = &menu.items[menu.selected];
        self.editor
            .replace_from(menu.word.start, &complete::render(&item.value, &menu.word, !item.dir));
    }

    fn command(&mut self, input: &str) {
        let (name, rest) = input
            .split_once(char::is_whitespace)
            .unwrap_or((input, ""));
        let rest = rest.trim();
        let Some(command) = commands::find(name) else {
            self.error(format!("Unknown command: /{name}"));
            return;
        };
        match command.run {
            Run::Plain(run) if rest.is_empty() => run(self),
            Run::Plain(_) => self.error(format!("/{name} takes no arguments")),
            Run::Rest(run) => run(self, rest),
            Run::Words(run) => run(self, &rest.split_whitespace().collect::<Vec<_>>()),
        }
    }

    pub(crate) fn cmd_new(&mut self) {
        self.editor.take();
        self.new_conversation();
    }

    pub(crate) fn cmd_or_model(&mut self, args: &[&str]) {
        match args {
            [] => self.open_endpoints(ModelTarget::Main),
            ["subagent"] => self.open_endpoints(ModelTarget::Subagent),
            _ => self.error("/or-model takes no arguments, or 'subagent'"),
        }
    }

    pub(crate) fn cmd_subagent_model(&mut self, args: &[&str]) {
        self.editor.take();
        match args {
            [] => self.open_models(ModelTarget::Subagent),
            [key] => self.set_subagent_model(SubagentModel::parse(key)),
            _ => self.error("/subagent-model takes at most one argument: inherit or <provider>/<id>"),
        }
    }

    pub(crate) fn cmd_goal(&mut self, objective: &str) {
        let objective = match objective.is_empty() {
            true => self.settings.default_goal.clone(),
            false => Some(objective.to_string()),
        };
        match objective {
            Some(objective) => self.start_goal(Some(objective)),
            None => self.error("Usage: /goal <objective>"),
        }
    }

    fn writable(&mut self, check_running: bool) -> bool {
        let conv = &self.chat.conv;
        let error = if conv.spawned_by().is_some() {
            READ_ONLY
        } else if !conv.is_loaded_for(&self.chat.cursor) {
            "Conversation is still loading"
        } else if check_running
            && conv
                .nodes
                .last()
                .is_some_and(|last| self.chat.cursor.as_ref() == Some(&last.id) && last.status.is_running())
        {
            "Cannot submit under a node that is still generating"
        } else {
            return true;
        };
        self.error(error);
        false
    }

    fn stable_node(&self) -> Option<NodeId> {
        self.chat
            .conv
            .nodes
            .iter()
            .rev()
            .find(|n| !n.status.is_running())
            .map(|n| n.id.clone())
    }

    pub(crate) fn btw(&mut self, question: &str) {
        if question.is_empty() {
            self.error("Usage: /btw <question>");
            return;
        }
        if !self.writable(false) {
            return;
        }
        let parent = self.stable_node();
        if self.submit_to(parent, question.to_string(), vec![], false) {
            self.editor.take();
        }
    }

    pub(super) fn submit(&mut self, kind: QueueKind) {
        let (input, images) = match self.editor.message() {
            Ok(message) => message,
            Err(e) => return self.error(e),
        };
        if input.trim().is_empty() {
            return;
        }
        if let Some(rest) = input.strip_prefix('/') {
            if !images.is_empty() {
                self.error("Slash commands cannot include images");
                return;
            }
            self.command(rest);
            return;
        }
        if self.chat.conv.spawned_by().is_none()
            && let Some(generation) = self.viewed_generation()
        {
            let message = Queued { kind, text: input, images };
            let request = Request::Queue {
                generation,
                message: outgoing(&message),
            };
            self.editor.take();
            self.send(request, Pending::Queue(message));
            return;
        }
        if !self.writable(true) {
            return;
        }
        let reset = self.chat.clear_next;
        if self.submit_to(self.chat.cursor.clone(), input, images, reset) {
            self.chat.clear_next = false;
            self.editor.take();
        }
    }

    fn submit_to(
        &mut self,
        parent: Option<NodeId>,
        text: String,
        images: Vec<Attachment>,
        reset: bool,
    ) -> bool {
        let Some(sandbox) = self.ready_sandbox() else {
            return false;
        };
        let Some(launch) = self.launch_params(sandbox) else {
            return false;
        };
        if !images.is_empty() && self.current_model().is_some_and(|model| !model.images) {
            self.error("This model does not support images; select another with Ctrl+L");
            return false;
        }
        let message = Queued { kind: QueueKind::Steer, text, images };
        let Queued { text, images, .. } = outgoing(&message);
        let request = Request::Submit { parent, text, images, launch, reset };
        self.send(request, Pending::Submit { message, reset });
        true
    }

    pub fn goal_label(&self) -> Option<String> {
        let goal = self.server.goal.as_ref()?;
        let state = goal.phase.label().map(str::to_string);
        let limit = goal.limit.map(|limit| format!("limit: {limit}%"));
        let parts = [state, limit].into_iter().flatten().collect::<Vec<_>>();
        Some(match parts.is_empty() {
            true => "goal".to_string(),
            false => format!("goal ({})", parts.join(", ")),
        })
    }

    pub(crate) fn toggle_clear(&mut self) {
        if self.busy() {
            self.error("Cannot clear the context while generating");
            return;
        }
        self.editor.take();
        self.chat.clear_next = !self.chat.clear_next;
        self.info(match self.chat.clear_next {
            true => "The context will be cleared for the next message",
            false => "Context clear cancelled",
        });
    }

    pub(crate) fn start_goal(&mut self, objective: Option<String>) {
        let generation = self.viewed_generation();
        if !self.writable(generation.is_none()) {
            return;
        }
        let Some(sandbox) = self.ready_sandbox() else {
            return;
        };
        let Some(launch) = self.launch_params(sandbox) else {
            return;
        };
        self.editor.take();
        let request = Request::GoalStart {
            objective,
            parent: self.chat.cursor.clone(),
            generation,
            launch,
            limit: self.settings.goal_limit,
        };
        self.send(request, Pending::Goal);
    }

    fn require_goal(&mut self) -> bool {
        if self.server.goal.is_none() {
            self.error("No active goal.");
            return false;
        }
        true
    }

    pub(crate) fn set_goal_limit(&mut self, args: &[&str]) {
        match args.join("").as_str() {
            "" => {
                self.editor.take();
                let text = match self.settings.goal_limit {
                    Some(limit) => format!("Goal limit: {limit}%"),
                    None => "Goal limit: off".to_string(),
                };
                self.info(text);
            }
            "now" => {
                if self.require_goal() {
                    self.editor.take();
                    self.send(Request::GoalHandover, Pending::Goal);
                }
            }
            value => {
                let limit = match value {
                    "off" => None,
                    value => {
                        let Some(percent) = parse_percent(value) else {
                            self.error("Usage: /goal-limit <percent>% | off | now");
                            return;
                        };
                        Some(percent)
                    }
                };
                self.editor.take();
                self.settings.goal_limit = limit;
                self.info(match limit {
                    Some(percent) => format!("Goal limit set to {percent}%"),
                    None => "Goal limit disabled.".to_string(),
                });
                if self.server.goal.is_some() {
                    self.send(Request::GoalLimit { limit }, Pending::Goal);
                }
            }
        }
    }

    pub(crate) fn set_subagent_limit(&mut self, args: &[&str]) {
        let value = args.join("");
        if value.is_empty() {
            self.editor.take();
            let text = match (self.settings.subagent_limit, self.settings.goal_limit) {
                (SubagentLimit::Inherit, Some(limit)) => {
                    format!("Subagent limit: inherit (goal limit: {limit}% during goals)")
                }
                (SubagentLimit::Inherit, None) => {
                    "Subagent limit: inherit (goal limit: off)".to_string()
                }
                (limit, _) => format!("Subagent limit: {}", limit.label()),
            };
            self.info(text);
            return;
        }
        let Ok(limit) = SubagentLimit::parse(&value) else {
            self.error("Usage: /subagent-limit <percent>% | off | inherit");
            return;
        };
        self.editor.take();
        self.settings.subagent_limit = limit;
        self.send(Request::SubagentLimit { limit }, Pending::Setting);
        self.info(match limit {
            SubagentLimit::Inherit => "Subagent limit: inherit the goal limit".to_string(),
            SubagentLimit::Off => "Subagent limit disabled.".to_string(),
            SubagentLimit::Percent(percent) => format!("Subagent limit set to {percent}%"),
        });
    }

    pub(crate) fn goal_last_lap(&mut self, args: &[&str]) {
        let value = match args {
            [] => None,
            ["on"] => Some(true),
            ["off"] => Some(false),
            _ => {
                self.error("Usage: /goal-last-lap [on|off]");
                return;
            }
        };
        if self.require_goal() {
            self.editor.take();
            self.send(Request::GoalLastLap { value }, Pending::Goal);
        }
    }
}
