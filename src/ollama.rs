//! Cliente da API própria do Ollama. Quando o servidor local é o Ollama, o
//! aplicativo conversa por ela em vez de pelo formato compatível com a OpenAI:
//! só assim dá para pedir, em cada chamada, o tamanho de contexto de que a
//! conversa precisa. No formato compatível, o Ollama corta a conversa em
//! silêncio quando ela passa do contexto padrão dele.

use crate::api::{parse_tool_input, Outcome, StreamEvent};
use crate::model::{Block, Role, Turn, Usage};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};

/// Contexto pedido a cada modelo do Ollama, em tokens.
pub const DEFAULT_CONTEXT: u32 = 8192;

/// Faz uma chamada com streaming pela API do Ollama. `origin` é o endereço sem
/// caminho (`http://localhost:11434`). O retorno de `on_event` controla o fluxo:
/// `false` significa que o usuário pediu para parar. `quiet` é quanto tempo o
/// servidor pode ficar sem mandar nada.
#[allow(clippy::too_many_arguments)]
pub fn stream(
    origin: &str,
    model: &str,
    context: u32,
    max_tokens: u32,
    temperature: f32,
    quiet: Duration,
    system: &str,
    messages: &[Turn],
    tools: &[Value],
    on_event: &mut dyn FnMut(StreamEvent) -> bool,
) -> Result<Outcome, String> {
    // Um processo só por modelo: com mais de um, o Ollama divide o contexto
    // entre eles e cada pedido passa a ver só um pedaço.
    let mut options = json!({ "num_ctx": context.max(1024), "num_parallel": 1 });
    if max_tokens > 0 {
        options["num_predict"] = json!(max_tokens);
    }
    if temperature >= 0.0 {
        options["temperature"] = json!(temperature);
    }
    let mut body = json!({
        "model": model,
        "messages": to_ollama_messages(system, messages),
        "stream": true,
        "options": options,
    });
    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }
    // Para diagnosticar a conversa com o servidor: com a variável de ambiente
    // GLM_DESKTOP_DEBUG_LOCAL=<arquivo>, cada pedido é guardado nesse arquivo.
    if let Some(path) = std::env::var_os("GLM_DESKTOP_DEBUG_LOCAL") {
        let _ = std::fs::write(&path, body.to_string());
    }
    let response = match ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(quiet)
        .build()
        .post(&format!("{origin}/api/chat"))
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
            return Err(
                "O Ollama parou de responder. Confira se o programa continua aberto.".to_string(),
            );
        }
    };

    // A resposta vem em linhas JSON: uma por pedaço de texto e, no fim, a
    // linha com `done: true` e a contagem de tokens.
    let reader = BufReader::new(response.into_reader());
    let mut acc = Native::default();
    let started = Instant::now();
    // O raciocínio termina quando começa o texto ou a chamada de ferramenta.
    let mut thought_for: Option<Duration> = None;
    let mut saw_reasoning = false;
    let mut cancelled = false;
    // O servidor disse que a resposta acabou.
    let mut saw_end = false;
    // O começo de uma chamada de ferramenta é avisado uma vez só.
    let mut told_call = false;
    for line in reader.lines() {
        let line = line.map_err(|e| crate::api::read_failed(&e))?;
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value.get("error").is_some() {
            return Err(crate::api::describe_error(&line));
        }
        for delta in acc.absorb(&value) {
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
        if value["done"].as_bool() == Some(true) {
            saw_end = true;
        }
        if cancelled || saw_end {
            break;
        }
    }
    // A resposta sempre termina com `done: true`. Se a conexão se fechou antes
    // disso, ela caiu no meio.
    if !cancelled && !saw_end {
        return Err(crate::api::CUT_SHORT.to_string());
    }

    let mut outcome = acc.finish();
    outcome.thinking_ms =
        saw_reasoning.then(|| thought_for.unwrap_or_else(|| started.elapsed()).as_millis() as u64);
    Ok(outcome)
}

/// Turnos da conversa viram mensagens da API do Ollama. O formato é parecido
/// com o da OpenAI, com duas diferenças: o resultado de uma ferramenta cita o
/// nome dela (`tool_name`), e os argumentos de uma chamada vão como objeto, não
/// como texto. O raciocínio do modelo não vai, porque a API não o aceita.
pub fn to_ollama_messages(system: &str, turns: &[Turn]) -> Vec<Value> {
    let mut out = vec![json!({ "role": "system", "content": system })];
    // De qual ferramenta era cada chamada, para o resultado poder citá-la.
    let mut names: HashMap<String, String> = HashMap::new();
    for turn in turns {
        match turn.role {
            Role::Assistant => {
                let content = turn.text();
                let tool_calls = turn.tool_calls();
                let calls: Vec<Value> = tool_calls
                    .iter()
                    .map(|(id, name, input)| {
                        names.insert(id.clone(), name.clone());
                        json!({ "function": { "name": name, "arguments": input } })
                    })
                    .collect();
                // Um turno sem texto e sem chamadas não tem o que reenviar.
                if calls.is_empty() && content.trim().is_empty() {
                    continue;
                }
                let mut message = json!({ "role": "assistant", "content": content });
                if !calls.is_empty() {
                    message["tool_calls"] = Value::Array(calls);
                }
                out.push(message);
            }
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
                            // Nesse formato o resultado não tem marca de erro;
                            // o aviso vai dentro do texto.
                            "content": if *is_error { format!("Erro: {content}") } else { content.clone() },
                            "tool_name": names.get(tool_use_id).cloned().unwrap_or_else(|| "ferramenta".to_string()),
                        })),
                        Block::Text { text: part } => text.push_str(part),
                        // Nesse formato, as imagens da mensagem vão numa lista à parte.
                        Block::Image { data, .. } => images.push(Value::String(data.clone())),
                        _ => {}
                    }
                }
                if !text.trim().is_empty() || !images.is_empty() {
                    let mut message = json!({ "role": "user", "content": text });
                    if !images.is_empty() {
                        message["images"] = Value::Array(images);
                    }
                    out.push(message);
                }
            }
        }
    }
    out
}

/// Texto novo a mostrar na hora.
enum Delta {
    Text(String),
    Thinking(String),
    ToolCall,
}

/// Uma chamada de ferramenta como o Ollama a devolve.
#[derive(Debug, Default)]
struct NativeCall {
    id: Option<String>,
    name: String,
    /// `None` enquanto nenhum argumento chegou.
    arguments: Option<Value>,
}

/// O que já chegou da resposta, montado linha por linha.
#[derive(Debug, Default)]
struct Native {
    text: String,
    reasoning: String,
    calls: BTreeMap<usize, NativeCall>,
    finish: Option<String>,
    usage: Usage,
}

impl Native {
    fn absorb(&mut self, value: &Value) -> Vec<Delta> {
        let mut out = Vec::new();
        if value["done"].as_bool() == Some(true) {
            self.finish = value["done_reason"].as_str().map(String::from);
            if let Some(n) = value["prompt_eval_count"].as_u64() {
                self.usage.input_tokens = n;
            }
            if let Some(n) = value["eval_count"].as_u64() {
                self.usage.output_tokens = n;
            }
        }
        let message = &value["message"];
        if let Some(part) = message["thinking"].as_str() {
            if !part.is_empty() {
                self.reasoning.push_str(part);
                out.push(Delta::Thinking(part.to_string()));
            }
        }
        if let Some(part) = message["content"].as_str() {
            if !part.is_empty() {
                self.text.push_str(part);
                out.push(Delta::Text(part.to_string()));
            }
        }
        if let Some(calls) = message["tool_calls"].as_array() {
            for (position, call) in calls.iter().enumerate() {
                let function = &call["function"];
                let index = function["index"].as_u64().unwrap_or(position as u64) as usize;
                let slot = self.calls.entry(index).or_default();
                if let Some(id) = call["id"].as_str().filter(|id| !id.is_empty()) {
                    slot.id = Some(id.to_string());
                }
                if let Some(name) = function["name"].as_str().filter(|name| !name.is_empty()) {
                    slot.name = name.to_string();
                }
                // Os argumentos chegam inteiros ou, aos poucos, como uma cópia
                // cada vez maior do que já foi gerado. Fica a maior.
                let arguments = function.get("arguments").filter(|value| !value.is_null());
                let grows = match (&slot.arguments, arguments) {
                    (None, _) => arguments.is_some(),
                    (Some(current), Some(incoming)) => {
                        incoming.to_string().len() >= current.to_string().len()
                    }
                    _ => false,
                };
                if grows {
                    slot.arguments = arguments.cloned();
                }
                out.push(Delta::ToolCall);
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
            let input = match call.arguments {
                Some(Value::String(text)) => parse_tool_input(&text),
                // Objeto; ou nada, quando a chamada veio sem argumentos.
                Some(other) => other,
                None => json!({}),
            };
            blocks.push(Block::ToolUse {
                id: call
                    .id
                    .unwrap_or_else(|| format!("call_{}", crate::model::new_id())),
                name: call.name,
                input,
            });
        }
        // O Ollama não distingue o fim por chamada de ferramenta; é o que
        // acontece quando a resposta trouxe alguma.
        let stop_reason = if self.finish.as_deref() == Some("length") {
            Some("max_tokens".to_string())
        } else if blocks
            .iter()
            .any(|block| matches!(block, Block::ToolUse { .. }))
        {
            Some("tool_use".to_string())
        } else if self.finish.is_some() {
            Some("end_turn".to_string())
        } else {
            None
        };
        Outcome {
            blocks,
            stop_reason,
            usage: self.usage,
            thinking_ms: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(value: Value) -> Turn {
        serde_json::from_value(value).unwrap()
    }

    fn blocks_json(blocks: &[Block]) -> Value {
        serde_json::to_value(blocks).unwrap()
    }

    #[test]
    fn turns_history_into_ollama_messages() {
        let turns = vec![
            turn(json!({"role":"user","content":[{"type":"text","text":"oi"}]})),
            turn(json!({"role":"assistant","content":[
                {"type":"thinking","thinking":"pensando…"},
                {"type":"tool_use","id":"c1","name":"list_dir","input":{"path":"dados"}}
            ]})),
            turn(json!({"role":"user","content":[
                {"type":"tool_result","tool_use_id":"c1","content":"Conteúdo","is_error":false}
            ]})),
            turn(json!({"role":"assistant","content":[{"type":"text","text":"pronto"}]})),
        ];
        let messages = to_ollama_messages("sistema", &turns);
        assert_eq!(messages[0], json!({"role":"system","content":"sistema"}));
        assert_eq!(messages[1], json!({"role":"user","content":"oi"}));
        assert_eq!(
            messages[2],
            json!({"role":"assistant","content":"","tool_calls":[{"function":{
                "name":"list_dir","arguments":{"path":"dados"}
            }}]})
        );
        assert_eq!(
            messages[3],
            json!({"role":"tool","content":"Conteúdo","tool_name":"list_dir"})
        );
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[4], json!({"role":"assistant","content":"pronto"}));
    }

    #[test]
    fn an_image_goes_in_the_images_of_the_message() {
        let turns = vec![turn(json!({"role":"user","content":[
            {"type":"text","text":"o que há aqui?"},
            {"type":"image","name":"Print.png","media_type":"image/png","data":"QUJD"}
        ]}))];
        assert_eq!(
            to_ollama_messages("s", &turns)[1],
            json!({"role":"user","content":"o que há aqui?","images":["QUJD"]})
        );
    }

    #[test]
    fn marks_tool_errors_inside_the_result() {
        let turns = vec![
            turn(json!({"role":"assistant","content":[
                {"type":"tool_use","id":"c9","name":"read_file","input":{"path":"x"}}
            ]})),
            turn(json!({"role":"user","content":[
                {"type":"tool_result","tool_use_id":"c9","content":"não existe","is_error":true}
            ]})),
        ];
        assert_eq!(
            to_ollama_messages("s", &turns)[2],
            json!({"role":"tool","content":"Erro: não existe","tool_name":"read_file"})
        );
    }

    /// As linhas de uma resposta real do Ollama (0.40): a chamada vem inteira
    /// numa linha, e a última traz a contagem de tokens.
    #[test]
    fn reads_a_tool_call_and_its_usage() {
        let lines = [
            r#"{"model":"m","created_at":"2026-11-28T23:27:26Z","message":{"role":"assistant","content":"","tool_calls":[{"id":"call_h30g52yz","function":{"index":0,"name":"write_file","arguments":{"path":"ola.txt","content":"oi"}}}]},"done":false}"#,
            r#"{"model":"m","created_at":"2026-11-28T23:27:26Z","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":607,"eval_count":36}"#,
        ];
        let mut acc = Native::default();
        let mut events = Vec::new();
        for line in lines {
            let value: Value = serde_json::from_str(line).unwrap();
            for delta in acc.absorb(&value) {
                if matches!(delta, Delta::ToolCall) {
                    events.push("chamada");
                }
            }
        }
        let outcome = acc.finish();
        assert_eq!(events, ["chamada"]);
        assert_eq!(
            blocks_json(&outcome.blocks),
            json!([{"type":"tool_use","id":"call_h30g52yz","name":"write_file",
                    "input":{"path":"ola.txt","content":"oi"}}])
        );
        assert_eq!(outcome.stop_reason.as_deref(), Some("tool_use"));
        assert_eq!(outcome.usage.input_tokens, 607);
        assert_eq!(outcome.usage.output_tokens, 36);
    }

    #[test]
    fn streams_text_reasoning_and_growing_tool_calls() {
        let mut acc = Native::default();
        let feed = |acc: &mut Native, value: Value| acc.absorb(&value);
        feed(
            &mut acc,
            json!({"message":{"role":"assistant","thinking":"pensando "}}),
        );
        feed(
            &mut acc,
            json!({"message":{"role":"assistant","thinking":"aqui"}}),
        );
        feed(
            &mut acc,
            json!({"message":{"role":"assistant","content":"Olá"}}),
        );
        // Argumentos que crescem aos poucos: fica a cópia maior.
        feed(
            &mut acc,
            json!({"message":{"role":"assistant","tool_calls":[{"function":{"index":0,"name":"write_file","arguments":{"path":"a.txt"}}}]}}),
        );
        feed(
            &mut acc,
            json!({"message":{"role":"assistant","tool_calls":[{"function":{"index":0,"name":"write_file","arguments":{"path":"a.txt","content":"texto"}}}]}}),
        );
        feed(
            &mut acc,
            json!({"message":{"role":"assistant","tool_calls":[{"function":{"index":1,"name":"list_dir","arguments":{}}}]}}),
        );
        feed(
            &mut acc,
            json!({"done":true,"done_reason":"length","prompt_eval_count":10,"eval_count":4}),
        );
        let outcome = acc.finish();
        let blocks = blocks_json(&outcome.blocks);
        assert_eq!(blocks.as_array().map(Vec::len), Some(4));
        assert_eq!(
            blocks[0],
            json!({"type":"thinking","thinking":"pensando aqui"})
        );
        assert_eq!(blocks[1], json!({"type":"text","text":"Olá"}));
        assert_eq!(blocks[2]["name"], "write_file");
        assert_eq!(
            blocks[2]["input"],
            json!({"path":"a.txt","content":"texto"})
        );
        assert_eq!(blocks[3]["name"], "list_dir");
        assert_eq!(
            blocks[3]["input"],
            json!({}),
            "chamada sem argumentos vira um objeto vazio"
        );
        // Sem identificador do servidor, o aplicativo cria um.
        assert!(blocks[2]["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("call_")));
        assert_eq!(outcome.usage.input_tokens, 10);
        assert_eq!(outcome.usage.output_tokens, 4);
        assert_eq!(outcome.stop_reason.as_deref(), Some("max_tokens"));
    }
}
