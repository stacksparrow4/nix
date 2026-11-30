use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Insert,
    Normal,
    Visual,
    Tree,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Abort,
    ToggleDetail,
    ToInsert,
    ToNormal,
    ToTree,
    Submit,
    NewLine,
    ScrollUp,
    ScrollDown,
    LineUp,
    LineDown,
    YankMessage,
    TreeParent,
    TreeChild,
    TreeNext,
    TreePrev,
    TreeEnter,
    StartSearch,
    SearchNext,
    SearchPrev,
    RunSearch,
    CancelSearch,
}

use Action::*;
use Mode::*;

const ALL: &[Mode] = &[Insert, Normal, Visual, Tree, Search];
const PROMPT: &[Mode] = &[Insert, Normal, Visual];
const VI: &[Mode] = &[Normal, Visual];

const BINDINGS: &[(&[Mode], &str, Action)] = &[
    (ALL, "<C-c>", Abort),
    (&[Insert, Normal, Visual, Tree], "<C-o>", ToggleDetail),
    (&[Insert, Normal, Visual, Tree], "<PageUp>", ScrollUp),
    (&[Insert, Normal, Visual, Tree], "<PageDown>", ScrollDown),
    (PROMPT, "<C-x>", YankMessage),
    (VI, "<C-u>", ScrollUp),
    (VI, "<C-d>", ScrollDown),
    (VI, "<C-y>", LineUp),
    (VI, "<C-e>", LineDown),
    (&[Insert], "<Esc>", ToNormal),
    (&[Insert], "<CR>", Submit),
    (&[Insert], "<A-CR>", NewLine),
    (&[Insert], "<S-CR>", NewLine),
    (&[Insert], "<C-j>", NewLine),
    (&[Normal], "<Esc>", ToTree),
    (&[Normal], "<CR>", Submit),
    (&[Tree], "<Esc>", ToNormal),
    (&[Tree], "q", ToNormal),
    (&[Tree], "i", ToInsert),
    (&[Tree], "h", TreeParent),
    (&[Tree], "<Left>", TreeParent),
    (&[Tree], "l", TreeChild),
    (&[Tree], "<Right>", TreeChild),
    (&[Tree], "j", TreeNext),
    (&[Tree], "<Down>", TreeNext),
    (&[Tree], "k", TreePrev),
    (&[Tree], "<Up>", TreePrev),
    (&[Tree], "<CR>", TreeEnter),
    (&[Tree], "/", StartSearch),
    (&[Tree], "n", SearchNext),
    (&[Tree], "N", SearchPrev),
    (&[Search], "<Esc>", CancelSearch),
    (&[Search], "<CR>", RunSearch),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    code: KeyCode,
    mods: KeyModifiers,
}

impl Key {
    pub fn from_event(ev: KeyEvent) -> Key {
        let mut mods = ev.modifiers & (KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT);
        let code = match ev.code {
            KeyCode::Char(c) => {
                mods.remove(KeyModifiers::SHIFT);
                KeyCode::Char(if mods.contains(KeyModifiers::CONTROL) {
                    c.to_ascii_lowercase()
                } else {
                    c
                })
            }
            other => other,
        };
        Key { code, mods }
    }
}

fn parse(seq: &str) -> Vec<Key> {
    let mut keys = vec![];
    let mut rest = seq;
    while !rest.is_empty() {
        if rest.starts_with('<')
            && let Some(end) = rest.find('>')
        {
            let token = &rest[1..end];
            rest = &rest[end + 1..];
            let mut mods = KeyModifiers::NONE;
            let mut name = token;
            loop {
                if let Some(r) = name.strip_prefix("C-") {
                    mods |= KeyModifiers::CONTROL;
                    name = r;
                } else if let Some(r) = name.strip_prefix("A-") {
                    mods |= KeyModifiers::ALT;
                    name = r;
                } else if let Some(r) = name.strip_prefix("S-") {
                    mods |= KeyModifiers::SHIFT;
                    name = r;
                } else {
                    break;
                }
            }
            let code = match name {
                "CR" => KeyCode::Enter,
                "Esc" => KeyCode::Esc,
                "Up" => KeyCode::Up,
                "Down" => KeyCode::Down,
                "Left" => KeyCode::Left,
                "Right" => KeyCode::Right,
                "PageUp" => KeyCode::PageUp,
                "PageDown" => KeyCode::PageDown,
                "Tab" => KeyCode::Tab,
                "BS" => KeyCode::Backspace,
                other => KeyCode::Char(other.chars().next().expect("empty key name")),
            };
            keys.push(Key { code, mods });
        } else {
            let c = rest.chars().next().unwrap();
            rest = &rest[c.len_utf8()..];
            keys.push(Key {
                code: KeyCode::Char(c),
                mods: KeyModifiers::NONE,
            });
        }
    }
    keys
}

pub enum Resolved {
    Action(Action),
    Pending,
    Unbound,
}

pub struct Keymap {
    bindings: Vec<(Vec<Mode>, Vec<Key>, Action)>,
    pending: Vec<Key>,
}

impl Keymap {
    pub fn new() -> Keymap {
        Keymap {
            bindings: BINDINGS
                .iter()
                .map(|(modes, seq, action)| (modes.to_vec(), parse(seq), *action))
                .collect(),
            pending: vec![],
        }
    }

    pub fn reset(&mut self) {
        self.pending.clear();
    }

    pub fn resolve(&mut self, mode: Mode, key: Key) -> Resolved {
        self.pending.push(key);

        let mut prefix = false;
        for (modes, seq, action) in &self.bindings {
            if !modes.contains(&mode) {
                continue;
            }
            if *seq == self.pending {
                self.pending.clear();
                return Resolved::Action(*action);
            }
            if seq.starts_with(&self.pending) {
                prefix = true;
            }
        }

        if prefix {
            return Resolved::Pending;
        }

        let keys = std::mem::take(&mut self.pending);
        if keys.len() > 1 {
            return self.resolve(mode, key);
        }
        Resolved::Unbound
    }
}
