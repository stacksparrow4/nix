use std::{collections::BTreeMap, sync::Arc};

use serde::Deserialize;
use tokio::sync::mpsc;

use crate::{ModelInfo, Provider, Request, StreamEvent, openai};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    default_model: String,
    providers: BTreeMap<String, ProviderConfig>,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum ProviderConfig {
    #[serde(rename = "openai-completions")]
    OpenAiCompletions(openai::Settings),
}

impl ProviderConfig {
    fn build(self) -> Result<(Arc<dyn Provider>, Vec<ModelConfig>), String> {
        match self {
            ProviderConfig::OpenAiCompletions(settings) => openai::build(settings),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelConfig {
    pub id: String,
    pub context_window: u64,
}

#[derive(Clone)]
pub struct Model {
    pub info: ModelInfo,
    provider: Arc<dyn Provider>,
}

impl Model {
    pub fn stream(&self, req: &Request) -> mpsc::Receiver<Result<StreamEvent, String>> {
        self.provider.stream(&self.info.model, req)
    }
}

pub struct Registry {
    models: Vec<Model>,
    default_model: String,
}

impl Registry {
    pub fn parse(raw: &str) -> Result<Registry, String> {
        let config: Config = serde_json::from_str(raw).map_err(|e| e.to_string())?;

        let mut models: Vec<Model> = vec![];
        for (name, provider) in config.providers {
            if name.is_empty() || name.contains('/') {
                return Err(format!("Invalid provider name '{name}'"));
            }
            let (provider, configs) = provider
                .build()
                .map_err(|e| format!("Provider '{name}': {e}"))?;
            if configs.is_empty() {
                return Err(format!("Provider '{name}' has no models"));
            }
            for m in configs {
                if m.id.is_empty() {
                    return Err(format!("Provider '{name}' has a model with an empty id"));
                }
                if m.context_window == 0 {
                    return Err(format!(
                        "Model '{name}/{}' has a zero contextWindow",
                        m.id
                    ));
                }
                let info = ModelInfo {
                    provider: name.clone(),
                    api: provider.api().to_string(),
                    model: m.id,
                    context_window: m.context_window,
                };
                if models.iter().any(|m| m.info.key() == info.key()) {
                    return Err(format!("Model '{}' is defined twice", info.key()));
                }
                models.push(Model {
                    info,
                    provider: provider.clone(),
                });
            }
        }

        let registry = Registry {
            models,
            default_model: config.default_model,
        };
        registry.get(&registry.default_model).map_err(|_| {
            format!(
                "defaultModel '{}' is not a configured model",
                registry.default_model
            )
        })?;
        Ok(registry)
    }

    pub fn get(&self, key: &str) -> Result<Model, String> {
        self.models
            .iter()
            .find(|m| m.info.key() == key)
            .cloned()
            .ok_or_else(|| format!("Unknown model '{key}'"))
    }

    pub fn infos(&self) -> Vec<ModelInfo> {
        self.models.iter().map(|m| m.info.clone()).collect()
    }

    pub fn default_model(&self) -> &str {
        &self.default_model
    }
}
