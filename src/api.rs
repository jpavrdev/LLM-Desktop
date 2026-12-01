//! Cliente da API Messages (o endpoint compatível da Z.ai), com streaming.

use crate::model::{Block, Turn, Usage};
use crate::sse;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub enum StreamEvent<'a> {
    Text(&'a str),
    Thinking(&'a str),
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub blocks: Vec<Block>,
    pub stop_reason: Option<String>,
    pub usage: Usage,
    /// Quanto o modelo levou pensando, em milissegundos. Só vem quando a
    /// resposta trouxe raciocínio; termina quando começa o texto ou a chamada
    /// de ferramenta.
    pub thinking_ms: Option<u64>,
}

pub struct Client {
    agent: ureq::Agent,
    base_url: String,
    api_key: String,
    model: String,
    max_tokens: u32,
    /// Nível de raciocínio pedido ao modelo (`low`, `medium`, `high`, `max`).
    /// `None` deixa o modelo no padrão dele.
    effort: Option<String>,
}

impl Client {
    pub fn new(base_url: &str, api_key: &str, model: &str, max_tokens: u32) -> Self {
        Client {
            agent: ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(30))
                .build(),
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
            model: model.to_string(),
            max_tokens,
            effort: None,
        }
    }

    /// Define quanto o modelo pensa antes de responder.
    pub fn with_effort(mut self, effort: Option<&str>) -> Self {
        self.effort = effort
            .filter(|level| !level.trim().is_empty())
            .map(String::from);
        self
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
        let mut history: Vec<Value> = messages.iter().map(|t| t.to_api()).collect();
        match self.request(system, &history, tools, on_event) {
            Ok(outcome) => Ok(outcome),
            Err(message) => {
                // Alguns modelos recusam receber o raciocínio de volta. Nesse
                // caso, tenta mais uma vez sem os blocos de raciocínio.
                let has_thinking = history.iter().any(|m| {
                    m["content"]
                        .as_array()
                        .is_some_and(|b| block_has_thinking(b))
                });
                if message.starts_with("HTTP 400") && has_thinking {
                    for message_value in &mut history {
                        if let Some(blocks) = message_value["content"].as_array_mut() {
                            blocks.retain(|b| b["type"] != "thinking");
                        }
                    }
                    self.request(system, &history, tools, on_event)
                } else {
                    Err(message)
                }
            }
        }
    }

    fn request(
        &self,
        system: &str,
        history: &[Value],
        tools: &[Value],
        on_event: &mut dyn FnMut(StreamEvent) -> bool,
    ) -> Result<Outcome, String> {
        let mut body = json!({
            "model": self.model,
            "max_tokens": self.max_tokens,
            "stream": true,
            "system": system,
            "messages": history,
            "tools": tools,
        });
        if let Some(effort) = &self.effort {
            body["output_config"] = json!({ "effort": effort });
        }
        // A Anthropic recebe a chave em `x-api-key`; a Z.ai, no Bearer. Mandar
        // as duas formas faz o mesmo cliente servir aos dois.
        let response = self
            .agent
            .post(&format!("{}/v1/messages", self.base_url))
            .set("Authorization", &format!("Bearer {}", self.api_key))
            .set("x-api-key", &self.api_key)
            .set("anthropic-version", "2023-06-01")
            .set("Content-Type", "application/json")
            .set("Accept", "text/event-stream")
            .send_string(&body.to_string());

        let response = match response {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                let text = r.into_string().unwrap_or_default();
                let detail = describe_error(&text);
                return Err(if is_key_problem(code, &detail) {
                    key_refused(&detail)
                } else {
                    format!("HTTP {code}: {detail}")
                });
            }
            Err(ureq::Error::Transport(t)) => {
                return Err(format!("Não consegui conectar ao servidor: {t}"))
            }
        };

        let mut reader = sse::reader(response.into_reader());
        let mut text_parts: BTreeMap<usize, String> = BTreeMap::new();
        let mut thinking_parts: BTreeMap<usize, (String, Option<String>)> = BTreeMap::new();
        let mut tool_parts: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
        let mut kinds: BTreeMap<usize, u8> = BTreeMap::new(); // 1 texto, 2 raciocínio, 3 ferramenta
        let mut usage = Usage::default();
        let mut stop_reason: Option<String> = None;
        let mut cancelled = false;
        // O raciocínio termina quando começa o texto ou a chamada de ferramenta.
        let started = Instant::now();
        let mut thought_for: Option<Duration> = None;

        loop {
            let event = match sse::read_event(&mut reader) {
                Ok(Some(e)) => e,
                Ok(None) => break,
                Err(e) => return Err(format!("A conexão caiu no meio da resposta: {e}")),
            };
            if event.name() == "error" {
                return Err(describe_error(&event.data));
            }
            // Para diagnosticar mudanças no formato do endpoint: liga com a
            // variável de ambiente GLM_DESKTOP_DEBUG_SSE.
            if std::env::var_os("GLM_DESKTOP_DEBUG_SSE").is_some() {
                eprintln!("[sse] {} {}", event.name(), event.data);
            }
            let Ok(data) = serde_json::from_str::<Value>(&event.data) else {
                continue;
            };
            let index = data["index"].as_u64().unwrap_or(0) as usize;
            match event.name() {
                "message_start" => {
                    if let Some(u) = data.pointer("/message/usage") {
                        merge_usage(&mut usage, u);
                    }
                }
                "content_block_start" => {
                    let block = &data["content_block"];
                    match block["type"].as_str().unwrap_or("") {
                        "text" => {
                            thought_for.get_or_insert_with(|| started.elapsed());
                            kinds.insert(index, 1);
                            text_parts.entry(index).or_default();
                        }
                        "thinking" => {
                            kinds.insert(index, 2);
                            thinking_parts.insert(
                                index,
                                (
                                    block["thinking"].as_str().unwrap_or("").to_string(),
                                    block["signature"].as_str().map(String::from),
                                ),
                            );
                        }
                        "tool_use" => {
                            thought_for.get_or_insert_with(|| started.elapsed());
                            kinds.insert(index, 3);
                            tool_parts.insert(
                                index,
                                (
                                    block["id"].as_str().unwrap_or("").to_string(),
                                    block["name"].as_str().unwrap_or("").to_string(),
                                    String::new(),
                                ),
                            );
                        }
                        _ => {}
                    }
                }
                "content_block_delta" => {
                    let delta = &data["delta"];
                    match delta["type"].as_str().unwrap_or("") {
                        "text_delta" => {
                            let text = delta["text"].as_str().unwrap_or("");
                            text_parts.entry(index).or_default().push_str(text);
                            if !on_event(StreamEvent::Text(text)) {
                                cancelled = true;
                            }
                        }
                        "thinking_delta" => {
                            let text = delta["thinking"].as_str().unwrap_or("");
                            thinking_parts.entry(index).or_default().0.push_str(text);
                            if !on_event(StreamEvent::Thinking(text)) {
                                cancelled = true;
                            }
                        }
                        "input_json_delta" => {
                            if let Some((_, _, partial)) = tool_parts.get_mut(&index) {
                                partial.push_str(delta["partial_json"].as_str().unwrap_or(""));
                            }
                        }
                        _ => {}
                    }
                }
                "message_delta" => {
                    if let Some(reason) = data.pointer("/delta/stop_reason").and_then(Value::as_str)
                    {
                        stop_reason = Some(reason.to_string());
                    }
                    // O uso vem no fim da mensagem. O endpoint da Z.ai manda no
                    // nível do evento; a API da Anthropic, dentro de `delta`.
                    let reported = data.get("usage").or_else(|| data.pointer("/delta/usage"));
                    if let Some(u) = reported {
                        merge_usage(&mut usage, u);
                    }
                }
                "message_stop" => break,
                _ => {}
            }
            if cancelled {
                break;
            }
        }

        let had_thinking = kinds.values().any(|kind| *kind == 2);
        let thinking_ms = had_thinking
            .then(|| thought_for.unwrap_or_else(|| started.elapsed()).as_millis() as u64);

        let mut indices: Vec<usize> = kinds.keys().copied().collect();
        indices.sort_unstable();
        let mut blocks = Vec::with_capacity(indices.len());
        for i in indices {
            match kinds.get(&i) {
                Some(1) => blocks.push(Block::Text {
                    text: text_parts.remove(&i).unwrap_or_default(),
                }),
                Some(2) => {
                    if let Some((thinking, signature)) = thinking_parts.remove(&i) {
                        blocks.push(Block::Thinking {
                            thinking,
                            signature,
                        });
                    }
                }
                Some(3) => {
                    if let Some((id, name, partial)) = tool_parts.remove(&i) {
                        let input = parse_tool_input(&partial);
                        blocks.push(Block::ToolUse { id, name, input });
                    }
                }
                _ => {}
            }
        }

        Ok(Outcome {
            blocks,
            stop_reason,
            usage,
            thinking_ms,
        })
    }
}

/// O JSON da chamada chega em pedaços. Se veio incompleto, a ferramenta
/// recebe um objeto vazio e avisa o modelo do problema.
pub(crate) fn parse_tool_input(partial: &str) -> Value {
    let trimmed = partial.trim();
    if trimmed.is_empty() {
        return json!({});
    }
    serde_json::from_str(trimmed).unwrap_or_else(|e| {
        json!({ "_erro_de_entrada": format!("A entrada da chamada não é um JSON válido ({e}). Chame a ferramenta de novo com uma entrada correta."), "_recebido": truncated(partial, 2000) })
    })
}

fn truncated(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max).collect();
        format!("{cut}…")
    }
}

fn block_has_thinking(blocks: &[Value]) -> bool {
    blocks.iter().any(|b| b["type"] == "thinking")
}

fn merge_usage(usage: &mut Usage, value: &Value) {
    if let Some(n) = value["input_tokens"].as_u64() {
        usage.input_tokens = usage.input_tokens.max(n);
    }
    if let Some(n) = value["output_tokens"].as_u64() {
        usage.output_tokens = usage.output_tokens.max(n);
    }
    if let Some(n) = value["cache_read_input_tokens"].as_u64() {
        usage.cache_read_tokens = usage.cache_read_tokens.max(n);
    }
    if let Some(n) = value["cache_creation_input_tokens"].as_u64() {
        usage.cache_creation_tokens = usage.cache_creation_tokens.max(n);
    }
}

/// Se um erro do serviço diz que o problema é a chave. A maioria responde
/// 401 ou 403; o Gemini responde 400 com "API key not valid".
pub(crate) fn is_key_problem(code: u16, detail: &str) -> bool {
    match code {
        401 | 403 => true,
        400 => {
            let text = detail.to_lowercase();
            // Sem "token" na lista: erros de tamanho também falam em tokens.
            [
                "key",
                "chave",
                "auth",
                "credential",
                "unauthorized",
                "permission",
            ]
            .iter()
            .any(|word| text.contains(word))
        }
        _ => false,
    }
}

/// O aviso de chave recusada, com o que o serviço disse entre parênteses.
pub(crate) fn key_refused(detail: &str) -> String {
    let detail = detail.lines().next().unwrap_or("").trim();
    let detail = clip_chars(detail, 200);
    if detail.is_empty() {
        "O serviço não aceitou esta chave. Confira se ela está inteira e se é do serviço \
         deste endereço."
            .to_string()
    } else {
        format!(
            "O serviço não aceitou esta chave. Confira se ela está inteira e se é do serviço \
             deste endereço. ({detail})"
        )
    }
}

fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max).collect();
        format!("{cut}…")
    }
}

pub(crate) fn describe_error(text: &str) -> String {
    let trimmed = text.trim();
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        let kind = value
            .pointer("/error/type")
            .and_then(Value::as_str)
            .unwrap_or("");
        let message = value
            .pointer("/error/message")
            .and_then(Value::as_str)
            .map(String::from)
            // Servidores locais às vezes mandam só `{"error": "texto"}`.
            .or_else(|| value["error"].as_str().map(String::from))
            .or_else(|| value["message"].as_str().map(String::from))
            .or_else(|| value["detail"].as_str().map(String::from));
        if let Some(message) = message {
            return if kind.is_empty() {
                message
            } else {
                format!("{kind}: {message}")
            };
        }
    }
    truncated(trimmed, 600)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_api_errors() {
        let body = r#"{"type":"error","error":{"type":"authentication_error","message":"invalid api key"}}"#;
        assert_eq!(
            describe_error(body),
            "authentication_error: invalid api key"
        );
        assert_eq!(describe_error("<html>ruim</html>"), "<html>ruim</html>");
        // Formatos de erro de servidores compatíveis com a API de chat.
        assert_eq!(
            describe_error(r#"{"error":{"message":"model 'x' not found","type":"api_error"}}"#),
            "api_error: model 'x' not found"
        );
        assert_eq!(
            describe_error(r#"{"error":"porta ocupada"}"#),
            "porta ocupada"
        );
        assert_eq!(
            describe_error(r#"{"detail":"prompt long demais"}"#),
            "prompt long demais"
        );
    }

    #[test]
    fn parses_tool_input_tolerantly() {
        assert_eq!(parse_tool_input(""), json!({}));
        assert_eq!(parse_tool_input("{\"a\":1}"), json!({"a": 1}));
        assert!(parse_tool_input("{\"a\":")
            .get("_erro_de_entrada")
            .is_some());
    }
}

/// Testes contra o endpoint real da Z.ai. Ficam desativados por padrão, porque
/// gastam cota: rode com `cargo test -- --ignored --nocapture`.
#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::model::Role;

    fn live_client(max_tokens: u32) -> Option<Client> {
        let cfg = crate::config::Config::load();
        if cfg.api_key.is_empty() {
            return None;
        }
        Some(Client::new(
            &cfg.base_url,
            &cfg.api_key,
            &cfg.model,
            max_tokens,
        ))
    }

    fn user(text: &str) -> Turn {
        Turn {
            role: Role::User,
            content: vec![Block::Text {
                text: text.to_string(),
            }],
            attachments: Vec::new(),
            usage: None,
            thinking_ms: None,
            helper_traces: Vec::new(),
            file_changes: Vec::new(),
        }
    }

    #[test]
    #[ignore]
    fn streams_a_real_answer() {
        let Some(client) = live_client(256) else {
            return;
        };
        let mut streamed = String::new();
        let outcome = client
            .stream(
                "Você é um assistente de teste.",
                &[user("Responda com uma única palavra: pronto")],
                &[],
                &mut |event| {
                    if let StreamEvent::Text(text) = event {
                        streamed.push_str(text);
                    }
                    true
                },
            )
            .expect("a chamada deveria funcionar");
        let answer: String = outcome
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        eprintln!("blocos: {:?}", outcome.blocks);
        eprintln!(
            "stop_reason: {:?}, usage: {:?}",
            outcome.stop_reason, outcome.usage
        );
        assert!(
            answer.to_lowercase().contains("pronto"),
            "resposta: {answer:?} | recebido no stream: {streamed:?}"
        );
        assert_eq!(
            streamed, answer,
            "o texto transmitido deve ser igual ao texto final"
        );
        assert!(
            outcome.usage.input_tokens > 0 && outcome.usage.output_tokens > 0,
            "o uso de tokens deveria chegar no fim do stream: {:?}",
            outcome.usage
        );
    }

    #[test]
    #[ignore]
    fn streams_a_tool_call() {
        let Some(client) = live_client(1024) else {
            return;
        };
        let tools = vec![json!({
            "name": "eco",
            "description": "Devolve o mesmo texto que recebeu.",
            "input_schema": {
                "type": "object",
                "properties": {"texto": {"type": "string"}},
                "required": ["texto"]
            }
        })];
        let outcome = client
            .stream(
                "Você é um assistente de teste.",
                &[user("Chame a ferramenta eco com o texto: ola")],
                &tools,
                &mut |_| true,
            )
            .expect("a chamada deveria funcionar");
        let calls: Vec<(String, Value)> = outcome
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::ToolUse { name, input, .. } => Some((name.clone(), input.clone())),
                _ => None,
            })
            .collect();
        eprintln!("blocos: {:?}", outcome.blocks);
        eprintln!("stop_reason: {:?}", outcome.stop_reason);
        assert_eq!(calls.len(), 1, "deveria haver exatamente uma chamada");
        assert_eq!(calls[0].0, "eco");
        assert_eq!(calls[0].1["texto"], json!("ola"));
        assert_eq!(outcome.stop_reason.as_deref(), Some("tool_use"));
        // O tempo de raciocínio vem junto quando o modelo devolveu raciocínio.
        let thought = outcome
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Thinking { .. }));
        assert_eq!(outcome.thinking_ms.is_some(), thought);
    }
}
