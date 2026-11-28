//! Configurações do aplicativo (chave, modelo, pasta de trabalho).

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
    #[serde(default)]
    pub workspace: Option<PathBuf>,
    /// Nível de raciocínio: um dos valores de [`EFFORT_LEVELS`].
    #[serde(default = "default_effort")]
    pub effort: String,
}

/// Níveis de raciocínio que o endpoint da Z.ai aceita, e como aparecem na tela.
/// O modelo pensa mais (e demora mais, e gasta mais) nos níveis de cima.
pub const EFFORT_LEVELS: [(&str, &str); 4] = [
    ("low", "Leve"),
    ("medium", "Médio"),
    ("high", "Alto"),
    ("max", "Máx"),
];

fn default_base_url() -> String {
    "https://api.z.ai/api/anthropic".to_string()
}

fn default_model() -> String {
    "glm-5.4".to_string()
}

fn default_max_tokens() -> u32 {
    8192
}

fn default_effort() -> String {
    "high".to_string()
}

impl Default for Config {
    fn default() -> Self {
        Config {
            base_url: default_base_url(),
            api_key: String::new(),
            model: default_model(),
            max_tokens: default_max_tokens(),
            workspace: None,
            effort: default_effort(),
        }
    }
}

/// Pasta de dados do aplicativo: %APPDATA%\glm-desktop no Windows.
pub fn app_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("glm-desktop")
}

impl Config {
    pub fn path() -> PathBuf {
        app_dir().join("config.json")
    }

    pub fn load() -> Config {
        let mut cfg = match fs::read_to_string(Self::path()) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Config::default(),
        };
        if cfg.api_key.is_empty() {
            cfg.api_key = std::env::var("ZAI_API_KEY")
                .or_else(|_| std::env::var("ANTHROPIC_AUTH_TOKEN"))
                .unwrap_or_default();
        }
        cfg
    }

    /// O nível de raciocínio para mandar à API, ou `None` se o valor salvo não
    /// é um nível conhecido (aí o modelo usa o padrão dele).
    pub fn effort(&self) -> Option<&str> {
        EFFORT_LEVELS
            .iter()
            .find(|(value, _)| *value == self.effort.trim())
            .map(|(value, _)| *value)
    }

    pub fn save(&self) -> std::io::Result<()> {
        fs::create_dir_all(app_dir())?;
        let text = serde_json::to_string_pretty(self)?;
        fs::write(Self::path(), text)
    }
}

/// Cria a pasta de dados e devolve o caminho dela.
pub fn ensure_app_dir() -> std::io::Result<PathBuf> {
    let dir = app_dir();
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn is_ready(cfg: &Config) -> bool {
    !cfg.api_key.trim().is_empty()
        && !cfg.model.trim().is_empty()
        && !cfg.base_url.trim().is_empty()
}

#[allow(dead_code)]
pub fn exists(path: &Path) -> bool {
    path.exists()
}
