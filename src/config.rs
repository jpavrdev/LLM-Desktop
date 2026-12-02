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
    /// Modelos além do da Z.ai que o usuário adicionou: de um servidor local
    /// (Ollama, LM Studio…) ou de outro serviço de IA com a chave dele.
    /// No arquivo o nome é `local_models`, de quando só havia os locais.
    #[serde(default, rename = "local_models")]
    pub other_models: Vec<ExtraModel>,
    /// O modelo adicionado que está em uso (o `id` dele). Sem valor, usa-se o
    /// modelo da Z.ai. No arquivo o nome é `active_local`.
    #[serde(default, rename = "active_local")]
    pub active_other: Option<String>,
    /// Limite de contexto do modelo da Z.ai, em tokens. Vazio usa o limite
    /// conhecido para o nome do modelo ([`known_context_window`]).
    #[serde(default)]
    pub context_window: Option<u64>,
}

/// Limite de contexto, em tokens, dos modelos da Z.ai cujo nome é conhecido.
/// Segundo a documentação da Z.ai: GLM-5.4 tem 1M; GLM-5.1 e GLM-4.6 têm 200K;
/// GLM-4.5 e GLM-4.5-Air têm 128K. Dos outros GLM-5 supõe-se 200K.
pub fn known_context_window(model: &str) -> Option<u64> {
    let name = model.trim().to_ascii_lowercase();
    let window = if name.starts_with("glm-5.4") {
        1_000_000
    } else if name.starts_with("glm-5") || name.starts_with("glm-4.6") {
        200_000
    } else if name.starts_with("glm-4.5") {
        128_000
    } else {
        return None;
    };
    Some(window)
}

/// De onde vem um modelo que não é o da Z.ai. É o que decide por qual formato
/// de API o aplicativo conversa com ele.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Servidor no próprio computador: Ollama, LM Studio, llama.cpp…
    #[default]
    Local,
    /// Serviço de IA com a API de chat da OpenAI: OpenAI, Gemini, DeepSeek,
    /// Groq, Mistral, OpenRouter e outros.
    #[serde(rename = "openai")]
    OpenAi,
    /// Serviço de IA com a API Messages: Claude e compatíveis com a Anthropic.
    Anthropic,
}

impl Source {
    /// Se o modelo roda no próprio computador.
    pub fn is_local(self) -> bool {
        self == Source::Local
    }
}

/// Um modelo adicionado pelo usuário, de um servidor local (Ollama, LM
/// Studio, llama.cpp…) ou de outro serviço de IA com a chave dele.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraModel {
    /// Identificador próprio do aplicativo, para lembrar qual está em uso.
    #[serde(default = "new_local_id")]
    pub id: String,
    /// Nome mostrado na interface.
    pub label: String,
    /// Endereço do servidor, com `/v1` no fim quando o serviço usa esse caminho.
    pub base_url: String,
    /// Nome do modelo como o servidor o conhece, por exemplo `qwen2.5:1.5b`.
    pub model: String,
    /// A chave do serviço. Os servidores locais normalmente não pedem.
    #[serde(default)]
    pub api_key: String,
    /// Quanto das ferramentas do aplicativo o modelo recebe. Os pequenos se
    /// perdem com o navegador e as skills.
    #[serde(default = "default_tools")]
    pub tools: ToolsMode,
    /// Tamanho da conversa que o modelo vê de uma vez, em tokens. Serve para o
    /// aviso de contexto. No Ollama, é também o tamanho pedido ao servidor.
    #[serde(default = "default_context")]
    pub context: u32,
    /// De onde o modelo vem. Os arquivos antigos não têm este campo: são locais.
    #[serde(default)]
    pub source: Source,
}

/// Quanto das ferramentas do aplicativo um modelo local recebe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolsMode {
    /// Nenhuma: o modelo só conversa.
    None,
    /// Arquivos da pasta de trabalho, comandos e perguntas ao usuário.
    Files,
    /// Também o navegador embutido e as skills.
    All,
}

impl ToolsMode {
    pub const ALL: [ToolsMode; 3] = [ToolsMode::None, ToolsMode::Files, ToolsMode::All];

    pub fn name(self) -> &'static str {
        match self {
            ToolsMode::None => "Sem ferramentas",
            ToolsMode::Files => "Arquivos",
            ToolsMode::All => "Tudo",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ToolsMode::None => "Só conversa. Bom para os modelos muito pequenos.",
            ToolsMode::Files => "Lê e altera arquivos, roda comandos e faz perguntas.",
            ToolsMode::All => "Também usa o navegador embutido e as skills.",
        }
    }
}

pub fn new_local_id() -> String {
    crate::model::new_id()
}

fn default_tools() -> ToolsMode {
    ToolsMode::Files
}

fn default_context() -> u32 {
    crate::ollama::DEFAULT_CONTEXT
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

/// Até onde pode ir uma resposta, contando o raciocínio. Os modelos GLM-5
/// aceitam até 128 mil tokens de saída (documentação da Z.ai), então este teto
/// deixa o modelo pensar e escrever uma tarefa longa sem ser cortado. Antes
/// era 8192, e uma tarefa grande morria no meio: às vezes o raciocínio sozinho
/// gastava tudo.
pub const DEFAULT_MAX_TOKENS: u32 = 65_536;

/// O limite que o programa usava antes de [`DEFAULT_MAX_TOKENS`]. Quem ainda
/// tem esse valor no arquivo não o escolheu: era o padrão.
const OLD_DEFAULT_MAX_TOKENS: u32 = 8192;

/// O mínimo para uma resposta, mesmo com a conversa cheia.
pub const MIN_ANSWER_TOKENS: u32 = 1024;

/// Folga entre o tamanho conhecido da conversa e o teto da resposta, para
/// mudanças depois da última medição (a resposta anterior inteira e o que o
/// usuário acabou de escrever).
const ANSWER_MARGIN: u64 = 4096;

fn default_max_tokens() -> u32 {
    DEFAULT_MAX_TOKENS
}

fn default_effort() -> String {
    "high".to_string()
}

/// O limite de resposta de fábrica mudou. Quem tem o antigo guardado não o
/// escolheu: passa para o de agora. Devolve se mudou.
fn use_new_default_limit(saved: bool, max_tokens: &mut u32) -> bool {
    if saved && *max_tokens == OLD_DEFAULT_MAX_TOKENS {
        *max_tokens = default_max_tokens();
        true
    } else {
        false
    }
}

/// Quanto a resposta pode ter: o limite escolhido, ou menos quando a janela do
/// modelo é conhecida e não comporta a conversa mais uma resposta inteira.
/// Nunca fica abaixo de [`MIN_ANSWER_TOKENS`]: com a conversa no limite, a
/// resposta já vai sair curta de qualquer jeito.
pub fn answer_limit(wanted: u32, window: Option<u64>, used: Option<u64>) -> u32 {
    let Some(window) = window else {
        return wanted;
    };
    let fits = u32::try_from(window).unwrap_or(wanted);
    let Some(used) = used else {
        return wanted.min(fits);
    };
    let room = u32::try_from(window.saturating_sub(used + ANSWER_MARGIN)).unwrap_or(0);
    wanted.min(fits).min(room.max(MIN_ANSWER_TOKENS))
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
            other_models: Vec::new(),
            active_other: None,
            context_window: None,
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
        let saved = fs::read_to_string(Self::path()).ok();
        let mut cfg = match &saved {
            Some(text) => serde_json::from_str(text).unwrap_or_default(),
            None => Config::default(),
        };
        if cfg.api_key.is_empty() {
            cfg.api_key = std::env::var("ZAI_API_KEY")
                .or_else(|_| std::env::var("ANTHROPIC_AUTH_TOKEN"))
                .unwrap_or_default();
        }
        // O limite de fábrica mudou: ver `use_new_default_limit`.
        if use_new_default_limit(saved.is_some(), &mut cfg.max_tokens) {
            let _ = cfg.save();
        }
        cfg
    }

    /// O teto de tokens para a próxima resposta: o que o usuário escolheu,
    /// diminuído quando a janela do modelo não comporta a conversa mais uma
    /// resposta inteira. `used` é o tamanho da conversa segundo a última
    /// resposta do modelo, quando já houve uma.
    pub fn answer_limit(&self, used: Option<u64>) -> u32 {
        let (window, used) = match self.other_model() {
            // No servidor local o teto é o contexto dele; o servidor para
            // sozinho quando a conversa enche.
            Some(model) if model.source.is_local() => (Some(u64::from(model.context)), None),
            // Dos outros serviços não se sabe a janela: o limite escolhido vai
            // inteiro, e o que o serviço recusar ele mesmo abaixa (ver os clientes).
            Some(_) => (None, used),
            None => (self.context_window(), used),
        };
        answer_limit(self.max_tokens, window, used)
    }

    /// O nível de raciocínio para mandar à API, ou `None` se o valor salvo não
    /// é um nível conhecido (aí o modelo usa o padrão dele).
    pub fn effort(&self) -> Option<&str> {
        EFFORT_LEVELS
            .iter()
            .find(|(value, _)| *value == self.effort.trim())
            .map(|(value, _)| *value)
    }

    /// O modelo adicionado que está em uso, se houver um ativo e guardado.
    pub fn other_model(&self) -> Option<&ExtraModel> {
        let id = self.active_other.as_deref()?;
        self.other_models.iter().find(|model| model.id == id)
    }

    /// Limite de contexto do modelo da Z.ai: o que o usuário definiu, senão o
    /// conhecido para o nome do modelo. `None` quando não se sabe.
    pub fn context_window(&self) -> Option<u64> {
        self.context_window
            .filter(|window| *window > 0)
            .or_else(|| known_context_window(&self.model))
    }

    /// Se o modelo da Z.ai está configurado (chave, endereço e modelo).
    pub fn cloud_ready(&self) -> bool {
        !self.api_key.trim().is_empty()
            && !self.model.trim().is_empty()
            && !self.base_url.trim().is_empty()
    }

    /// Nome do modelo em uso, como aparece na barra de status.
    pub fn active_label(&self) -> String {
        match self.other_model() {
            Some(local) if !local.label.trim().is_empty() => local.label.trim().to_string(),
            Some(local) => local.model.clone(),
            None => self.model.clone(),
        }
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

/// Se já dá para conversar: há um modelo local em uso, ou o modelo da Z.ai
/// está configurado.
pub fn is_ready(cfg: &Config) -> bool {
    cfg.other_model().is_some() || cfg.cloud_ready()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(id: &str) -> ExtraModel {
        ExtraModel {
            id: id.to_string(),
            label: "Modelo local".to_string(),
            base_url: "http://localhost:11434/v1".to_string(),
            model: "x:1b".to_string(),
            api_key: String::new(),
            tools: ToolsMode::Files,
            context: 8192,
            source: Source::Local,
        }
    }

    #[test]
    fn a_local_model_is_enough_to_start() {
        let mut cfg = Config::default();
        assert!(!is_ready(&cfg), "sem chave e sem modelo local não dá");
        cfg.other_models.push(local("a"));
        assert!(!is_ready(&cfg), "adicionado mas não escolhido");
        cfg.active_other = Some("a".to_string());
        assert!(is_ready(&cfg));
        assert_eq!(cfg.active_label(), "Modelo local");
        assert!(
            !cfg.cloud_ready(),
            "o uso do plano depende da chave da Z.ai"
        );

        // Um id que não existe mais volta ao modelo da Z.ai.
        cfg.active_other = Some("removido".to_string());
        assert!(cfg.other_model().is_none());
        assert!(!is_ready(&cfg));
        assert_eq!(cfg.active_label(), "glm-5.4");
    }

    #[test]
    fn the_old_factory_limit_moves_to_the_new_one() {
        assert!(DEFAULT_MAX_TOKENS > OLD_DEFAULT_MAX_TOKENS);
        // Quem tem o limite de fábrica antigo guardado não o escolheu.
        let mut limit = OLD_DEFAULT_MAX_TOKENS;
        assert!(use_new_default_limit(true, &mut limit));
        assert_eq!(limit, DEFAULT_MAX_TOKENS);
        // Sem arquivo salvo, o padrão de agora já vale: nada a mudar.
        let mut fresh = OLD_DEFAULT_MAX_TOKENS;
        assert!(!use_new_default_limit(false, &mut fresh));
        // Limite que o usuário escolheu fica como está.
        let mut chosen = OLD_DEFAULT_MAX_TOKENS + 1;
        assert!(!use_new_default_limit(true, &mut chosen));
        assert_eq!(chosen, OLD_DEFAULT_MAX_TOKENS + 1);
        let mut small = 4096;
        assert!(!use_new_default_limit(true, &mut small));
        assert_eq!(small, 4096);
    }

    #[test]
    fn the_limit_of_an_answer_shrinks_when_the_window_is_almost_full() {
        // Janela desconhecida (outros serviços): o limite escolhido vai inteiro.
        assert_eq!(answer_limit(65_536, None, Some(10_000)), 65_536);
        // Janela com folga: o limite escolhido.
        assert_eq!(answer_limit(65_536, Some(200_000), Some(20_000)), 65_536);
        // Quase no fim da janela: só o que cabe, menos a margem.
        assert_eq!(answer_limit(65_536, Some(200_000), Some(150_000)), 45_904);
        assert_eq!(answer_limit(65_536, Some(200_000), Some(191_808)), 4_096);
        // Sem espaço para a margem: nunca abaixo do mínimo.
        assert_eq!(
            answer_limit(65_536, Some(200_000), Some(195_904)),
            MIN_ANSWER_TOKENS
        );
        assert_eq!(
            answer_limit(65_536, Some(200_000), Some(199_500)),
            MIN_ANSWER_TOKENS
        );
        // Sem medição da conversa ainda: a primeira mensagem, ou um servidor
        // local (cuja janela é o próprio contexto).
        assert_eq!(answer_limit(65_536, Some(1_000_000), None), 65_536);
        assert_eq!(answer_limit(65_536, Some(8_192), None), 8_192);
    }

    /// O limite, com a janela do modelo que está em uso.
    #[test]
    fn the_limit_follows_the_model_in_use() {
        let mut cfg = Config {
            max_tokens: 65_536,
            ..Config::default()
        };
        assert_eq!(cfg.model, "glm-5.4");
        assert_eq!(cfg.answer_limit(Some(950_000)), 45_904);
        cfg.model = "glm-5.1".to_string();
        assert_eq!(cfg.answer_limit(Some(150_000)), 45_904);
        cfg.context_window = Some(50_000);
        assert_eq!(cfg.answer_limit(Some(20_000)), 25_904);
        // Modelo local: a janela é o contexto dele, sem medição.
        cfg.other_models.push(local("a"));
        cfg.active_other = Some("a".to_string());
        assert_eq!(cfg.answer_limit(Some(7_000)), 8_192);
        // Outro serviço: não se sabe a janela.
        cfg.other_models[0].source = Source::OpenAi;
        assert_eq!(cfg.answer_limit(Some(7_000)), 65_536);
    }

    #[test]
    fn an_older_config_file_keeps_working() {
        let cfg: Config = serde_json::from_str(r#"{"api_key":"k","model":"glm-5.4"}"#).unwrap();
        assert!(cfg.other_models.is_empty());
        assert_eq!(cfg.active_other, None);
        assert_eq!(cfg.effort, "high");
        // Arquivo sem os campos novos de um modelo local.
        let saved: ExtraModel = serde_json::from_str(
            r#"{"id":"a","label":"x","base_url":"http://h/v1","model":"x:1b"}"#,
        )
        .unwrap();
        assert_eq!(saved.tools, ToolsMode::Files);
        assert_eq!(saved.api_key, "");
        assert_eq!(saved.context, 8192);
        assert_eq!(saved.source, Source::Local, "o que não tem origem é local");
        let fresh: ExtraModel =
            serde_json::from_str(r#"{"label":"x","base_url":"h","model":"x"}"#).unwrap();
        assert!(!fresh.id.is_empty(), "o identificador é criado sozinho");
    }

    #[test]
    fn the_saved_file_keeps_its_old_names() {
        // O arquivo que já existe no computador do usuário continua valendo.
        let cfg: Config = serde_json::from_str(
            r#"{"api_key":"k","model":"glm-5.4","local_models":[{"id":"a1","label":"x",
               "base_url":"https://api.openai.com/v1","model":"gpt-x","api_key":"sk-1",
               "source":"openai"}],"active_local":"a1"}"#,
        )
        .unwrap();
        let model = cfg.other_model().expect("o modelo adicionado está em uso");
        assert_eq!(model.source, Source::OpenAi);
        assert_eq!(model.api_key, "sk-1");
        assert!(
            model.tools == ToolsMode::Files,
            "o padrão de ferramentas vem do campo"
        );

        // E volta a ser escrito com os mesmos nomes.
        let saved = serde_json::to_value(&cfg).unwrap();
        assert!(saved.get("local_models").is_some());
        assert!(saved.get("active_local").is_some());
        assert!(saved.get("other_models").is_none());
        assert_eq!(saved["local_models"][0]["source"], "openai");

        let claude: Source = serde_json::from_str("\"anthropic\"").unwrap();
        assert_eq!(claude, Source::Anthropic);
        assert!(!claude.is_local());
        assert!(Source::Local.is_local());
    }

    #[test]
    fn the_tool_mode_is_written_in_words() {
        let all: ExtraModel = serde_json::from_str(
            r#"{"id":"a","label":"x","base_url":"h","model":"x","tools":"all"}"#,
        )
        .unwrap();
        assert_eq!(all.tools, ToolsMode::All);
        let saved = serde_json::to_value(&all).unwrap();
        assert_eq!(saved["tools"], "all");
        assert_eq!(ToolsMode::None.name(), "Sem ferramentas");
    }

    #[test]
    fn the_context_window_comes_from_the_model_name() {
        assert_eq!(known_context_window("glm-5.4"), Some(1_000_000));
        assert_eq!(known_context_window(" GLM-5.1 "), Some(200_000));
        assert_eq!(known_context_window("glm-4.5-air"), Some(128_000));
        assert_eq!(known_context_window("glm-4.6"), Some(200_000));
        assert_eq!(known_context_window("modelo-desconhecido"), None);

        let mut cfg = Config::default();
        assert_eq!(cfg.context_window(), Some(1_000_000), "glm-5.4 é o padrão");
        cfg.model = "outro".to_string();
        assert_eq!(
            cfg.context_window(),
            None,
            "sem limite conhecido, não há aviso"
        );
        // O que o usuário definiu vale mais que o nome; zero é como se não tivesse.
        cfg.context_window = Some(32_000);
        assert_eq!(cfg.context_window(), Some(32_000));
        cfg.model = "glm-5.4".to_string();
        assert_eq!(cfg.context_window(), Some(32_000));
        cfg.context_window = Some(0);
        assert_eq!(cfg.context_window(), Some(1_000_000));
        // Arquivo antigo, sem o campo.
        let old: Config = serde_json::from_str(r#"{"api_key":"k","model":"glm-5.1"}"#).unwrap();
        assert_eq!(old.context_window(), Some(200_000));
    }
}

#[allow(dead_code)]
pub fn exists(path: &Path) -> bool {
    path.exists()
}
