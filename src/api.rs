//! Cliente da API Messages (o endpoint compatível da Z.ai), com streaming.

use crate::model::{Block, Turn, Usage};
use crate::sse;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Quanto tempo o servidor pode ficar sem mandar nada numa resposta. Um modelo
/// em trabalho manda pedaços sem parar; silêncio por todo esse tempo é pedido
/// travado do lado de lá. Passando disso, a conexão é dada por perdida e o
/// assistente pede a resposta de novo (ver `agent::ask_model`).
pub(crate) const QUIET_LIMIT: Duration = Duration::from_secs(120);

/// O mesmo para um servidor no próprio computador. Ele pode demorar para
/// carregar um modelo na memória antes de mandar a primeira palavra.
pub(crate) const QUIET_LIMIT_LOCAL: Duration = Duration::from_secs(600);

/// O erro quando o servidor ficou em silêncio até o limite. Como começa sempre
/// igual, `worth_retrying` o reconhece.
pub(crate) const QUIET: &str = "O servidor parou de responder no meio da resposta.";

/// Como começam os erros de conexão caída no meio da resposta.
pub(crate) const DROPPED: &str = "A conexão caiu no meio da resposta: ";

/// O erro quando o servidor fechou a conexão antes de terminar a resposta.
pub(crate) const CUT_SHORT: &str =
    "A conexão caiu no meio da resposta: o servidor fechou a conexão antes do fim.";

#[derive(Debug, Clone, Copy)]
pub enum StreamEvent<'a> {
    Text(&'a str),
    Thinking(&'a str),
    /// O modelo começou uma chamada de ferramenta. Ainda não há o que executar.
    ToolCall,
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
    /// O teto de tokens pedido ao serviço. Baixa sozinho quando o serviço o
    /// recusa (cada modelo tem o seu), e fica para as chamadas seguintes.
    max_tokens: AtomicU32,
    /// Nível de raciocínio pedido ao modelo (`low`, `medium`, `high`, `max`).
    /// `None` deixa o modelo no padrão dele.
    effort: Option<String>,
    /// Quanto tempo o servidor pode ficar em silêncio (ver [`QUIET_LIMIT`]).
    quiet: Duration,
}

/// O cliente de rede, com o limite de espera de cada leitura.
fn agent(quiet: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(quiet)
        .build()
}

/// Se o endereço é de um servidor no próprio computador.
pub(crate) fn is_local_address(base_url: &str) -> bool {
    let rest = base_url.split("://").nth(1).unwrap_or(base_url);
    // Entre colchetes fica um endereço IPv6; fora deles, o nome vai até a
    // barra ou até a porta.
    let host = match rest.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or(""),
        None => rest.split(['/', ':']).next().unwrap_or(""),
    };
    host.eq_ignore_ascii_case("localhost")
        || host == "::1"
        || host == "0.0.0.0"
        || host.starts_with("127.")
}

impl Client {
    pub fn new(base_url: &str, api_key: &str, model: &str, max_tokens: u32) -> Self {
        let quiet = if is_local_address(base_url) {
            QUIET_LIMIT_LOCAL
        } else {
            QUIET_LIMIT
        };
        Client {
            agent: agent(quiet),
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
            model: model.to_string(),
            max_tokens: AtomicU32::new(max_tokens),
            effort: None,
            quiet,
        }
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
        let mut limit = self.max_tokens.load(Ordering::Relaxed);
        loop {
            match self.request(system, &history, tools, limit, on_event) {
                Ok(outcome) => return Ok(outcome),
                // O serviço não aceita o teto pedido: cada modelo tem o seu.
                // Tenta com metade, e guarda o que ele aceitar.
                Err(message) if limit_refused(&message) => {
                    let Some(lower) = smaller_limit(limit) else {
                        return Err(message);
                    };
                    limit = lower;
                    self.max_tokens.store(limit, Ordering::Relaxed);
                }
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
                        match self.request(system, &history, tools, limit, on_event) {
                            Ok(outcome) => return Ok(outcome),
                            Err(message) => return Err(message),
                        }
                    }
                    return Err(message);
                }
            }
        }
    }

    fn request(
        &self,
        system: &str,
        history: &[Value],
        tools: &[Value],
        max_tokens: u32,
        on_event: &mut dyn FnMut(StreamEvent) -> bool,
    ) -> Result<Outcome, String> {
        let mut body = json!({
            "model": self.model,
            "max_tokens": max_tokens,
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
                return Err(if connection_dropped(&t) {
                    format!("A conexão com o servidor caiu: {t}")
                } else {
                    format!("Não consegui conectar ao servidor: {t}")
                })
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
        // O servidor disse que a resposta acabou.
        let mut saw_end = false;
        // O raciocínio termina quando começa o texto ou a chamada de ferramenta.
        let started = Instant::now();
        let mut thought_for: Option<Duration> = None;

        loop {
            let event = match sse::read_event(&mut reader) {
                Ok(Some(e)) => e,
                Ok(None) => break,
                Err(e) => return Err(read_failed(&e)),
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
                            if !on_event(StreamEvent::ToolCall) {
                                cancelled = true;
                            }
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
                "message_stop" => {
                    saw_end = true;
                    break;
                }
                _ => {}
            }
            if cancelled {
                break;
            }
        }
        // A resposta sempre termina com o motivo de parar. Se a conexão se
        // fechou antes disso, ela caiu no meio.
        if !cancelled && stop_reason.is_none() && !saw_end {
            return Err(CUT_SHORT.to_string());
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

/// A chave que marca uma chamada de ferramenta cuja entrada não deu para ler.
pub(crate) const BROKEN_INPUT: &str = "_erro_de_entrada";

/// Se uma leitura da resposta parou porque o servidor ficou em silêncio até o
/// limite. No Windows o limite vem como `TimedOut`; em outros sistemas, como
/// `WouldBlock`.
pub(crate) fn quiet_timeout(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock)
}

/// Se a resposta acabou porque o servidor fechou a conexão sem terminá-la. O
/// ureq avisa isso de três jeitos, conforme como a resposta vinha.
pub(crate) fn cut_short(error: &std::io::Error) -> bool {
    error.kind() == ErrorKind::UnexpectedEof
        || error.to_string().contains("decoding chunks")
        || error.to_string().contains("before all bytes were read")
}

/// O erro de uma leitura da resposta, em palavras para o usuário.
pub(crate) fn read_failed(error: &std::io::Error) -> String {
    if quiet_timeout(error) {
        QUIET.to_string()
    } else if cut_short(error) {
        CUT_SHORT.to_string()
    } else {
        format!("{DROPPED}{error}")
    }
}

/// Se um erro ao pedir a resposta é daqueles que costumam passar sozinhos: a
/// conexão caiu ou o servidor demorou demais. Recusa de conexão, endereço
/// errado e certificado não mudam se tentar de novo.
pub(crate) fn connection_dropped(error: &ureq::Transport) -> bool {
    let mut source = Some(error as &(dyn std::error::Error + 'static));
    while let Some(cause) = source {
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return matches!(
                io.kind(),
                ErrorKind::TimedOut
                    | ErrorKind::WouldBlock
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::BrokenPipe
                    | ErrorKind::UnexpectedEof
            );
        }
        source = cause.source();
    }
    false
}

/// Se um erro do serviço vale pedir de novo: a conexão caiu, o servidor parou
/// de responder ou estava sobrecarregado. Erros de pedido (400), de chave
/// (401, 403) e de servidor fechado são sempre iguais.
pub(crate) fn worth_retrying(message: &str) -> bool {
    let status = message
        .strip_prefix("HTTP ")
        .and_then(|rest| rest.split(':').next())
        .and_then(|code| code.parse::<u16>().ok());
    match status {
        Some(408 | 429) => true,
        Some(code) => (500..=599).contains(&code),
        None => message.starts_with("A conexão") || message.starts_with(QUIET),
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
        json!({ BROKEN_INPUT: format!("A entrada da chamada não é um JSON válido ({e}). Chame a ferramenta de novo com uma entrada correta."), "_recebido": truncated(partial, 2000) })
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

/// Se um erro do serviço diz que o teto de tokens da resposta não serve: é
/// maior do que o modelo aceita, ou a conversa mais o teto passam da janela.
/// Cada serviço escreve isso de um jeito, mas todos citam o parâmetro.
pub(crate) fn limit_refused(message: &str) -> bool {
    if !(message.starts_with("HTTP 400") || message.starts_with("HTTP 422")) {
        return false;
    }
    let text = message.to_lowercase();
    [
        "max_tokens",
        "max_completion_tokens",
        "max_output_tokens",
        "output tokens",
    ]
    .iter()
    .any(|name| text.contains(name))
}

/// O próximo teto a tentar: metade do atual, nunca abaixo do mínimo. `None`
/// quando já está no mínimo e não há para onde baixar.
pub(crate) fn smaller_limit(limit: u32) -> Option<u32> {
    let floor = crate::config::MIN_ANSWER_TOKENS;
    (limit > floor).then(|| (limit / 2).max(floor))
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
    use std::io::{Read, Write};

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

    #[test]
    fn knows_when_the_service_refused_the_answer_limit() {
        // Cada serviço reclama do teto de um jeito.
        for message in [
            "HTTP 400: invalid_request_error: max_tokens: 65536 > 16384, which is the maximum allowed",
            "HTTP 400: Invalid 'max_tokens': must be less than or equal to 8192",
            "HTTP 400: 'max_completion_tokens' is too large for this model",
            "HTTP 400: max_output_tokens must be in the range [1, 8192]",
            "HTTP 400: input length and max_tokens exceed context limit: 196000 + 65536 > 200000",
            "HTTP 400: Output capacity is limited to 4096 tokens. Try reducing max_tokens",
            "HTTP 422: max_tokens: Integer must be at most 4096",
        ] {
            assert!(limit_refused(message), "deveria reconhecer: {message}");
        }
        // Outros problemas não são do teto.
        for message in [
            "HTTP 400: prompt is too long: 250000 tokens > 200000 maximum",
            "HTTP 400: API key not valid",
            "HTTP 400: model 'x' not found",
            "HTTP 401: max_tokens",
            "HTTP 429: rate_limit_error: too many requests",
            "HTTP 400: messages: roles must alternate",
        ] {
            assert!(!limit_refused(message), "não deveria reconhecer: {message}");
        }
    }

    #[test]
    fn the_limit_goes_down_by_halves_until_the_minimum() {
        let mut limit = 65_536;
        let mut tried = vec![limit];
        while let Some(lower) = smaller_limit(limit) {
            limit = lower;
            tried.push(limit);
        }
        assert_eq!(tried, [65_536, 32_768, 16_384, 8_192, 4_096, 2_048, 1_024]);
        assert_eq!(smaller_limit(1_500), Some(1_024));
        assert_eq!(smaller_limit(1_024), None);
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

    /// Uma resposta completa da API Messages, terminando com "Olá".
    const ANSWER: &str = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Olá\"}}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":3}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );

    /// Um servidor com a API Messages: recusa os primeiros pedidos com o
    /// erro dado e depois responde "Olá". Cada pedido chega pelo canal.
    fn messages_server(refusals: usize, error: &str) -> (String, std::sync::mpsc::Receiver<Value>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let error = format!(
            "{{\"type\":\"error\",\"error\":{{\"type\":\"invalid_request_error\",\"message\":{}}}}}",
            json!(error)
        );
        std::thread::spawn(move || {
            let mut refused = 0;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let (request, start) = read_http_request(&mut stream);
                let _ = tx.send(serde_json::from_slice(&request[start..]).unwrap());
                let (code, payload) = if refused < refusals {
                    refused += 1;
                    (400, error.clone())
                } else {
                    (200, ANSWER.to_string())
                };
                let head = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\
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

    #[test]
    fn lowers_the_limit_when_the_service_refuses_it() {
        // A conversa mais o teto passam da janela: abaixar o teto resolve.
        let (address, sent) = messages_server(
            2,
            "input length and max_tokens exceed context limit: 190000 + 65536 > 200000",
        );
        let client = Client::new(&address, "chave", "m", 65_536);
        let outcome = client.stream("sistema", &[], &[], &mut |_| true).unwrap();
        assert!(matches!(
            outcome.blocks[..],
            [Block::Text { ref text }] if text == "Olá"
        ));
        assert_eq!(outcome.stop_reason.as_deref(), Some("end_turn"));
        assert_eq!(outcome.usage.output_tokens, 3);

        // O teto aceitado fica para as chamadas seguintes.
        client.stream("sistema", &[], &[], &mut |_| true).unwrap();
        let limits: Vec<u64> = sent
            .try_iter()
            .map(|request| request["max_tokens"].as_u64().unwrap())
            .collect();
        assert_eq!(limits, [65_536, 32_768, 16_384, 16_384]);
    }

    #[test]
    fn gives_up_when_even_the_minimum_is_refused() {
        let (address, sent) = messages_server(100, "max_tokens: too large for this model");
        let client = Client::new(&address, "chave", "m", 65_536);
        let error = client
            .stream("sistema", &[], &[], &mut |_| true)
            .unwrap_err();
        assert!(
            error.contains("HTTP 400") && error.contains("max_tokens"),
            "{error}"
        );
        // Sete tentativas: de 65536 até 1024, e não desce mais.
        assert_eq!(sent.try_iter().count(), 7);
    }

    /// Um servidor que lê cada pedido e faz com a conexão o que `serve`
    /// mandar. O primeiro pedido é o número 0.
    fn raw_server(
        serve: impl Fn(usize, &mut std::net::TcpStream) + Send + Sync + 'static,
    ) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let serve = std::sync::Arc::new(serve);
        std::thread::spawn(move || {
            for (number, stream) in listener.incoming().enumerate() {
                let mut stream = stream.unwrap();
                let _ = read_http_request(&mut stream);
                let serve = std::sync::Arc::clone(&serve);
                std::thread::spawn(move || serve(number, &mut stream));
            }
        });
        address
    }

    /// Começa uma resposta por partes, sem dizer o tamanho.
    fn start_chunks(stream: &mut std::net::TcpStream) {
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: \
                  chunked\r\n\r\n",
            )
            .unwrap();
    }

    /// Manda um pedaço da resposta.
    fn send_chunk(stream: &mut std::net::TcpStream, text: &str) {
        let _ = stream.write_all(format!("{:x}\r\n{text}\r\n", text.len()).as_bytes());
        let _ = stream.flush();
    }

    #[test]
    fn a_server_that_goes_silent_is_given_up() {
        // O primeiro pedido começa e o servidor fica calado; o segundo vai inteiro.
        let address = raw_server(|number, stream| match number {
            0 => {
                start_chunks(stream);
                send_chunk(
                    stream,
                    "event: content_block_delta\n\
                     data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Ola\"}}\n\n",
                );
                std::thread::sleep(Duration::from_millis(2500));
            }
            _ => {
                start_chunks(stream);
                send_chunk(stream, ANSWER);
            }
        });
        let client =
            Client::new(&address, "chave", "m", 1024).with_quiet_limit(Duration::from_millis(700));
        let started = Instant::now();
        let mut streamed = String::new();
        let error = client
            .stream("sistema", &[], &[], &mut |event| {
                if let StreamEvent::Text(text) = event {
                    streamed.push_str(text);
                }
                true
            })
            .unwrap_err();
        assert_eq!(error, QUIET);
        // Não esperou o servidor voltar: parou perto do limite.
        assert!(
            started.elapsed() < Duration::from_millis(2000),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(
            streamed, "Ola",
            "o que chegou antes do silêncio foi entregue"
        );
        assert!(worth_retrying(&error));
        // Uma conexão nova, depois disso, funciona normalmente.
        let outcome = client.stream("sistema", &[], &[], &mut |_| true).unwrap();
        assert!(matches!(
            outcome.blocks[..],
            [Block::Text { ref text }] if text == "Olá"
        ));
    }

    #[test]
    fn a_connection_cut_in_the_middle_is_worth_trying_again() {
        // O servidor promete 4.000 bytes e manda só o começo.
        let address = raw_server(|_, stream| {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 4000\r\n\r\n\
                  event: content_block_delta\n",
            );
        });
        let client = Client::new(&address, "chave", "m", 1024);
        let error = client
            .stream("sistema", &[], &[], &mut |_| true)
            .unwrap_err();
        assert!(
            error.starts_with("A conexão caiu no meio da resposta:"),
            "{error}"
        );
        assert!(worth_retrying(&error));

        // E quando o servidor fecha a conexão sem terminar a resposta, sem
        // erro de rede nenhum: também caiu no meio.
        let partial = ANSWER.split("event: message_delta").next().unwrap();
        let address = raw_server(|_, stream| {
            start_chunks(stream);
            send_chunk(stream, partial);
        });
        let client = Client::new(&address, "chave", "m", 1024);
        let error = client
            .stream("sistema", &[], &[], &mut |_| true)
            .unwrap_err();
        assert_eq!(error, CUT_SHORT);
        assert!(worth_retrying(&error));
    }

    #[test]
    fn a_server_that_never_answers_is_given_up_too() {
        // Aceita o pedido e não manda nem o começo da resposta.
        let address = raw_server(|_, stream| {
            std::thread::sleep(Duration::from_millis(2500));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        });
        let client =
            Client::new(&address, "chave", "m", 1024).with_quiet_limit(Duration::from_millis(500));
        let started = Instant::now();
        let error = client
            .stream("sistema", &[], &[], &mut |_| true)
            .unwrap_err();
        assert!(
            error.starts_with("A conexão com o servidor caiu:"),
            "{error}"
        );
        assert!(worth_retrying(&error));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_closed_server_is_not_worth_trying_again() {
        // Um endereço em que ninguém escuta.
        let address = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        let client = Client::new(&address, "chave", "m", 1024);
        let error = client
            .stream("sistema", &[], &[], &mut |_| true)
            .unwrap_err();
        assert!(
            error.starts_with("Não consegui conectar ao servidor:"),
            "{error}"
        );
        assert!(!worth_retrying(&error));
    }

    #[test]
    fn knows_which_failures_deserve_another_try() {
        for message in [
            QUIET,
            "A conexão caiu no meio da resposta: ConnectionReset",
            "A conexão com o servidor caiu: https://exemplo.com: timed out",
            "A conexão com https://exemplo.com/v1 caiu: recusou",
            "HTTP 429: rate_limit_error: too many requests",
            "HTTP 408: request timeout",
            "HTTP 500: api_error: internal",
            "HTTP 503: overloaded_error",
        ] {
            assert!(worth_retrying(message), "deveria tentar de novo: {message}");
        }
        for message in [
            "Não consegui conectar ao servidor: ConnectionRefused",
            "Ninguém respondeu em http://localhost:11434. Confira se o servidor está aberto.",
            "HTTP 400: max_tokens: 65536 > 16384",
            "HTTP 401: authentication_error: invalid api key",
            "HTTP 404: model not found",
            "O modelo não devolveu nada.",
        ] {
            assert!(!worth_retrying(message), "não deveria tentar: {message}");
        }
    }

    #[test]
    fn tells_local_addresses_from_remote_ones() {
        for local in [
            "http://localhost:11434",
            "http://127.0.0.1:1234/v1",
            "http://[::1]:8080",
            "https://LOCALHOST",
        ] {
            assert!(is_local_address(local), "{local}");
        }
        for remote in [
            "https://api.z.ai",
            "http://192.168.1.5:8080",
            "https://openrouter.ai/api/v1",
            "http://localhost.example.com",
        ] {
            assert!(!is_local_address(remote), "{remote}");
        }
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

    /// O modelo de verdade vê uma imagem colada: um desenho com quatro
    /// quadrantes de cor, e ele diz quais são dois deles.
    #[test]
    #[ignore]
    fn a_pasted_image_reaches_the_real_model() {
        use base64::Engine;
        let Some(client) = live_client(1500) else {
            return;
        };
        let size = [400, 400];
        let mut pixels = Vec::with_capacity(size[0] * size[1]);
        for y in 0..size[1] {
            for x in 0..size[0] {
                pixels.push(match (x >= 200, y >= 200) {
                    (false, false) => egui::Color32::from_rgb(220, 20, 20),
                    (true, false) => egui::Color32::from_rgb(20, 180, 20),
                    (false, true) => egui::Color32::from_rgb(20, 20, 220),
                    (true, true) => egui::Color32::from_rgb(235, 220, 20),
                });
            }
        }
        let pasted =
            crate::images::from_clipboard(&egui::ColorImage::new(size, pixels)).expect("print");
        let mut turn = user(
            "Name the color of the top left quarter of this image and the color of the bottom \
             right quarter. Answer with two English words separated by a comma.",
        );
        turn.content.push(Block::Image {
            name: pasted.name,
            media_type: "image/png".to_string(),
            data: base64::engine::general_purpose::STANDARD.encode(&pasted.png),
        });
        let outcome = client
            .stream("You are a test assistant.", &[turn], &[], &mut |_| true)
            .expect("a chamada deveria funcionar");
        let answer: String = outcome
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        eprintln!("resposta: {answer:?} | uso: {:?}", outcome.usage);
        let said = answer.to_lowercase();
        assert!(said.contains("red"), "{answer}");
        assert!(said.contains("yellow"), "{answer}");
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
