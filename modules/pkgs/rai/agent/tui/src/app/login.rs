use rai_protocol::{
    AuthEvent, AuthMethod, AuthOption, AuthPrompt, AuthProvider, AuthState, LoginUpdate,
    ModelInfo, ModelList, Request,
};

use super::{App, ModelTarget, Pending, Screen, models::Picker};

const CANCELLED: &str = "Login cancelled";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthMode {
    Login,
    Logout,
}

pub struct AuthEntry {
    pub provider: AuthProvider,
    pub method: AuthMethod,
}

impl AuthEntry {
    pub fn configured(&self) -> bool {
        matches!(
            (self.provider.status, self.method),
            (Some(AuthState::Oauth), AuthMethod::Oauth) | (Some(AuthState::ApiKey), AuthMethod::ApiKey)
        )
    }

    pub fn detail(&self) -> Option<&str> {
        self.provider
            .method_label(self.method)
            .filter(|label| *label != self.provider.name)
    }

    fn haystack(&self) -> String {
        format!(
            "{} {} {} {}",
            self.provider.name,
            self.provider.id,
            self.method.label(),
            self.detail().unwrap_or_default()
        )
    }
}

pub struct ProviderPicker {
    pub picker: Picker,
    pub mode: AuthMode,
    pub entries: Vec<AuthEntry>,
}

impl ProviderPicker {
    pub fn matches(&self) -> Vec<&AuthEntry> {
        self.entries
            .iter()
            .filter(|e| self.picker.matches(&e.haystack()))
            .collect()
    }
}

pub struct ActivePrompt {
    pub id: u64,
    pub request: AuthPrompt,
    pub picker: Picker,
}

impl ActivePrompt {
    pub fn options(&self) -> Vec<&AuthOption> {
        match &self.request {
            AuthPrompt::Select { options, .. } => options
                .iter()
                .filter(|o| self.picker.matches(&o.label))
                .collect(),
            _ => vec![],
        }
    }
}

pub struct LoginFlow {
    pub login: u64,
    pub name: String,
    pub method: AuthMethod,
    pub events: Vec<AuthEvent>,
    pub prompt: Option<ActivePrompt>,
    pub link: Option<String>,
    pub copied: bool,
}

impl LoginFlow {
    fn apply(&mut self, update: LoginUpdate) {
        match update {
            LoginUpdate::Prompt { prompt, request } => {
                let sel = match &request {
                    AuthPrompt::Select {
                        options,
                        default: Some(default),
                        ..
                    } => options.iter().position(|o| &o.id == default).unwrap_or(0),
                    _ => 0,
                };
                self.prompt = Some(ActivePrompt {
                    id: prompt,
                    request,
                    picker: Picker {
                        filter: String::new(),
                        sel,
                    },
                });
            }
            LoginUpdate::PromptClosed { prompt } => {
                if self.prompt.as_ref().is_some_and(|p| p.id == prompt) {
                    self.prompt = None;
                }
            }
            LoginUpdate::Event { event } => {
                match &event {
                    AuthEvent::AuthUrl { url, .. } => self.link = Some(url.clone()),
                    AuthEvent::DeviceCode {
                        verification_uri, ..
                    } => self.link = Some(verification_uri.clone()),
                    _ => {}
                }
                if let (Some(AuthEvent::Progress { .. }), AuthEvent::Progress { .. }) =
                    (self.events.last(), &event)
                {
                    self.events.pop();
                }
                self.events.push(event);
            }
        }
    }
}

impl App {
    pub(crate) fn cmd_login(&mut self, query: &str) {
        self.request_providers(AuthMode::Login, query);
    }

    pub(crate) fn cmd_logout(&mut self, query: &str) {
        self.request_providers(AuthMode::Logout, query);
    }

    fn request_providers(&mut self, mode: AuthMode, query: &str) {
        self.editor.take();
        self.send(
            Request::AuthProviders,
            Pending::AuthProviders {
                mode,
                query: query.to_string(),
            },
        );
    }

    pub(super) fn on_auth_providers(&mut self, mode: AuthMode, query: String, list: Vec<AuthProvider>) {
        let entries: Vec<AuthEntry> = list
            .into_iter()
            .flat_map(|provider| {
                let methods: Vec<AuthMethod> = match mode {
                    AuthMode::Login => [
                        provider.oauth.as_ref().map(|_| AuthMethod::Oauth),
                        provider.api_key.as_ref().map(|_| AuthMethod::ApiKey),
                    ]
                    .into_iter()
                    .flatten()
                    .collect(),
                    AuthMode::Logout => provider.stored.into_iter().collect(),
                };
                methods.into_iter().map(move |method| AuthEntry {
                    provider: provider.clone(),
                    method,
                })
            })
            .collect();

        if entries.is_empty() {
            match mode {
                AuthMode::Login => self.error("No login providers available"),
                AuthMode::Logout => self.info(
                    "No stored credentials to remove. /logout only removes credentials saved by /login.",
                ),
            }
            return;
        }

        let mut picker = ProviderPicker {
            picker: Picker {
                filter: query.clone(),
                sel: 0,
            },
            mode,
            entries,
        };
        let exact: Vec<usize> = picker
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.provider.id.eq_ignore_ascii_case(&query))
            .map(|(i, _)| i)
            .collect();
        let only = match exact.as_slice() {
            [i] => Some(*i),
            [] if !query.is_empty() => {
                let matches = picker.matches();
                match matches.as_slice() {
                    [entry] => picker.entries.iter().position(|e| std::ptr::eq(e, *entry)),
                    _ => None,
                }
            }
            _ => None,
        };
        if !exact.is_empty() {
            picker.picker.filter = picker.entries[exact[0]].provider.id.clone();
        }
        self.keymap.reset();
        match only {
            Some(i) => {
                let entry = picker.entries.swap_remove(i);
                self.start_auth(mode, entry);
            }
            None => self.screen = Screen::Providers(picker),
        }
    }

    pub(super) fn pick_provider(&mut self) {
        let Screen::Providers(p) = &mut self.screen else {
            return;
        };
        let Some(index) = p
            .matches()
            .get(p.picker.sel)
            .and_then(|entry| p.entries.iter().position(|e| std::ptr::eq(e, *entry)))
        else {
            return;
        };
        let mode = p.mode;
        let entry = p.entries.swap_remove(index);
        self.close_picker();
        self.start_auth(mode, entry);
    }

    fn start_auth(&mut self, mode: AuthMode, entry: AuthEntry) {
        let AuthEntry { provider, method } = entry;
        match mode {
            AuthMode::Logout => {
                self.screen = Screen::Prompt;
                self.info(format!("Logging out of {}…", provider.name));
                self.send(
                    Request::Logout {
                        provider: provider.id,
                    },
                    Pending::Logout {
                        name: provider.name,
                        method,
                    },
                );
            }
            AuthMode::Login => {
                let login = self.net.conn.send(Request::Login {
                    provider: provider.id.clone(),
                    method,
                });
                self.net.pending.insert(
                    login,
                    Pending::Login {
                        provider: provider.id,
                        name: provider.name.clone(),
                        method,
                    },
                );
                self.keymap.reset();
                self.screen = Screen::Login(LoginFlow {
                    login,
                    name: provider.name,
                    method,
                    events: vec![],
                    prompt: None,
                    link: None,
                    copied: false,
                });
            }
        }
    }

    pub(super) fn on_login_update(&mut self, login: u64, update: LoginUpdate) {
        if let Screen::Login(flow) = &mut self.screen
            && flow.login == login
        {
            flow.apply(update);
        }
    }

    pub(super) fn answer_login(&mut self) {
        let Screen::Login(flow) = &mut self.screen else {
            return;
        };
        let Some(prompt) = flow.prompt.take() else {
            return;
        };
        let value = match &prompt.request {
            AuthPrompt::Select { .. } => match prompt.options().get(prompt.picker.sel) {
                Some(option) => option.id.clone(),
                None => {
                    flow.prompt = Some(prompt);
                    return;
                }
            },
            _ => prompt.picker.filter.trim().to_string(),
        };
        let request = Request::LoginAnswer {
            login: flow.login,
            prompt: prompt.id,
            value,
        };
        self.send(request, Pending::Auth);
    }

    pub(super) fn cancel_login(&mut self) {
        let Screen::Login(flow) = &self.screen else {
            return;
        };
        let login = flow.login;
        self.close_picker();
        self.send(Request::LoginCancel { login }, Pending::Auth);
    }

    pub(super) fn copy_login_link(&mut self) {
        if let Screen::Login(flow) = &mut self.screen
            && let Some(link) = &flow.link
        {
            self.yank = Some(link.clone());
            flow.copied = true;
        }
    }

    fn close_login(&mut self, login: u64) {
        if let Screen::Login(flow) = &self.screen
            && flow.login == login
        {
            self.close_picker();
        }
    }

    pub(super) fn on_login_done(
        &mut self,
        login: u64,
        provider: String,
        name: String,
        method: AuthMethod,
        result: Result<ModelList, String>,
    ) {
        self.close_login(login);
        let ModelList { models, configured } = match result {
            Ok(list) => list,
            Err(e) if e == CANCELLED => {
                self.info(CANCELLED);
                return;
            }
            Err(e) => {
                self.error(format!("Failed to log in to {name}: {e}"));
                return;
            }
        };
        self.on_models(models);
        self.info(match method {
            AuthMethod::Oauth => format!("Logged in to {name}"),
            AuthMethod::ApiKey => format!("Saved API key for {name}"),
        });
        if self.settings.model.is_some() || !matches!(self.screen, Screen::Prompt) {
            return;
        }
        if let Some(key) = configured {
            self.set_model(key);
            return;
        }
        let prefix = format!("{provider}/");
        if self.server.models.iter().any(|m| m.key().starts_with(&prefix)) {
            self.open_models(ModelTarget::Main);
            if let Some(p) = self.picker_mut() {
                p.edit(|f| *f = prefix);
            }
        } else if !self.server.models.is_empty() {
            self.info("Press ctrl+l to pick a model.");
        }
    }

    pub(super) fn on_logout_done(
        &mut self,
        name: String,
        method: AuthMethod,
        result: Result<Vec<ModelInfo>, String>,
    ) {
        match result {
            Ok(models) => {
                self.on_models(models);
                self.info(match method {
                    AuthMethod::Oauth => format!("Logged out of {name}"),
                    AuthMethod::ApiKey => format!("Removed stored API key for {name}"),
                });
            }
            Err(e) => self.error(format!("Logout failed: {e}")),
        }
    }
}
