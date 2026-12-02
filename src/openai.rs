//! Cliente para servidores compatíveis com a API de chat da OpenAI, que é o
//! formato entendido pelo Ollama, pelo LM Studio e pelo llama.cpp. É por ele
//! que o aplicativo conversa com modelos locais.

use crate::api::{parse_tool_input, Outcome, StreamEvent};
use crate::config::ToolsMode;
use crate::model::{Block, Role, Turn, Usage};
use crate::sse;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerKind {
    Ollama,
    LmStudio,
    LlamaCpp,
}

impl ServerKind {
    pub fn name(self) -> &'static str {
        match self {
            ServerKind::Ollama => "Ollama",
            ServerKind::LmStudio => "LM Studio",
            ServerKind::LlamaCpp => "llama.cpp",
        }
    }
}

/// Um servidor conhecido e o endereço em que ele atende por padrão.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerPreset {
    pub name: &'static str,
    pub kind: ServerKind,
    pub address: &'static str,
}

/// Os servidores mais comuns, na ordem em que o aplicativo os procura.
pub const KNOWN_SERVERS: [ServerPreset; 3] = [
    ServerPreset {
        name: "Ollama",
        kind: ServerKind::Ollama,
        address: "http://localhost:11434/v1",
    },
    ServerPreset {
        name: "LM Studio",
        kind: ServerKind::LmStudio,
        address: "http://localhost:1234/v1",
    },
    ServerPreset {
        name: "llama.cpp",
        kind: ServerKind::LlamaCpp,
        address: "http://localhost:8080/v1",
    },
];

/// O que o aplicativo descobriu sobre um servidor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub kind: ServerKind,
    pub version: Option<String>,
}

/// Um modelo oferecido pelo servidor.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedModel {
    pub id: String,
    /// Tamanho no disco, quando o servidor informa.
    pub bytes: Option<u64>,
    /// Detalhes do modelo (tamanho dos parâmetros, quantização), quando há.
    pub detail: Option<String>,
    /// Se o servidor declara que o modelo sabe chamar ferramentas.
    pub tools: Option<bool>,
    /// Tamanho dos parâmetros, em bilhões, quando dá para saber.
    pub parameters: Option<f32>,
}

/// O que um servidor tem a oferecer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Probe {
    pub server: Option<Server>,
    pub models: Vec<ListedModel>,
}

/// Modelos pequenos oferecidos para download, do menor para o maior. Os
/// tamanhos são os da biblioteca do Ollama.
pub struct SmallModel {
    pub tag: &'static str,
    pub name: &'static str,
    /// Tamanho do download em megabytes.
    pub mb: u64,
    pub note: &'static str,
    /// Quanto das ferramentas o modelo recebe por padrão.
    pub tools: ToolsMode,
}

pub const SMALL_MODELS: [SmallModel; 9] = [
    SmallModel {
        tag: "qwen2.5:0.5b",
        name: "Qwen 2.5 0.5B",
        mb: 397,
        note: "O mais leve. Erra bastante em conhecimento geral.",
        tools: ToolsMode::Files,
    },
    SmallModel {
        tag: "qwen3:0.6b",
        name: "Qwen 3 0.6B",
        mb: 522,
        note: "Pensa antes de responder.",
        tools: ToolsMode::Files,
    },
    SmallModel {
        tag: "gemma3:1b",
        name: "Gemma 3 1B",
        mb: 806,
        note: "Pequeno e rápido.",
        tools: ToolsMode::Files,
    },
    SmallModel {
        tag: "qwen2.5:1.5b",
        name: "Qwen 2.5 1.5B",
        mb: 986,
        note: "Bom equilíbrio entre tamanho e qualidade.",
        tools: ToolsMode::Files,
    },
    SmallModel {
        tag: "deepseek-r1:1.5b",
        name: "DeepSeek R1 1.5B",
        mb: 1118,
        note: "Raciocina bastante. Mais lento. Não usa as ferramentas.",
        tools: ToolsMode::None,
    },
    SmallModel {
        tag: "llama3.2:1b",
        name: "Llama 3.2 1B",
        mb: 1321,
        note: "Pequeno e rápido.",
        tools: ToolsMode::Files,
    },
    SmallModel {
        tag: "qwen3:1.7b",
        name: "Qwen 3 1.7B",
        mb: 1359,
        note: "Pensa antes de responder.",
        tools: ToolsMode::Files,
    },
    SmallModel {
        tag: "granite3.3:2b",
        name: "Granite 3.3 2B",
        mb: 1546,
        note: "Segue bem as instruções.",
        tools: ToolsMode::Files,
    },
    SmallModel {
        tag: "qwen2.5:3b",
        name: "Qwen 2.5 3B",
        mb: 1930,
        note: "O melhor da lista com as ferramentas. Precisa de mais memória.",
        tools: ToolsMode::Files,
    },
];

/// Completa o endereço digitado: `localhost:11434` vira
/// `http://localhost:11434/v1`, e sobras de barra no fim somem.
pub fn normalize_base_url(input: &str) -> String {
    let mut url = input.trim().trim_end_matches('/').to_string();
    if url.is_empty() {
        return url;
    }
    if !url.contains("://") {
        url = format!("http://{url}");
    }
    let after_scheme = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
    if !after_scheme.contains('/') {
        url.push_str("/v1");
    }
    url
}

/// Só a origem do endereço (esquema, servidor e porta), sem o caminho.
pub fn origin_of(base_url: &str) -> String {
    let base = normalize_base_url(base_url);
    let (scheme, rest) = base.split_once("://").unwrap_or(("", base.as_str()));
    let host = rest.split('/').next().unwrap_or(rest);
    if scheme.is_empty() {
        host.to_string()
    } else {
        format!("{scheme}://{host}")
    }
}

/// Tamanho em linguagem natural, nas mesmas unidades do Ollama: "986 MB",
/// "1,9 GB".
pub fn size_text(bytes: u64) -> String {
    const MB: u64 = 1000 * 1000;
    const GB: u64 = 1000 * MB;
    if bytes >= GB {
        // Uma casa decimal, arredondada: 1,996 GB aparece como 2,0 GB.
        let tenths = ((bytes % GB) * 10 + GB / 2) / GB;
        let (whole, tenths) = if tenths == 10 {
            (bytes / GB + 1, 0)
        } else {
            (bytes / GB, tenths)
        };
        format!("{whole},{tenths} GB")
    } else {
        format!("{} MB", (bytes + MB / 2) / MB)
    }
}

/// Temperatura pedida aos modelos pequenos que rodam no próprio computador. Em
/// testes com eles, as chamadas de ferramenta acertaram bem mais com esse
/// valor baixo do que com o padrão dos servidores (0,7).
pub const TEMPERATURE: f32 = 0.2;

/// O cliente de rede, com o limite de espera de cada leitura.
fn agent(quiet: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(quiet)
        .build()
}

/// Cliente de um serviço com a API de chat da OpenAI: os servidores locais
/// (Ollama, LM Studio, llama.cpp) e serviços como OpenAI, Gemini, DeepSeek,
/// Groq, Mistral e OpenRouter.
pub struct Client {
    agent: ureq::Agent,
    base_url: String,
    api_key: Option<String>,
    model: String,
    /// O teto de tokens pedido ao serviço. Baixa sozinho quando o serviço o
    /// recusa (cada modelo tem o seu), e fica para as chamadas seguintes.
    max_tokens: AtomicU32,
    /// Tamanho do contexto, quando o servidor aceita pedi-lo a cada chamada.
    /// Só o Ollama aceita; por isso só os modelos locais o têm.
    context: Option<u32>,
    /// Se o servidor é o Ollama. Só se verifica nos endereços locais, uma vez.
    native: std::sync::OnceLock<bool>,
    /// Quanto tempo o servidor pode ficar em silêncio numa resposta (ver
    /// `api::QUIET_LIMIT`).
    quiet: Duration,
}

impl Client {
    pub fn new(base_url: &str, api_key: &str, model: &str, max_tokens: u32) -> Self {
        let api_key = api_key.trim();
        let quiet = if crate::api::is_local_address(base_url) {
            crate::api::QUIET_LIMIT_LOCAL
        } else {
            crate::api::QUIET_LIMIT
        };
        Client {
            agent: agent(quiet),
            base_url: normalize_base_url(base_url),
            api_key: (!api_key.is_empty()).then(|| api_key.to_string()),
            model: model.trim().to_string(),
            max_tokens: AtomicU32::new(max_tokens),
            context: None,
            native: std::sync::OnceLock::new(),
            quiet,
        }
    }

    /// Servidor no próprio computador: pode ser o Ollama, que aceita o
    /// contexto pedido em cada chamada, e trabalha melhor com respostas mais
    /// determinísticas.
    pub fn local(mut self, context: u32) -> Self {
        self.context = Some(context);
        if self.quiet != crate::api::QUIET_LIMIT_LOCAL {
            self.quiet = crate::api::QUIET_LIMIT_LOCAL;
            self.agent = agent(self.quiet);
        }
        self
    }

    /// Muda quanto tempo o servidor pode ficar em silêncio. Os testes usam.
    #[cfg(test)]
    pub(crate) fn with_quiet_limit(mut self, quiet: Duration) -> Self {
        self.agent = agent(quiet);
        self.quiet = quiet;
        self
    }

    pub(crate) fn quiet_limit(&self) -> Duration {
        self.quiet
    }

    fn is_local(&self) -> bool {
        self.context.is_some()
    }

    /// Se a conversa com este servidor vai pela API própria do Ollama.
    fn uses_native_api(&self) -> bool {
        self.context.is_some()
            && *self
                .native
                .get_or_init(|| ollama_version(&origin_of(&self.base_url)).is_some())
    }

    /// Manda o pedido e traduz os erros mais comuns.
    fn post(&self, body: &Value) -> Result<ureq::Response, String> {
        let mut request = self
            .agent
            .post(&format!("{}/chat/completions", self.base_url))
            .set("Content-Type", "application/json")
            .set("Accept", "text/event-stream");
        if let Some(key) = &self.api_key {
            request = request.set("Authorization", &format!("Bearer {key}"));
        }
        match request.send_string(&body.to_string()) {
            Ok(response) => Ok(response),
            Err(ureq::Error::Status(code, response)) => {
                let text = response.into_string().unwrap_or_default();
                let detail = crate::api::describe_error(&text);
                Err(if crate::api::is_key_problem(code, &detail) {
                    crate::api::key_refused(&detail)
                } else {
                    format!("HTTP {code}: {detail}")
                })
            }
            Err(ureq::Error::Transport(t)) => {
                // O erro do ureq fala em "queda da internet", o que confunde
                // quando o problema é um servidor local fechado.
                Err(if self.is_local() {
                    format!(
                        "Ninguém respondeu em {}. Confira se o servidor de modelos (Ollama, LM Studio…) \
                         está aberto e se o endereço está certo.",
                        self.base_url
                    )
                } else if crate::api::connection_dropped(&t) {
                    format!("A conexão com {} caiu: {t}", self.base_url)
                } else {
                    format!(
                        "Não consegui falar com {}. Confira a conexão com a internet e se o \
                         endereço está certo.",
                        self.base_url
                    )
                })
            }
        }
    }

    /// Faz uma chamada com streaming. O retorno de `on_event` controla o fluxo:
    /// `false` significa que o usuário pediu para parar.
    pub fn stream(
        &self,
        system: &str,
        messages: &[Turn],
        tools: &[Value],
        on_event: &mut dyn FnMut(StreamEvent) -> bool,
    ) -> Result<Outcome, String> {
        // O Ollama tem uma API própria, que deixa pedir o contexto de que a
        // conversa precisa. Com ele, a conversa vai por ela.
        let origin = origin_of(&self.base_url);
        if self.uses_native_api() {
            return crate::ollama::stream(
                &origin,
                &self.model,
                self.context.unwrap_or(crate::ollama::DEFAULT_CONTEXT),
                self.max_tokens.load(Ordering::Relaxed),
                TEMPERATURE,
                self.quiet,
                system,
                messages,
                &to_openai_tools(tools),
                on_event,
            );
        }
        let mut body = json!({
            "model": self.model,
            "messages": to_openai_messages(system, messages),
            "stream": true,
            // Pede para o uso de tokens vir no fim do fluxo.
            "stream_options": { "include_usage": true },
        });
        if self.is_local() {
            body["temperature"] = json!(TEMPERATURE);
        }
        if !tools.is_empty() {
            body["tools"] = Value::Array(to_openai_tools(tools));
        }
        // O teto de tokens, que cada serviço trata de um jeito. Os modelos
        // mais novos da OpenAI não aceitam `max_tokens`: pedem
        // `max_completion_tokens`. E cada modelo tem um teto máximo: quando o
        // serviço recusa o pedido, tenta com metade e guarda o que ele aceitar.
        let mut limit = self.max_tokens.load(Ordering::Relaxed);
        let mut renamed = false;
        let response = loop {
            let parameter = if renamed {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            if let Some(object) = body.as_object_mut() {
                object.remove("max_tokens");
                object.remove("max_completion_tokens");
                object.insert(parameter.to_string(), json!(limit));
            }
            // Para diagnosticar a conversa com o servidor: com a variável de ambiente
            // GLM_DESKTOP_DEBUG_LOCAL=<arquivo>, cada pedido é guardado nesse arquivo.
            if let Some(path) = std::env::var_os("GLM_DESKTOP_DEBUG_LOCAL") {
                let _ = std::fs::write(&path, body.to_string());
            }
            match self.post(&body) {
                Ok(response) => break response,
                Err(message) if !renamed && message.contains("max_completion_tokens") => {
                    renamed = true;
                }
                Err(message) if crate::api::limit_refused(&message) => {
                    let Some(lower) = crate::api::smaller_limit(limit) else {
                        return Err(message);
                    };
                    limit = lower;
                    self.max_tokens.store(limit, Ordering::Relaxed);
                }
                Err(message) => return Err(message),
            }
        };

        let mut reader = sse::reader(response.into_reader());
        let mut acc = Accumulator::default();
        let started = Instant::now();
        // O raciocínio termina quando começa o texto ou a chamada de ferramenta.
        let mut thought_for: Option<Duration> = None;
        let mut saw_reasoning = false;
        let mut cancelled = false;
        // O servidor disse que a resposta acabou.
        let mut saw_end = false;
        // O começo de uma chamada de ferramenta é avisado uma vez só.
        let mut told_call = false;
        loop {
            let event = match sse::read_event(&mut reader) {
                Ok(Some(event)) => event,
                Ok(None) => break,
                Err(e) => return Err(crate::api::read_failed(&e)),
            };
            if event.data.trim() == "[DONE]" {
                saw_end = true;
                break;
            }
            let Ok(chunk) = serde_json::from_str::<Value>(&event.data) else {
                continue;
            };
            // Alguns servidores avisam de um erro no meio do fluxo.
            if chunk.get("error").is_some() {
                return Err(crate::api::describe_error(&event.data));
            }
            for delta in acc.absorb(&chunk) {
                let go_on = match delta {
                    Delta::ToolCall => {
                        thought_for.get_or_insert_with(|| started.elapsed());
                        if std::mem::replace(&mut told_call, true) {
                            true
                        } else {
                            on_event(StreamEvent::ToolCall)
                        }
                    }
                    Delta::Text(text) => {
                        thought_for.get_or_insert_with(|| started.elapsed());
                        on_event(StreamEvent::Text(&text))
                    }
                    Delta::Thinking(text) => {
                        saw_reasoning = true;
                        on_event(StreamEvent::Thinking(&text))
                    }
                };
                if !go_on {
                    cancelled = true;
                }
            }
            if cancelled {
                break;
            }
        }
        // A resposta sempre termina com o motivo de parar (ou com o fim do
        // fluxo). Se a conexão se fechou antes disso, ela caiu no meio.
        if !cancelled && acc.finish.is_none() && !saw_end {
            return Err(crate::api::CUT_SHORT.to_string());
        }

        let mut outcome = acc.finish();
        outcome.thinking_ms = saw_reasoning
            .then(|| thought_for.unwrap_or_else(|| started.elapsed()).as_millis() as u64);
        Ok(outcome)
    }
}

/// Ferramentas no formato da API Messages viram funções da API de chat.
pub fn to_openai_tools(tools: &[Value]) -> Vec<Value> {
    tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "function": {
                    "name": tool["name"],
                    "description": tool["description"],
                    "parameters": tool["input_schema"],
                }
            })
        })
        .collect()
}

/// Turnos da conversa viram mensagens da API de chat. O raciocínio do modelo
/// não vai, porque esse formato não o aceita.
pub fn to_openai_messages(system: &str, turns: &[Turn]) -> Vec<Value> {
    let mut out = vec![json!({ "role": "system", "content": system })];
    for turn in turns {
        match turn.role {
            Role::User => {
                // Cada resultado de ferramenta vira uma mensagem própria.
                let mut text = String::new();
                let mut images = Vec::new();
                for block in &turn.content {
                    match block {
                        Block::ToolResult {
                            tool_use_id,
                            content,
                            is_error,
                        } => out.push(json!({
                            "role": "tool",
                            "tool_call_id": tool_use_id,
                            // Nesse formato o resultado não tem marca de erro;
                            // o aviso vai dentro do texto.
                            "content": if *is_error { format!("Erro: {content}") } else { content.clone() },
                        })),
                        Block::Text { text: part } => text.push_str(part),
                        // A imagem vai como um endereço de dados.
                        Block::Image { media_type, data, .. } => images.push(json!({
                            "type": "image_url",
                            "image_url": {"url": format!("data:{media_type};base64,{data}")},
                        })),
                        _ => {}
                    }
                }
                if images.is_empty() {
                    if !text.trim().is_empty() {
                        out.push(json!({ "role": "user", "content": text }));
                    }
                } else {
                    // Com imagem, o conteúdo é uma lista de partes.
                    let mut parts = Vec::new();
                    if !text.trim().is_empty() {
                        parts.push(json!({ "type": "text", "text": text }));
                    }
                    parts.extend(images);
                    out.push(json!({ "role": "user", "content": parts }));
                }
            }
            Role::Assistant => {
                let mut content = String::new();
                for block in &turn.content {
                    if let Block::Text { text } = block {
                        content.push_str(text);
                    }
                }
                let calls: Vec<Value> = turn
                    .tool_calls()
                    .into_iter()
                    .map(|(id, name, input)| {
                        json!({
                            "id": id,
                            "type": "function",
                            "function": { "name": name, "arguments": input.to_string() },
                        })
                    })
                    .collect();
                // Um turno sem texto e sem chamadas não tem o que reenviar.
                if calls.is_empty() && content.trim().is_empty() {
                    continue;
                }
                let mut message = json!({
                    "role": "assistant",
                    "content": if content.is_empty() { Value::Null } else { Value::String(content) },
                });
                if !calls.is_empty() {
                    message["tool_calls"] = Value::Array(calls);
                }
                out.push(message);
            }
        }
    }
    out
}

/// O que já chegou da resposta, montado pedaço por pedaço.
#[derive(Debug, Default)]
struct Accumulator {
    text: String,
    reasoning: String,
    calls: BTreeMap<usize, PartialCall>,
    finish: Option<String>,
    usage: Usage,
}

#[derive(Debug, Default)]
struct PartialCall {
    id: Option<String>,
    name: String,
    arguments: String,
}

/// Texto novo a mostrar na hora.
enum Delta {
    Text(String),
    Thinking(String),
    ToolCall,
}

impl Accumulator {
    fn absorb(&mut self, chunk: &Value) -> Vec<Delta> {
        let mut out = Vec::new();
        // O uso de tokens costuma vir num pedaço final, sem `choices`.
        if let Some(usage) = chunk.get("usage").filter(|usage| usage.is_object()) {
            merge_usage(&mut self.usage, usage);
        }
        let Some(choices) = chunk["choices"].as_array() else {
            return out;
        };
        for choice in choices {
            if let Some(reason) = choice["finish_reason"].as_str() {
                self.finish = Some(reason.to_string());
            }
            let delta = &choice["delta"];
            // O raciocínio vem em `reasoning` (Ollama) ou `reasoning_content`
            // (LM Studio, vLLM e outros).
            for key in ["reasoning", "reasoning_content"] {
                if let Some(part) = delta[key].as_str() {
                    if !part.is_empty() {
                        self.reasoning.push_str(part);
                        out.push(Delta::Thinking(part.to_string()));
                    }
                }
            }
            match &delta["content"] {
                Value::String(part) if !part.is_empty() => {
                    self.text.push_str(part);
                    out.push(Delta::Text(part.clone()));
                }
                Value::String(_) => {}
                // Alguns servidores mandam o texto em partes.
                Value::Array(parts) => {
                    for part in parts {
                        if let Some(text) = part["text"].as_str() {
                            if !text.is_empty() {
                                self.text.push_str(text);
                                out.push(Delta::Text(text.to_string()));
                            }
                        }
                    }
                }
                _ => {}
            }
            if let Some(calls) = delta["tool_calls"].as_array() {
                for call in calls {
                    let index = call["index"].as_u64().unwrap_or(0) as usize;
                    let slot = self.calls.entry(index).or_default();
                    if let Some(id) = call["id"].as_str() {
                        if !id.is_empty() {
                            slot.id = Some(id.to_string());
                        }
                    }
                    // O nome pode vir inteiro ou em pedaços.
                    if let Some(name) = call["function"]["name"].as_str() {
                        slot.name.push_str(name);
                    }
                    if let Some(arguments) = call["function"]["arguments"].as_str() {
                        slot.arguments.push_str(arguments);
                    }
                    out.push(Delta::ToolCall);
                }
            }
        }
        out
    }

    fn finish(self) -> Outcome {
        let mut blocks = Vec::new();
        if !self.reasoning.trim().is_empty() {
            blocks.push(Block::Thinking {
                thinking: self.reasoning,
                signature: None,
            });
        }
        if !self.text.trim().is_empty() {
            blocks.push(Block::Text { text: self.text });
        }
        for (_, call) in self.calls {
            let id = call
                .id
                .unwrap_or_else(|| format!("call_{}", crate::model::new_id()));
            blocks.push(Block::ToolUse {
                id,
                name: call.name,
                input: parse_tool_input(&call.arguments),
            });
        }
        let stop_reason = match self.finish.as_deref() {
            // Nomes do formato da API Messages, que é o que o agente conhece.
            Some("tool_calls") => Some("tool_use".to_string()),
            Some("length") => Some("max_tokens".to_string()),
            Some("content_filter") => Some("refusal".to_string()),
            Some(_) => Some("end_turn".to_string()),
            None => None,
        };
        Outcome {
            blocks,
            stop_reason,
            usage: self.usage,
            thinking_ms: None,
        }
    }
}

fn merge_usage(usage: &mut Usage, value: &Value) {
    if let Some(n) = value["prompt_tokens"].as_u64() {
        usage.input_tokens = usage.input_tokens.max(n);
    }
    if let Some(n) = value["completion_tokens"].as_u64() {
        usage.output_tokens = usage.output_tokens.max(n);
    }
}

/// A versão do Ollama instalada, quando o servidor deste endereço é o Ollama.
pub fn ollama_version(origin: &str) -> Option<String> {
    // Endereço fechado demora a recusar a conexão no Windows; o limite curto
    // evita esperar quando não há nada rodando ali.
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout(Duration::from_secs(4))
        .build();
    let value = get_json(&agent, &format!("{origin}/api/version"), "").ok()?;
    value["version"].as_str().map(String::from)
}

/// Lê os modelos de um servidor. `address` pode estar incompleto.
pub fn probe(address: &str, api_key: &str) -> Result<Probe, String> {
    let base = normalize_base_url(address);
    if base == "http://" || base.is_empty() {
        return Err("Digite o endereço do servidor.".to_string());
    }
    let origin = origin_of(&base);
    // Endereço fechado demora a recusar a conexão no Windows; o limite curto
    // evita esperar quando não há nada rodando ali.
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout(Duration::from_secs(8))
        .build();
    // O Ollama tem endereços próprios, com mais informação sobre os modelos.
    let server = ollama_version(&origin).map(|version| Server {
        kind: ServerKind::Ollama,
        version: Some(version),
    });
    let listed = get_json(&agent, &format!("{base}/models"), api_key).map_err(|message| {
        if message.is_empty() {
            format!(
                "Ninguém respondeu em {base}. Confira se o servidor de modelos está aberto e se o \
                 endereço está certo."
            )
        } else {
            message
        }
    })?;
    let mut models = Vec::new();
    if server.is_some() {
        if let Ok(tags) = get_json(&agent, &format!("{origin}/api/tags"), "") {
            models = parse_tags(&tags);
        }
    }
    // O que só a lista genérica conhece (LM Studio, llama.cpp…).
    for entry in listed["data"].as_array().into_iter().flatten() {
        let Some(id) = entry["id"].as_str() else {
            continue;
        };
        if !models.iter().any(|model| model.id == id) {
            models.push(ListedModel {
                id: id.to_string(),
                bytes: entry
                    .get("bytes")
                    .or_else(|| entry.get("size"))
                    .and_then(Value::as_u64),
                detail: None,
                tools: None,
                parameters: parameters_in_name(id),
            });
        }
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(Probe { server, models })
}

/// Lê um endereço de cada vez e devolve o primeiro que responde, com o
/// endereço dele.
pub fn find_server() -> Option<(String, Probe)> {
    KNOWN_SERVERS.iter().find_map(|preset| {
        probe(preset.address, "")
            .ok()
            .map(|probe| (preset.address.to_string(), probe))
    })
}

fn get_json(agent: &ureq::Agent, url: &str, api_key: &str) -> Result<Value, String> {
    let mut request = agent.get(url).set("Accept", "application/json");
    if !api_key.trim().is_empty() {
        request = request.set("Authorization", &format!("Bearer {}", api_key.trim()));
    }
    match request.call() {
        Ok(response) => {
            let text = response
                .into_string()
                .map_err(|e| format!("Não consegui ler a resposta do servidor: {e}"))?;
            serde_json::from_str(&text)
                .map_err(|e| format!("A resposta do servidor não é JSON: {e}"))
        }
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            Err(format!(
                "HTTP {code}: {}",
                crate::api::describe_error(&text)
            ))
        }
        Err(ureq::Error::Transport(_)) => Err(String::new()),
    }
}

/// Modelos instalados no Ollama, como listados por `/api/tags`.
fn parse_tags(tags: &Value) -> Vec<ListedModel> {
    tags["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let details = &entry["details"];
            let detail = [
                details["parameter_size"].as_str(),
                details["quantization_level"].as_str(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            Some(ListedModel {
                id: entry["name"].as_str()?.to_string(),
                bytes: entry["size"].as_u64(),
                detail: (!detail.is_empty()).then_some(detail),
                tools: Some(
                    entry["capabilities"]
                        .as_array()
                        .is_some_and(|list| list.iter().any(|c| c.as_str() == Some("tools"))),
                ),
                parameters: parameters_of(details["parameter_size"].as_str()),
            })
        })
        .collect()
}

/// Tamanho dos parâmetros, em bilhões, a partir de um texto como "494.03M",
/// "1.5B" ou "7B".
fn parameters_of(text: Option<&str>) -> Option<f32> {
    let text = text?.trim();
    let digits: String = text
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let number: f32 = digits.parse().ok()?;
    let rest = text[digits.len()..].trim();
    // Milhões entram como fração de bilhão: "494.03M" é 0,494 bilhão.
    Some(if rest.eq_ignore_ascii_case("m") {
        number / 1000.0
    } else {
        number
    })
}

/// Tamanho dos parâmetros que o nome do modelo traz ("1.5B", "7b"), em
/// bilhões. Serve para os servidores que não contam o tamanho.
fn parameters_in_name(id: &str) -> Option<f32> {
    let lower = id.to_lowercase();
    for (at, _) in lower.match_indices('b') {
        let before_digit = lower[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_digit());
        if !before_digit {
            continue;
        }
        let start = lower[..at]
            .rfind(|c: char| !c.is_ascii_digit() && c != '.')
            .map_or(0, |position| position + 1);
        if let Ok(number) = lower[start..at].parse::<f32>() {
            return Some(number);
        }
    }
    None
}

/// Aviso com que um download cancelado termina.
pub const PULL_CANCELLED: &str = "download cancelado";

/// Como vai um download de modelo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullProgress {
    /// De 0 a 100, quando o servidor já sabe o tamanho total.
    pub percent: Option<u8>,
    pub status: String,
}

/// Baixa um modelo no Ollama. `on_progress` recebe o andamento; a cada pedaço
/// o cancelamento é conferido. Só o Ollama tem este endereço.
pub fn pull(
    origin: &str,
    model: &str,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(PullProgress),
) -> Result<(), String> {
    let url = format!("{origin}/api/pull");
    let body = json!({ "model": model, "stream": true });
    let response = match ureq::post(&url)
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
    {
        Ok(response) => response,
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            return Err(format!(
                "HTTP {code}: {}",
                crate::api::describe_error(&text)
            ));
        }
        Err(ureq::Error::Transport(_)) => {
            return Err("Não consegui falar com o servidor.".to_string())
        }
    };
    let reader = BufReader::new(response.into_reader());
    let mut tally = PullTally::default();
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            return Err(PULL_CANCELLED.to_string());
        }
        let line = line.map_err(|e| format!("A conexão caiu no meio do download: {e}"))?;
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(error) = value["error"].as_str() {
            return Err(error.to_string());
        }
        let progress = tally.absorb(&value);
        let done = progress.status == "success";
        on_progress(progress);
        if done {
            return Ok(());
        }
    }
    Err("O servidor fechou a conexão antes de terminar o download.".to_string())
}

/// Soma o que já baixou de cada camada do modelo.
#[derive(Debug, Default)]
struct PullTally {
    layers: HashMap<String, (u64, u64)>,
}

impl PullTally {
    fn absorb(&mut self, line: &Value) -> PullProgress {
        if let (Some(digest), Some(total)) = (line["digest"].as_str(), line["total"].as_u64()) {
            let done = line["completed"].as_u64().unwrap_or(0);
            self.layers.insert(digest.to_string(), (total, done));
        }
        let (total, done) = self
            .layers
            .values()
            .fold((0u64, 0u64), |(total, done), (t, d)| {
                (total.saturating_add(*t), done.saturating_add(*d))
            });
        let percent = (total > 0).then(|| (done.saturating_mul(100) / total).min(100) as u8);
        PullProgress {
            percent,
            status: line["status"].as_str().unwrap_or_default().to_string(),
        }
    }
}

/// Nome curto de onde o servidor está: "Ollama" para o endereço padrão dele,
/// senão o servidor e a porta.
pub fn server_label(address: &str) -> String {
    let normalized = normalize_base_url(address);
    for preset in &KNOWN_SERVERS {
        if preset.address == normalized {
            return preset.name.to_string();
        }
    }
    // Os serviços de IA conhecidos (OpenAI, Claude…), pelo endereço deles.
    let typed = address.trim().trim_end_matches('/');
    if let Some(provider) = crate::providers::PROVIDERS
        .iter()
        .find(|provider| provider.base == typed || provider.base == normalized)
    {
        return provider.name.to_string();
    }
    let origin = origin_of(&normalized);
    origin
        .split_once("://")
        .map_or(origin.clone(), |(_, rest)| rest.to_string())
}

/// Nome de capa para um modelo: `qwen2.5:1.5b` vira `Qwen 2.5 1.5B`,
/// `claude-sonnet-4-5` vira `Claude Sonnet 4.5`.
pub fn pretty_name(id: &str) -> String {
    // Caminho de repositório (o estilo do Hugging Face) já é um nome.
    if id.contains('\\') {
        return id.to_string();
    }
    // "fornecedor/modelo", o estilo do OpenRouter: as duas partes ganham nome.
    if id.contains('/') && !id.contains(':') {
        return match id.split_once('/') {
            Some((vendor, rest))
                if !vendor.contains(['-', '.']) && !rest.is_empty() && !rest.contains('/') =>
            {
                format!("{} {}", family_word(vendor), pretty_name(rest))
            }
            _ => id.to_string(),
        };
    }
    let (family, tag) = id.split_once(':').unwrap_or((id, ""));
    let family = prettify(family);
    let tag = match tag {
        "" | "latest" | "base" => String::new(),
        other => other.to_uppercase(),
    };
    if tag.is_empty() {
        family
    } else {
        format!("{family} {tag}")
    }
}

/// Nome de uma palavra do nome do modelo: a família ("qwen" vira "Qwen") ou
/// qualquer outra ("coder" vira "Coder").
fn family_word(word: &str) -> String {
    match word.to_ascii_lowercase().as_str() {
        "qwen" => "Qwen",
        "llama" => "Llama",
        "gemma" => "Gemma",
        "granite" => "Granite",
        "phi" => "Phi",
        "mistral" => "Mistral",
        "mixtral" => "Mixtral",
        "ministral" => "Ministral",
        "codestral" => "Codestral",
        "tinyllama" => "TinyLlama",
        "smollm" => "SmolLM",
        "nemotron" => "Nemotron",
        "moe" => "MoE",
        "fp16" => "FP16",
        "gpt" => "GPT",
        "claude" => "Claude",
        "gemini" => "Gemini",
        "grok" => "Grok",
        "openai" => "OpenAI",
        "anthropic" => "Anthropic",
        "google" => "Google",
        "meta" => "Meta",
        "deepseek" => "DeepSeek",
        // Qualquer outra palavra: só a primeira letra em maiúscula.
        other => return capitalize(other),
    }
    .to_string()
}

/// `coder` vira `Coder`.
fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// O nome da família sem o ":tag": `qwen2.5-coder` vira `Qwen 2.5 Coder`.
fn prettify(family: &str) -> String {
    if family == "deepseek-r1" {
        return "DeepSeek R1".to_string();
    }
    if family == "gpt-oss" {
        return "GPT-OSS".to_string();
    }
    let mut words: Vec<String> = Vec::new();
    for part in family.split('-') {
        let letters: String = part.chars().take_while(char::is_ascii_alphabetic).collect();
        let rest = &part[letters.len()..];
        let word = if letters.is_empty() {
            // Só número, como o "3.2" de `llama-3.2`: entra como está.
            size_word(part)
        } else if letters.len() == 1 {
            // `r1` vira `R1`, sem espaço.
            format!("{}{}", letters.to_uppercase(), rest)
        } else if rest.is_empty() {
            family_word(&letters)
        } else {
            format!("{} {}", family_word(&letters), size_word(rest))
        };
        if word.is_empty() {
            continue;
        }
        // "5" logo depois de "4" é a segunda casa da versão: "4.5".
        let is_version = part.len() <= 2 && part.chars().all(|c| c.is_ascii_digit());
        let after_version = words.last().is_some_and(|last| {
            last.len() <= 3 && last.chars().all(|c| c.is_ascii_digit() || c == '.')
        });
        if is_version && after_version {
            if let Some(last) = words.last_mut() {
                last.push('.');
                last.push_str(&word);
            }
            continue;
        }
        words.push(word);
    }
    words.join(" ")
}

/// `1.5b` vira `1.5B`; o resto fica como está.
fn size_word(text: &str) -> String {
    match text.as_bytes().last() {
        Some(b'b') | Some(b'm') | Some(b'k')
            if text.len() > 1
                && text[..text.len() - 1]
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'.') =>
        {
            text.to_uppercase()
        }
        _ => text.to_string(),
    }
}
/// Quanto das ferramentas recomendar para um modelo. Os da lista de downloads
/// têm a recomendação anotada. Dos outros, os que o servidor diz não chamar
/// ferramentas começam sem elas, e os de até uns 4 bilhões de parâmetros
/// começam só com as de arquivos: nos testes, foi assim que os modelos
/// pequenos acertaram as chamadas. O usuário pode trocar depois.
pub fn recommended_tools(
    id: &str,
    supports_tools: Option<bool>,
    parameters: Option<f32>,
) -> ToolsMode {
    if let Some(small) = SMALL_MODELS.iter().find(|small| small.tag == id) {
        return small.tools;
    }
    if supports_tools == Some(false) {
        return ToolsMode::None;
    }
    let size = parameters.or_else(|| parameters_in_name(id));
    match size {
        Some(size) if size <= 4.0 => ToolsMode::Files,
        Some(_) => ToolsMode::All,
        // Sem saber o tamanho, começa enxuto.
        None => ToolsMode::Files,
    }
}

/// O mesmo, para um modelo digitado à mão, de que só se sabe o nome.
pub fn recommends_tools(id: &str) -> ToolsMode {
    recommended_tools(id, None, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::mpsc::Receiver;

    fn turn(value: Value) -> Turn {
        serde_json::from_value(value).unwrap()
    }

    /// Os blocos como JSON, para comparar com o que se espera.
    fn blocks_json(blocks: &[Block]) -> Value {
        serde_json::to_value(blocks).unwrap()
    }

    #[test]
    fn completes_addresses() {
        assert_eq!(
            normalize_base_url(" localhost:11434 "),
            "http://localhost:11434/v1"
        );
        assert_eq!(
            normalize_base_url("http://localhost:11434/v1/"),
            "http://localhost:11434/v1"
        );
        assert_eq!(
            normalize_base_url("https://exemplo.com/api/v1"),
            "https://exemplo.com/api/v1"
        );
        assert_eq!(normalize_base_url("   "), "");
        assert_eq!(origin_of("localhost:11434/v1"), "http://localhost:11434");
        assert_eq!(origin_of("http://h:2/a/b"), "http://h:2");
        assert_eq!(server_label("localhost:11434/v1"), "Ollama");
        assert_eq!(
            server_label("http://192.168.1.9:1234/v1"),
            "192.168.1.9:1234"
        );
        assert_eq!(server_label("https://api.anthropic.com"), "Claude");
        assert_eq!(server_label("https://api.openai.com/v1/"), "OpenAI");
    }

    #[test]
    fn turns_history_into_chat_messages() {
        let turns = vec![
            turn(json!({"role":"user","content":[{"type":"text","text":"oi"}]})),
            turn(json!({"role":"assistant","content":[
                {"type":"thinking","thinking":"pensando…"},
                {"type":"text","text":"vou ver"},
                {"type":"tool_use","id":"c1","name":"list_dir","input":{"path":"dados"}}
            ]})),
            turn(json!({"role":"user","content":[
                {"type":"tool_result","tool_use_id":"c1","content":"Conteúdo da pasta","is_error":false}
            ]})),
            turn(
                json!({"role":"assistant","content":[{"type":"thinking","thinking":"só raciocínio"}]}),
            ),
            turn(json!({"role":"assistant","content":[{"type":"text","text":"pronto"}]})),
        ];
        let messages = to_openai_messages("sistema", &turns);
        assert_eq!(messages[0], json!({"role":"system","content":"sistema"}));
        assert_eq!(messages[1], json!({"role":"user","content":"oi"}));
        assert_eq!(
            messages[2],
            json!({"role":"assistant","content":"vou ver","tool_calls":[{
                "id":"c1","type":"function",
                "function":{"name":"list_dir","arguments":"{\"path\":\"dados\"}"}
            }]})
        );
        assert_eq!(
            messages[3],
            json!({"role":"tool","tool_call_id":"c1","content":"Conteúdo da pasta"})
        );
        // O turno só de raciocínio não tem o que reenviar.
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[4], json!({"role":"assistant","content":"pronto"}));
    }

    #[test]
    fn an_image_goes_as_a_data_address() {
        let turns = vec![
            turn(json!({"role":"user","content":[
                {"type":"text","text":"o que há aqui?"},
                {"type":"image","name":"Print.png","media_type":"image/png","data":"QUJD"}
            ]})),
            turn(json!({"role":"user","content":[
                {"type":"image","name":"b.jpg","media_type":"image/jpeg","data":"REVG"}
            ]})),
        ];
        let messages = to_openai_messages("s", &turns);
        assert_eq!(
            messages[1],
            json!({"role":"user","content":[
                {"type":"text","text":"o que há aqui?"},
                {"type":"image_url","image_url":{"url":"data:image/png;base64,QUJD"}}
            ]})
        );
        // Só a imagem, sem texto: vai mesmo assim.
        assert_eq!(
            messages[2],
            json!({"role":"user","content":[
                {"type":"image_url","image_url":{"url":"data:image/jpeg;base64,REVG"}}
            ]})
        );
        assert_eq!(messages.len(), 3);
    }

    #[test]
    fn marks_tool_errors_inside_the_result() {
        let turns = vec![turn(json!({"role":"user","content":[
            {"type":"tool_result","tool_use_id":"c9","content":"não existe","is_error":true}
        ]}))];
        assert_eq!(
            to_openai_messages("s", &turns)[1],
            json!({"role":"tool","tool_call_id":"c9","content":"Erro: não existe"})
        );
    }

    #[test]
    fn converts_tools_to_functions() {
        let tools = vec![json!({
            "name": "read_file",
            "description": "Lê um arquivo",
            "input_schema": {"type":"object","properties":{"path":{"type":"string"}}}
        })];
        assert_eq!(
            to_openai_tools(&tools),
            vec![json!({
                "type":"function",
                "function": {
                    "name":"read_file",
                    "description":"Lê um arquivo",
                    "parameters": {"type":"object","properties":{"path":{"type":"string"}}}
                }
            })]
        );
    }

    /// Lê um pedido HTTP inteiro: os bytes e onde começa o corpo.
    fn read_http_request(stream: &mut std::net::TcpStream) -> (Vec<u8>, usize) {
        let mut request = Vec::new();
        let mut buffer = [0u8; 4096];
        let (start, length) = loop {
            let n = stream.read(&mut buffer).unwrap();
            assert!(n > 0, "o cliente fechou a conexão antes de enviar");
            request.extend_from_slice(&buffer[..n]);
            if let Some(at) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&request[..at]).to_string();
                let length = head
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                break (at + 4, length);
            }
        };
        while request.len() < start + length {
            let n = stream.read(&mut buffer).unwrap();
            assert!(n > 0);
            request.extend_from_slice(&buffer[..n]);
        }
        (request, start)
    }

    /// Um servidor de mentira: responde o pedido com o texto dado e entrega o
    /// corpo do pedido pelo canal, para o teste conferir o que foi enviado.
    fn fake_server(status: u16, content_type: &str, body: &str) -> (String, Receiver<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let body = body.to_string();
        let content_type = content_type.to_string();
        std::thread::spawn(move || {
            loop {
                let (mut stream, _) = listener.accept().unwrap();
                let (request, start) = read_http_request(&mut stream);
                // Antes de conversar, o cliente pergunta se este é um Ollama
                // (`GET /api/version`). A resposta é não.
                let is_version = request.starts_with(b"GET /api/version");
                if !is_version {
                    let _ = tx.send(String::from_utf8_lossy(&request[start..]).to_string());
                }
                let (code, kind, payload) = if is_version {
                    (
                        404,
                        "application/json",
                        "{\"error\":\"not found\"}".to_string(),
                    )
                } else {
                    (status, content_type.as_str(), body.clone())
                };
                let head = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n",
                    payload.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(payload.as_bytes()).unwrap();
                stream.flush().unwrap();
                if !is_version {
                    break;
                }
            }
        });
        (address, rx)
    }

    fn chunk(delta: Value) -> String {
        format!(
            "data: {}\n\n",
            json!({"id":"c","object":"chat.completion.chunk","model":"m","created":1,
                   "choices":[{"index":0,"delta":delta,"finish_reason":null}]})
        )
    }

    #[test]
    fn streams_text_from_a_compatible_server() {
        let body = format!(
            "{}{}{}{}data: {{\"id\":\"c\",\"choices\":[],\"usage\":{{\"prompt_tokens\":12,\"completion_tokens\":5,\"total_tokens\":17}}}}\n\ndata: [DONE]\n\n",
            chunk(json!({"role":"assistant","content":"Olá "})),
            chunk(json!({"content":"tudo bem"})),
            chunk(json!({"content":"?"})),
            "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        );
        let (address, sent) = fake_server(200, "text/event-stream", &body);
        let client = Client::new(&address, "", "modelo:x", 512).local(8192);
        let mut streamed = String::new();
        let outcome = client
            .stream(
                "sistema",
                &[turn(
                    json!({"role":"user","content":[{"type":"text","text":"oi"}]}),
                )],
                &[],
                &mut |event| {
                    if let StreamEvent::Text(text) = event {
                        streamed.push_str(text);
                    }
                    true
                },
            )
            .unwrap();

        // O que foi ao servidor.
        let request: Value = serde_json::from_str(&sent.recv().unwrap()).unwrap();
        assert_eq!(request["model"], "modelo:x");
        assert_eq!(request["stream"], true);
        assert_eq!(request["stream_options"], json!({"include_usage":true}));
        assert_eq!(request["max_tokens"], 512);
        assert_eq!(request["messages"][0]["role"], "system");
        assert!(
            request.get("tools").is_none(),
            "sem ferramentas não manda o campo"
        );

        // O que voltou.
        assert_eq!(streamed, "Olá tudo bem?");
        assert_eq!(
            blocks_json(&outcome.blocks),
            json!([{"type":"text","text":"Olá tudo bem?"}])
        );
        assert_eq!(outcome.stop_reason.as_deref(), Some("end_turn"));
        assert_eq!(outcome.usage.input_tokens, 12);
        assert_eq!(outcome.usage.output_tokens, 5);
        assert_eq!(outcome.thinking_ms, None);
    }

    /// Um servidor que recusa os primeiros pedidos com o erro dado e depois
    /// responde todos com o texto dado. Cada pedido chega pelo canal.
    fn picky_server(refusals: usize, error: &str, body: &str) -> (String, Receiver<Value>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let error = error.to_string();
        let body = body.to_string();
        std::thread::spawn(move || {
            let mut refused = 0;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let (request, start) = read_http_request(&mut stream);
                // Antes de conversar, o cliente pergunta se este é um Ollama.
                let (code, kind, payload) = if request.starts_with(b"GET /api/version") {
                    (
                        404,
                        "application/json",
                        "{\"error\":\"not found\"}".to_string(),
                    )
                } else {
                    let _ = tx.send(serde_json::from_slice(&request[start..]).unwrap());
                    if refused < refusals {
                        refused += 1;
                        (400, "application/json", error.clone())
                    } else {
                        (200, "text/event-stream", body.clone())
                    }
                };
                let head = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n",
                    payload.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(payload.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });
        (address, rx)
    }

    const TOO_BIG: &str = "{\"error\":{\"message\":\"Invalid 'max_tokens': must be less than or \
                           equal to 8192\",\"type\":\"invalid_request_error\"}}";
    const RENAME: &str = "{\"error\":{\"message\":\"Unsupported parameter: 'max_tokens' is not \
                         supported with this model. Use 'max_completion_tokens' instead.\",\
                         \"type\":\"invalid_request_error\"}}";

    #[test]
    fn lowers_the_limit_when_the_service_refuses_it() {
        let body = format!(
            "{}{}data: [DONE]\n\n",
            chunk(json!({"role":"assistant","content":"ok"})),
            "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n"
        );
        // O serviço só aceita até 16384: recusa duas vezes.
        let (address, sent) = picky_server(2, TOO_BIG, &body);
        let client = Client::new(&address, "chave", "m", 65_536);
        let outcome = client.stream("sistema", &[], &[], &mut |_| true).unwrap();
        assert_eq!(
            blocks_json(&outcome.blocks),
            json!([{"type":"text","text":"ok"}])
        );

        // Cada recusa custa metade do teto, e o que o serviço aceitou fica.
        let limits: Vec<u64> = sent
            .try_iter()
            .map(|request| request["max_tokens"].as_u64().unwrap())
            .collect();
        assert_eq!(limits, [65_536, 32_768, 16_384]);
        client.stream("sistema", &[], &[], &mut |_| true).unwrap();
        let again: Vec<Value> = sent.try_iter().collect();
        assert_eq!(again.len(), 1);
        assert_eq!(again[0]["max_tokens"], 16_384);
    }

    #[test]
    fn renames_the_limit_for_the_models_that_ask_for_another_name() {
        let body = format!(
            "{}{}data: [DONE]\n\n",
            chunk(json!({"role":"assistant","content":"ok"})),
            "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n"
        );
        // Primeiro o serviço pede o nome novo; depois recusa o valor nele.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut step = 0;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let (request, start) = read_http_request(&mut stream);
                let (code, kind, payload, last) = if request.starts_with(b"GET /api/version") {
                    (
                        404,
                        "application/json",
                        "{\"error\":\"not found\"}".to_string(),
                        false,
                    )
                } else {
                    let _ = tx.send(serde_json::from_slice(&request[start..]).unwrap());
                    step += 1;
                    match step {
                        1 => (400, "application/json", RENAME.to_string(), false),
                        2 => (
                            400,
                            "application/json",
                            TOO_BIG.replace("max_tokens", "max_completion_tokens"),
                            false,
                        ),
                        _ => (200, "text/event-stream", body.clone(), true),
                    }
                };
                let head = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n",
                    payload.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(payload.as_bytes()).unwrap();
                stream.flush().unwrap();
                if last {
                    break;
                }
            }
        });
        let client = Client::new(&address, "chave", "m", 65_536);
        client.stream("sistema", &[], &[], &mut |_| true).unwrap();
        let requests: Vec<Value> = rx.try_iter().collect();
        assert_eq!(requests.len(), 3);
        // O nome muda, o valor não; depois o valor cai.
        assert_eq!(requests[0]["max_tokens"], 65_536);
        assert_eq!(requests[1]["max_completion_tokens"], 65_536);
        assert!(requests[1].get("max_tokens").is_none());
        assert_eq!(requests[2]["max_completion_tokens"], 32_768);
    }

    #[test]
    fn gives_up_when_even_the_minimum_is_refused() {
        let body = format!(
            "{}{}data: [DONE]\n\n",
            chunk(json!({"role":"assistant","content":"ok"})),
            "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n"
        );
        let (address, sent) = picky_server(100, TOO_BIG, &body);
        let client = Client::new(&address, "chave", "m", 65_536);
        let error = client
            .stream("sistema", &[], &[], &mut |_| true)
            .unwrap_err();
        assert!(
            error.contains("HTTP 400") && error.contains("max_tokens"),
            "{error}"
        );
        // Sete tentativas: 65536 até 1024, e não desce mais.
        assert_eq!(sent.try_iter().count(), 7);
    }

    #[test]
    fn streams_a_tool_call_in_pieces() {
        let end = "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n";
        let usage = "data: {\"id\":\"c\",\"choices\":[],\"usage\":{\"prompt_tokens\":30,\"completion_tokens\":9}}\n\n";
        let body = format!(
            "{}{}{}{end}{usage}data: [DONE]\n\n",
            chunk(
                json!({"role":"assistant","content":"","tool_calls":[{"index":0,"id":"call_7","type":"function","function":{"name":"write_file","arguments":""}}]})
            ),
            chunk(
                json!({"tool_calls":[{"index":0,"function":{"arguments":"{\"path\":\"a.txt\","}}]})
            ),
            chunk(
                json!({"tool_calls":[{"index":0,"function":{"arguments":"\"content\":\"oi\"}"}}]})
            ),
        );
        let (address, sent) = fake_server(200, "text/event-stream", &body);
        let client = Client::new(&address, "chave", "m", 64).local(8192);
        let tools = vec![
            json!({"name":"write_file","description":"Grava","input_schema":{"type":"object"}}),
        ];
        let outcome = client
            .stream("sistema", &[], &tools, &mut |_| true)
            .unwrap();

        let request: Value = serde_json::from_str(&sent.recv().unwrap()).unwrap();
        assert_eq!(request["tools"][0]["type"], "function");
        assert_eq!(request["tools"][0]["function"]["name"], "write_file");

        assert_eq!(
            blocks_json(&outcome.blocks),
            json!([{"type":"tool_use","id":"call_7","name":"write_file",
                    "input":{"path":"a.txt","content":"oi"}}])
        );
        assert_eq!(outcome.stop_reason.as_deref(), Some("tool_use"));
        assert_eq!(outcome.usage.output_tokens, 9);
    }

    #[test]
    fn collects_reasoning_from_either_field() {
        // Ollama manda `reasoning`; LM Studio manda `reasoning_content`.
        let mut acc = Accumulator::default();
        for value in [
            json!({"choices":[{"index":0,"delta":{"reasoning_content":"pensando "},"finish_reason":null}]}),
            json!({"choices":[{"index":0,"delta":{"reasoning":"aqui"},"finish_reason":null}]}),
            json!({"choices":[{"index":0,"delta":{"content":"resposta"},"finish_reason":"length"}]}),
        ] {
            acc.absorb(&value);
        }
        let outcome = acc.finish();
        assert_eq!(
            blocks_json(&outcome.blocks),
            json!([
                {"type":"thinking","thinking":"pensando aqui"},
                {"type":"text","text":"resposta"}
            ])
        );
        assert_eq!(outcome.stop_reason.as_deref(), Some("max_tokens"));
    }

    #[test]
    fn reports_what_the_server_says() {
        let (address, _) = fake_server(
            404,
            "application/json",
            r#"{"error":{"message":"model 'x' not found","type":"api_error"}}"#,
        );
        let error = Client::new(&address, "", "x", 64)
            .local(8192)
            .stream("s", &[], &[], &mut |_| true)
            .unwrap_err();
        assert!(error.contains("model 'x' not found"), "{error}");

        // Ninguém escutando nessa porta: o aviso explica o que conferir.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = format!("http://{}/v1", listener.local_addr().unwrap());
        drop(listener);
        let error = Client::new(&closed, "", "x", 64)
            .local(8192)
            .stream("s", &[], &[], &mut |_| true)
            .unwrap_err();
        assert!(
            error.contains("Confira se o servidor de modelos"),
            "{error}"
        );
    }

    #[test]
    fn reads_the_models_installed_in_ollama() {
        let tags = json!({"models":[
            {"name":"qwen2.5:1.5b","size":986061892,
             "details":{"parameter_size":"1.5B","quantization_level":"Q4_K_M"},
             "capabilities":["completion","tools"]},
            {"name":"x:1","size":null,"details":{}}
        ]});
        assert_eq!(
            parse_tags(&tags),
            vec![
                ListedModel {
                    id: "qwen2.5:1.5b".to_string(),
                    bytes: Some(986_061_892),
                    detail: Some("1.5B · Q4_K_M".to_string()),
                    tools: Some(true),
                    parameters: Some(1.5),
                },
                ListedModel {
                    id: "x:1".to_string(),
                    bytes: None,
                    detail: None,
                    tools: Some(false),
                    parameters: None,
                },
            ]
        );
        assert_eq!(size_text(986_061_892), "986 MB");
        assert_eq!(size_text(1_929_700_000), "1,9 GB");
        assert_eq!(size_text(1_996_000_000), "2,0 GB");
    }

    #[test]
    fn adds_up_download_progress() {
        let mut tally = PullTally::default();
        let progress =
            |tally: &mut PullTally, status: &str, digest: &str, total: u64, done: u64| {
                tally.absorb(
                    &json!({"status":status,"digest":digest,"total":total,"completed":done}),
                )
            };
        let first = progress(&mut tally, "downloading", "a", 80, 20);
        assert_eq!(first.percent, Some(25));
        // A segunda camada entra na conta; a primeira continua somando.
        progress(&mut tally, "downloading", "b", 20, 0);
        assert_eq!(
            progress(&mut tally, "downloading", "a", 80, 60).percent,
            Some(60)
        );
        assert_eq!(
            progress(&mut tally, "downloading", "b", 20, 20).percent,
            Some(80)
        );
        let last = progress(&mut tally, "downloading", "a", 80, 80);
        assert_eq!(last.percent, Some(100));
        // Enquanto o servidor não informa os tamanhos, não há percentual.
        assert_eq!(
            PullTally::default()
                .absorb(&json!({"status":"pulling manifest"}))
                .percent,
            None
        );
    }

    #[test]
    fn names_models_for_the_screen() {
        assert_eq!(pretty_name("qwen2.5:1.5b"), "Qwen 2.5 1.5B");
        assert_eq!(pretty_name("qwen2.5-coder:1.5b"), "Qwen 2.5 Coder 1.5B");
        assert_eq!(pretty_name("llama3.2:1b"), "Llama 3.2 1B");
        assert_eq!(pretty_name("deepseek-r1:1.5b"), "DeepSeek R1 1.5B");
        assert_eq!(pretty_name("phi3.5"), "Phi 3.5");
        assert_eq!(
            pretty_name("text-embedding-nemotron:latest"),
            "Text Embedding Nemotron"
        );
        assert_eq!(
            pretty_name("ggml-org/Qwen2.5-0.5B-Instruct-GGUF"),
            "ggml-org/Qwen2.5-0.5B-Instruct-GGUF"
        );
    }

    #[test]
    fn names_models_from_other_ai_services() {
        assert_eq!(pretty_name("gpt-5.4"), "GPT 5.4");
        assert_eq!(pretty_name("o3"), "O3");
        assert_eq!(pretty_name("claude-sonnet-4-5"), "Claude Sonnet 4.5");
        assert_eq!(pretty_name("claude-opus-4-6"), "Claude Opus 4.6");
        assert_eq!(pretty_name("gemini-2.5-pro"), "Gemini 2.5 Pro");
        assert_eq!(pretty_name("deepseek-chat"), "DeepSeek Chat");
        assert_eq!(
            pretty_name("llama-3.3-70b-versatile"),
            "Llama 3.3 70B Versatile"
        );
        // O estilo do OpenRouter: "fornecedor/modelo".
        assert_eq!(pretty_name("openai/gpt-5.4"), "OpenAI GPT 5.4");
        assert_eq!(
            pretty_name("anthropic/claude-sonnet-4-5"),
            "Anthropic Claude Sonnet 4.5"
        );
    }

    #[test]
    fn tools_follow_the_model_size() {
        // A lista de downloads manda nos dela.
        assert_eq!(recommends_tools("qwen2.5:0.5b"), ToolsMode::Files);
        assert_eq!(recommends_tools("deepseek-r1:1.5b"), ToolsMode::None);
        // Sem informação nenhuma, começa só com as de arquivos.
        assert_eq!(recommends_tools("modelo-desconhecido"), ToolsMode::Files);
        // O servidor diz que o modelo não chama ferramentas.
        assert_eq!(
            recommended_tools("x:8b", Some(false), Some(8.0)),
            ToolsMode::None
        );
        // Pequeno: só arquivos. Grande: tudo.
        assert_eq!(
            recommended_tools("x:8b", Some(true), Some(1.5)),
            ToolsMode::Files
        );
        assert_eq!(
            recommended_tools("x:8b", Some(true), Some(8.0)),
            ToolsMode::All
        );
        // Sem o tamanho informado, ele vem do nome.
        assert_eq!(
            recommended_tools("Qwen2.5-1.5B-Instruct", None, None),
            ToolsMode::Files
        );
        assert_eq!(
            recommended_tools("Mistral-7B-Instruct", None, None),
            ToolsMode::All
        );
    }

    #[test]
    fn reads_the_parameter_size() {
        assert_eq!(parameters_of(Some("1.5B")), Some(1.5));
        assert_eq!(parameters_of(Some("7b")), Some(7.0));
        assert_eq!(parameters_of(None), None);
        assert_eq!(parameters_of(Some("?")), None);
        assert!(
            (parameters_of(Some("494.03M")).unwrap() - 0.494).abs() < 1e-4,
            "milhões entram como fração de bilhão"
        );
        assert_eq!(parameters_in_name("qwen2.5:1.5b"), Some(1.5));
        assert_eq!(parameters_in_name("llama3.2:1b-instruct-q4_K_M"), Some(1.0));
        assert_eq!(parameters_in_name("gemma-2-2b-it"), Some(2.0));
        assert_eq!(parameters_in_name("Mistral-7B-v0.3"), Some(7.0));
        assert_eq!(parameters_in_name("phi-3.5-mini"), None);
    }
}

/// Testes contra um servidor local de verdade. Ficam desativados por padrão:
/// rode com `cargo test -- --ignored --nocapture` com o Ollama aberto. Use
/// `GLM_DESKTOP_LOCAL_MODEL` para escolher o modelo e `GLM_DESKTOP_LOCAL_URL`
/// para outro servidor.
#[cfg(test)]
mod live_tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn local() -> Option<(String, String)> {
        let base = std::env::var("GLM_DESKTOP_LOCAL_URL")
            .unwrap_or_else(|_| "http://localhost:11434/v1".to_string());
        let probe = probe(&base, "").ok()?;
        let model = std::env::var("GLM_DESKTOP_LOCAL_MODEL")
            .ok()
            .or_else(|| probe.models.first().map(|m| m.id.clone()))?;
        Some((base, model))
    }

    #[test]
    #[ignore]
    fn local_model_answers() {
        let Some((base, model)) = local() else {
            eprintln!("sem servidor local; teste pulado");
            return;
        };
        eprintln!("servidor: {base}, modelo: {model}");
        let client = Client::new(&base, "", &model, 256).local(crate::ollama::DEFAULT_CONTEXT);
        let started = Instant::now();
        let mut streamed = String::new();
        let outcome = client
            .stream(
                "Você é um assistente de teste.",
                &[serde_json::from_value(json!({"role":"user","content":[{"type":"text","text":"Responda com uma única palavra: pronto"}]})).unwrap()],
                &[],
                &mut |event| {
                    if let StreamEvent::Text(text) = event {
                        streamed.push_str(text);
                    }
                    true
                },
            )
            .expect("a chamada deveria funcionar");
        let answer = outcome
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<String>();
        eprintln!("blocos: {:?}", outcome.blocks);
        eprintln!(
            "stop_reason: {:?}, usage: {:?}",
            outcome.stop_reason, outcome.usage
        );
        eprintln!("resposta em {:.1} s", started.elapsed().as_secs_f32());
        assert_eq!(
            streamed, answer,
            "o texto transmitido deve ser igual ao final"
        );
        assert!(outcome
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Text { .. })));
    }

    #[test]
    #[ignore]
    fn local_model_lists_the_files_of_a_folder() {
        let Some((base, model)) = local() else {
            eprintln!("sem servidor local; teste pulado");
            return;
        };
        eprintln!("servidor: {base}, modelo: {model}");
        let workspace =
            std::env::temp_dir().join(format!("glm-desktop-local-{}", crate::model::new_id()));
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(workspace.join("indice.txt"), "um arquivo para o teste").unwrap();
        let client = Client::new(&base, "", &model, 1024).local(crate::ollama::DEFAULT_CONTEXT);
        let outcome = client
            .stream(
                &crate::agent::compact_prompt(
                    Some(&workspace),
                    "",
                    crate::agent::PermissionMode::Automatic,
                    false,
                ),
                &[serde_json::from_value(json!({"role":"user","content":[{"type":"text","text":"Quais arquivos existem na pasta de trabalho? Use a ferramenta list_dir para conferir."}]})).unwrap()],
                &crate::tools::definitions_for(ToolsMode::Files),
                &mut |_| true,
            )
            .expect("a chamada deveria funcionar");
        let _ = std::fs::remove_dir_all(&workspace);
        for block in &outcome.blocks {
            match block {
                Block::Text { text } => eprintln!("texto: {text}"),
                Block::ToolUse { name, input, .. } => eprintln!("chamada: {name} {input}"),
                other => eprintln!("{other:?}"),
            }
        }
        eprintln!("stop_reason: {:?}", outcome.stop_reason);
        let calls = outcome
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::ToolUse { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            calls.iter().any(|name| *name == "list_dir"),
            "o modelo deveria chamar list_dir; chamadas: {calls:?}"
        );
        assert_eq!(outcome.stop_reason.as_deref(), Some("tool_use"));
    }

    #[test]
    #[ignore]
    fn lists_and_finds_local_servers() {
        let probe = probe("localhost:11434", "").expect("o Ollama deveria responder");
        eprintln!("servidor: {:?}", probe.server);
        for model in &probe.models {
            eprintln!(
                "  {} {} {:?} ferramentas: {:?}",
                model.id,
                model.bytes.map(size_text).unwrap_or_default(),
                model.detail,
                model.tools
            );
        }
        if let Some((address, found)) = find_server() {
            eprintln!("achado em {address}: {} modelos", found.models.len());
        }
        // Baixar um modelo que já está instalado termina na hora.
        let Some(first) = probe.models.first() else {
            return;
        };
        let mut statuses = Vec::new();
        let result = pull(
            &origin_of("localhost:11434"),
            &first.id,
            &AtomicBool::new(false),
            &mut |progress| statuses.push(progress.status),
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(
            statuses.last().map(String::as_str),
            Some("success"),
            "{statuses:?}"
        );
    }
}
