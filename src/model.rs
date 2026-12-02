//! Tipos de dados compartilhados: conversas, turnos e blocos de conteúdo.
//!
//! Os blocos seguem o formato da API Messages, que é o formato exposto pelo
//! endpoint da Z.ai, então são guardados e reenviados como estão.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    Thinking {
        thinking: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        #[serde(default)]
        is_error: bool,
    },
    /// Uma imagem que o usuário colou ou anexou, para o modelo ver: o arquivo
    /// inteiro em base64.
    Image {
        name: String,
        media_type: String,
        data: String,
    },
}

/// Como um aviso do programa começa e termina dentro da mensagem do usuário.
/// Ele vai para o modelo e não aparece na conversa.
pub const NOTICE: &str = "<aviso_do_programa>";
const NOTICE_END: &str = "</aviso_do_programa>";

/// Um aviso do programa, para ir dentro da mensagem do usuário.
pub fn program_notice(text: &str) -> String {
    format!("{NOTICE}{text}{NOTICE_END}")
}

/// Se um texto começa como aviso do programa.
pub fn is_program_notice(text: &str) -> bool {
    text.starts_with(NOTICE)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub cache_creation_tokens: u64,
}

impl Usage {
    /// Tudo o que entrou e saiu: é o tamanho que a conversa tem para o modelo.
    pub fn total(self) -> u64 {
        self.input_tokens + self.output_tokens + self.cache_read_tokens + self.cache_creation_tokens
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turn {
    pub role: Role,
    pub content: Vec<Block>,
    /// Nomes dos arquivos anexados (só para exibição).
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub usage: Option<Usage>,
    /// Quanto o modelo pensou antes de responder, em milissegundos (só nos
    /// turnos do assistente que trouxeram raciocínio).
    #[serde(default)]
    pub thinking_ms: Option<u64>,
    /// O que os auxiliares fizeram nas chamadas deste turno. Só para exibir
    /// quando a conversa é recarregada: não vai para o modelo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub helper_traces: Vec<HelperTrace>,
    /// Os arquivos que as ferramentas deste turno alteraram, com a cópia para
    /// desfazer. Só para exibir e desfazer: não vai para o modelo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_changes: Vec<FileChange>,
}

/// Uma alteração que o assistente fez num arquivo (ver `changes`). As cópias
/// do arquivo antes e depois ficam na pasta de alterações da conversa, com o
/// nome `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    /// Nome base dos arquivos da cópia (`<id>.before` e `<id>.after`).
    pub id: String,
    pub tool_use_id: String,
    /// O arquivo alterado, em caminho completo.
    pub path: String,
    /// O arquivo não existia: o assistente criou ele.
    #[serde(default)]
    pub created: bool,
    /// Pastas que a gravação criou, da mais funda para a mais rasa.
    #[serde(default)]
    pub created_dirs: Vec<String>,
    /// O usuário já desfez esta alteração.
    #[serde(default)]
    pub undone: bool,
    /// O modelo já foi avisado do desfazer, na mensagem seguinte do usuário.
    #[serde(default)]
    pub told: bool,
}

/// Uma ferramenta que um auxiliar usou, como fica guardada na conversa.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperStep {
    pub summary: String,
    #[serde(default)]
    pub is_error: bool,
}

/// O que um auxiliar fez numa chamada de `delegate_task`: as ferramentas que
/// usou, quanto demorou e quantos tokens gastou. O modelo só recebe a resposta
/// final dele; isto é para o usuário poder conferir o caminho.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelperTrace {
    pub tool_use_id: String,
    #[serde(default)]
    pub steps: Vec<HelperStep>,
    #[serde(default)]
    pub elapsed_ms: u64,
    #[serde(default)]
    pub tokens: u64,
}

impl Turn {
    /// Texto visível do turno (sem raciocínio nem chamadas de ferramenta).
    pub fn text(&self) -> String {
        let mut out = String::new();
        for block in &self.content {
            if let Block::Text { text } = block {
                out.push_str(text);
            }
        }
        out
    }

    /// Rascunho do raciocínio, quando o modelo devolve.
    pub fn thinking(&self) -> String {
        let mut out = String::new();
        for block in &self.content {
            if let Block::Thinking { thinking, .. } = block {
                out.push_str(thinking);
            }
        }
        out
    }

    /// Chamadas de ferramenta do turno: (id, nome, entrada).
    pub fn tool_calls(&self) -> Vec<(String, String, Value)> {
        self.content
            .iter()
            .filter_map(|b| match b {
                Block::ToolUse { id, name, input } => {
                    Some((id.clone(), name.clone(), input.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// Resultados de ferramenta do turno: (id da chamada, conteúdo, é erro).
    pub fn tool_results(&self) -> Vec<(String, String, bool)> {
        self.content
            .iter()
            .filter_map(|b| match b {
                Block::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                } => Some((tool_use_id.clone(), content.clone(), *is_error)),
                _ => None,
            })
            .collect()
    }

    pub fn is_only_tool_results(&self) -> bool {
        !self.content.is_empty()
            && self
                .content
                .iter()
                .all(|b| matches!(b, Block::ToolResult { .. }))
    }

    /// Formato enviado à API: só papel e conteúdo.
    pub fn to_api(&self) -> Value {
        let content: Vec<Value> = self.content.iter().map(Block::to_api).collect();
        serde_json::json!({
            "role": self.role.as_str(),
            "content": content,
        })
    }
}

impl Block {
    /// O bloco como a API Messages o recebe.
    pub fn to_api(&self) -> Value {
        match self {
            // A imagem vai em base64, dentro de `source`.
            Block::Image {
                media_type, data, ..
            } => serde_json::json!({
                "type": "image",
                "source": {"type": "base64", "media_type": media_type, "data": data},
            }),
            other => serde_json::to_value(other).unwrap_or(Value::Null),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub messages: Vec<Turn>,
    /// Se a conversa está fixada no topo da lista.
    #[serde(default)]
    pub pinned: bool,
}

impl Conversation {
    pub fn new() -> Self {
        let now = now_secs();
        Conversation {
            id: new_id(),
            title: String::new(),
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
            pinned: false,
        }
    }

    /// Atualiza o título a partir da primeira mensagem do usuário.
    pub fn refresh_title(&mut self) {
        if let Some(first) = self
            .messages
            .iter()
            .find(|t| t.role == Role::User && !t.is_only_tool_results())
        {
            let text: String = first.text().trim().chars().take(60).collect();
            let text = text.replace('\n', " ");
            self.title = if first.text().chars().count() > 60 {
                format!("{text}…")
            } else {
                text
            };
        }
    }
}

/// A API recusa uma chamada de ferramenta sem o resultado correspondente. Se o
/// programa foi fechado no meio de um turno, completa o que ficou pendente.
pub fn repair_history(messages: &mut Vec<Turn>) -> bool {
    let mut changed = false;
    let mut i = 0;
    while i < messages.len() {
        if messages[i].role == Role::Assistant {
            let calls = messages[i].tool_calls();
            if !calls.is_empty() {
                let mut answered: HashSet<String> = HashSet::new();
                let mut j = i + 1;
                while j < messages.len() && messages[j].role == Role::User {
                    for (id, _, _) in messages[j].tool_results() {
                        answered.insert(id);
                    }
                    j += 1;
                }
                let missing: Vec<(String, String, Value)> = calls
                    .into_iter()
                    .filter(|(id, _, _)| !answered.contains(id))
                    .collect();
                if !missing.is_empty() {
                    let content = missing
                        .into_iter()
                        .map(|(id, name, _)| Block::ToolResult {
                            tool_use_id: id,
                            content: format!("A chamada de `{name}` foi interrompida antes de produzir resultado."),
                            is_error: true,
                        })
                        .collect();
                    messages.insert(
                        i + 1,
                        Turn {
                            role: Role::User,
                            content,
                            attachments: Vec::new(),
                            usage: None,
                            thinking_ms: None,
                            helper_traces: Vec::new(),
                            file_changes: Vec::new(),
                        },
                    );
                    changed = true;
                }
            }
        }
        i += 1;
    }
    changed
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

static COUNTER: AtomicU64 = AtomicU64::new(1);

/// Identificador único simples (sem dependências): timestamp em ms + contador.
pub fn new_id() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{ms:x}{n:x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_image_goes_to_the_api_in_base64() {
        let turn = Turn {
            role: Role::User,
            content: vec![
                Block::Text {
                    text: "o que há aqui?".to_string(),
                },
                Block::Image {
                    name: "Print.png".to_string(),
                    media_type: "image/png".to_string(),
                    data: "QUJD".to_string(),
                },
                Block::ToolResult {
                    tool_use_id: "c".to_string(),
                    content: "ok".to_string(),
                    is_error: false,
                },
            ],
            attachments: vec!["Print.png".to_string()],
            usage: None,
            thinking_ms: None,
            helper_traces: Vec::new(),
            file_changes: Vec::new(),
        };
        // Para a API, a imagem vai dentro de `source`; os outros blocos como estão.
        assert_eq!(
            turn.to_api(),
            json!({
                "role": "user",
                "content": [
                    {"type": "text", "text": "o que há aqui?"},
                    {"type": "image", "source": {
                        "type": "base64", "media_type": "image/png", "data": "QUJD"
                    }},
                    {"type": "tool_result", "tool_use_id": "c", "content": "ok", "is_error": false},
                ],
            })
        );
        // Na conversa guardada fica o nome também, e ela volta como veio.
        let saved = serde_json::to_value(&turn).unwrap();
        assert_eq!(saved["content"][1]["name"], "Print.png");
        let back: Turn = serde_json::from_value(saved).unwrap();
        assert!(matches!(
            &back.content[1],
            Block::Image { name, data, .. } if name == "Print.png" && data == "QUJD"
        ));
        assert_eq!(back.attachments, ["Print.png"]);
        // O texto da mensagem não inclui a imagem.
        assert_eq!(turn.text(), "o que há aqui?");
    }
}
