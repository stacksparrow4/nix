use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    Oauth,
    ApiKey,
}

impl AuthMethod {
    pub fn label(self) -> &'static str {
        match self {
            AuthMethod::Oauth => "account",
            AuthMethod::ApiKey => "API key",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthState {
    Oauth,
    ApiKey,
    Unresolved,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthProvider {
    pub id: String,
    pub name: String,
    pub oauth: Option<String>,
    pub api_key: Option<String>,
    pub status: Option<AuthState>,
    pub stored: Option<AuthMethod>,
}

impl AuthProvider {
    pub fn method_label(&self, method: AuthMethod) -> Option<&str> {
        match method {
            AuthMethod::Oauth => self.oauth.as_deref(),
            AuthMethod::ApiKey => self.api_key.as_deref(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthOption {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthPrompt {
    Text {
        message: String,
        placeholder: Option<String>,
    },
    Secret {
        message: String,
        placeholder: Option<String>,
    },
    ManualCode {
        message: String,
        placeholder: Option<String>,
    },
    Select {
        message: String,
        options: Vec<AuthOption>,
        default: Option<String>,
    },
}

impl AuthPrompt {
    pub fn message(&self) -> &str {
        match self {
            AuthPrompt::Text { message, .. }
            | AuthPrompt::Secret { message, .. }
            | AuthPrompt::ManualCode { message, .. }
            | AuthPrompt::Select { message, .. } => message,
        }
    }

    pub fn placeholder(&self) -> Option<&str> {
        match self {
            AuthPrompt::Text { placeholder, .. }
            | AuthPrompt::Secret { placeholder, .. }
            | AuthPrompt::ManualCode { placeholder, .. } => placeholder.as_deref(),
            AuthPrompt::Select { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthLink {
    pub url: String,
    pub label: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthEvent {
    AuthUrl {
        url: String,
        instructions: Option<String>,
    },
    DeviceCode {
        user_code: String,
        verification_uri: String,
    },
    Info {
        message: String,
        #[serde(default)]
        links: Vec<AuthLink>,
    },
    Progress {
        message: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LoginUpdate {
    Prompt { prompt: u64, request: AuthPrompt },
    PromptClosed { prompt: u64 },
    Event { event: AuthEvent },
}
