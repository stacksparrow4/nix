use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    Off,
    Minimal,
    Low,
    #[default]
    Medium,
    High,
    Xhigh,
    Max,
}

serde_plain::derive_display_from_serialize!(Thinking);
serde_plain::derive_fromstr_from_deserialize!(Thinking);

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    Stop,
    Length,
    ToolUse,
    Error,
    Aborted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Daybreak {
    Blue,
    Red,
}

serde_plain::derive_display_from_serialize!(Daybreak);
serde_plain::derive_fromstr_from_deserialize!(Daybreak);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelInfo {
    pub provider: String,
    pub api: String,
    pub model: String,
    pub context_window: u64,
    pub thinking_levels: Vec<Thinking>,
    #[serde(default)]
    pub images: bool,
}

impl ModelInfo {
    pub fn key(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }

    pub fn supports_daybreak(&self) -> bool {
        matches!(
            (self.provider.as_str(), self.api.as_str()),
            ("openai-codex", "openai-codex-responses") | ("openai", "openai-responses")
        )
    }

    pub fn reasoning(&self) -> bool {
        self.thinking_levels.iter().any(|l| *l != Thinking::Off)
    }

    pub fn clamp_thinking(&self, level: Thinking) -> Thinking {
        let levels = &self.thinking_levels;
        if levels.contains(&level) {
            return level;
        }
        levels
            .iter()
            .filter(|l| **l > level)
            .min()
            .or_else(|| levels.iter().filter(|l| **l < level).max())
            .copied()
            .unwrap_or(Thinking::Off)
    }

    pub fn next_thinking(&self, current: Thinking) -> Thinking {
        let levels = &self.thinking_levels;
        match levels.iter().position(|l| *l == current) {
            Some(i) => levels[(i + 1) % levels.len()],
            None => self.clamp_thinking(current),
        }
    }
}

pub const INHERIT: &str = "inherit";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum SubagentModel {
    #[default]
    Inherit,
    Model(String),
}

impl SubagentModel {
    pub fn parse(s: &str) -> SubagentModel {
        match s {
            INHERIT => SubagentModel::Inherit,
            key => SubagentModel::Model(key.to_string()),
        }
    }

    pub fn key(&self) -> Option<&str> {
        match self {
            SubagentModel::Inherit => None,
            SubagentModel::Model(key) => Some(key),
        }
    }

    pub fn label(&self) -> &str {
        self.key().unwrap_or(INHERIT)
    }
}

impl From<String> for SubagentModel {
    fn from(s: String) -> SubagentModel {
        SubagentModel::parse(&s)
    }
}

impl From<SubagentModel> for String {
    fn from(m: SubagentModel) -> String {
        m.label().to_string()
    }
}

pub const OFF: &str = "off";

pub fn parse_percent(s: &str) -> Option<f64> {
    s.strip_suffix('%')
        .unwrap_or(s)
        .parse::<f64>()
        .ok()
        .filter(|p| *p > 0.0 && *p <= 100.0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum SubagentLimit {
    #[default]
    Inherit,
    Off,
    Percent(f64),
}

impl SubagentLimit {
    pub fn parse(s: &str) -> Result<SubagentLimit, String> {
        match s {
            INHERIT => Ok(SubagentLimit::Inherit),
            OFF => Ok(SubagentLimit::Off),
            value => parse_percent(value).map(SubagentLimit::Percent).ok_or_else(|| {
                format!(
                    "Invalid subagent limit '{s}': must be {INHERIT}, {OFF} or a percentage between 0 and 100"
                )
            }),
        }
    }

    pub fn resolve(self, inherited: Option<f64>) -> Option<f64> {
        match self {
            SubagentLimit::Inherit => inherited,
            SubagentLimit::Off => None,
            SubagentLimit::Percent(p) => Some(p),
        }
    }

    pub fn label(&self) -> String {
        match self {
            SubagentLimit::Inherit => INHERIT.to_string(),
            SubagentLimit::Off => OFF.to_string(),
            SubagentLimit::Percent(p) => format!("{p}%"),
        }
    }
}

impl TryFrom<String> for SubagentLimit {
    type Error = String;

    fn try_from(s: String) -> Result<SubagentLimit, String> {
        SubagentLimit::parse(&s)
    }
}

impl From<SubagentLimit> for String {
    fn from(l: SubagentLimit) -> String {
        l.label()
    }
}
