//! Artefatos: conteúdos que o assistente cria para serem vistos numa
//! pré-visualização ao lado da conversa, em vez de lidos no texto da resposta.
//!
//! O assistente chama a ferramenta `artifact` com o conteúdo inteiro. Ele fica
//! guardado na própria conversa, dentro da chamada, então não há arquivo
//! separado: a lista de artefatos de uma conversa é sempre recalculada a
//! partir do histórico. Chamadas com o mesmo id são versões do mesmo artefato.

use crate::model::{Role, Turn};
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Nome da ferramenta que cria e atualiza artefatos.
pub const TOOL: &str = "artifact";

/// Até onde vai um conteúdo, em caracteres. A pré-visualização recebe o texto
/// inteiro de uma vez, e isso já é maior do que qualquer artefato útil.
pub const MAX_CHARS: usize = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Html,
    Svg,
    Markdown,
}

impl Kind {
    /// O tipo pelo nome que vai na chamada da ferramenta.
    fn from_name(name: &str) -> Option<Kind> {
        match name {
            "text/html" => Some(Kind::Html),
            "image/svg+xml" => Some(Kind::Svg),
            "text/markdown" => Some(Kind::Markdown),
            _ => None,
        }
    }

    /// O que aparece na tela.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Html => "HTML",
            Kind::Svg => "SVG",
            Kind::Markdown => "Markdown",
        }
    }

    /// O que é, para o aviso do painel.
    pub fn description(self) -> &'static str {
        match self {
            Kind::Html => "Página HTML",
            Kind::Svg => "Desenho SVG",
            Kind::Markdown => "Documento Markdown",
        }
    }

    /// A extensão com que o artefato é salvo.
    pub fn extension(self) -> &'static str {
        match self {
            Kind::Html => "html",
            Kind::Svg => "svg",
            Kind::Markdown => "md",
        }
    }
}

/// Uma chamada da ferramenta, já conferida.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    pub content: String,
}

/// O id do artefato em letras minúsculas, com hífen no lugar do resto. `None`
/// quando não sobra nada.
fn clean_id(raw: &str) -> Option<String> {
    let mut id = String::new();
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if !id.ends_with('-') {
            id.push('-');
        }
        if id.chars().count() == 48 {
            break;
        }
    }
    let id = id.trim_matches('-').to_string();
    (!id.is_empty()).then_some(id)
}

/// Confere a entrada de uma chamada da ferramenta. `call` é o id da chamada:
/// é ele que nomeia o artefato quando o modelo não manda um id.
pub fn parse(call: &str, input: &Value) -> Result<Created, String> {
    let text = |key: &str| {
        input[key]
            .as_str()
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let id = clean_id(&text("id")).unwrap_or_else(|| call.to_string());
    let kind = Kind::from_name(&text("type")).ok_or_else(|| {
        "Tipos aceitos: `text/html`, `image/svg+xml` e `text/markdown`.".to_string()
    })?;
    let title = text("title");
    if title.is_empty() {
        return Err("A chamada precisa do campo `title`, com um título curto.".to_string());
    }
    let content = input["content"].as_str().ok_or_else(|| {
        "A chamada precisa do campo `content`, com o conteúdo inteiro.".to_string()
    })?;
    if content.trim().is_empty() {
        return Err("`content` está vazio: mande o conteúdo inteiro do artefato.".to_string());
    }
    let size = content.chars().count();
    if size > MAX_CHARS {
        return Err(format!(
            "O conteúdo tem {size} caracteres; o máximo de um artefato é {MAX_CHARS}."
        ));
    }
    Ok(Created {
        id,
        title: title.chars().take(120).collect(),
        kind,
        content: content.to_string(),
    })
}

/// Uma versão do artefato.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub title: String,
    pub kind: Kind,
    pub content: String,
    /// A chamada da ferramenta que criou esta versão.
    pub call: String,
}

/// Um artefato e as suas versões, na ordem em que foram criadas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub id: String,
    pub versions: Vec<Version>,
}

impl Artifact {
    /// A última versão, que é a que a pré-visualização mostra por padrão.
    pub fn latest(&self) -> &Version {
        self.versions
            .last()
            .expect("artefato sempre tem uma versão")
    }
}

/// Põe mais uma versão na lista: no artefato do mesmo id, se ele já existia,
/// ou num artefato novo.
pub fn add(list: &mut Vec<Artifact>, created: &Created, call: &str) {
    let version = Version {
        title: created.title.clone(),
        kind: created.kind,
        content: created.content.clone(),
        call: call.to_string(),
    };
    match list.iter_mut().find(|artifact| artifact.id == created.id) {
        Some(artifact) => artifact.versions.push(version),
        None => list.push(Artifact {
            id: created.id.clone(),
            versions: vec![version],
        }),
    }
}

/// Os artefatos de uma conversa: uma versão para cada chamada da ferramenta
/// que deu certo.
pub fn from_history(messages: &[Turn]) -> Vec<Artifact> {
    let mut list = Vec::new();
    for (index, turn) in messages.iter().enumerate() {
        if turn.role != Role::Assistant {
            continue;
        }
        for (call, name, input) in turn.tool_calls() {
            if name != TOOL || !succeeded(messages, index, &call) {
                continue;
            }
            if let Ok(created) = parse(&call, &input) {
                add(&mut list, &created, &call);
            }
        }
    }
    list
}

/// Se a chamada tem resultado sem erro nos turnos de usuário que respondem ao
/// turno `from`.
fn succeeded(messages: &[Turn], from: usize, call: &str) -> bool {
    for turn in messages.iter().skip(from + 1) {
        if turn.role != Role::User {
            break;
        }
        for (id, _, is_error) in turn.tool_results() {
            if id == call {
                return !is_error;
            }
        }
    }
    false
}

/// A página que a pré-visualização mostra para um conteúdo. Documento em
/// Markdown não tem página: o aplicativo mesmo o desenha.
pub fn document(kind: Kind, content: &str) -> Option<String> {
    match kind {
        Kind::Html => Some(html_page(content)),
        Kind::Svg => Some(format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><style>{SVG_STYLE}</style>\
             </head><body>{content}</body></html>"
        )),
        Kind::Markdown => None,
    }
}

/// Página HTML do assistente, com o conjunto de caracteres declarado. Sem a
/// declaração, o navegador adivinha e os acentos se perdem.
fn html_page(content: &str) -> String {
    let lower = content.to_ascii_lowercase();
    if lower.contains("charset") {
        return content.to_string();
    }
    const META: &str = "<meta charset=\"utf-8\">";
    match lower.find("<head") {
        Some(at) => match lower[at..].find('>') {
            // `to_ascii_lowercase` não muda o tamanho do texto em bytes.
            Some(end) => format!(
                "{}{META}{}",
                &content[..at + end + 1],
                &content[at + end + 1..]
            ),
            None => format!("{META}{content}"),
        },
        None => format!("{META}{content}"),
    }
}

const SVG_STYLE: &str = "html,body{height:100%;margin:0;background:#fff}\
body{display:flex;align-items:center;justify-content:center;overflow:auto;padding:24px;\
box-sizing:border-box}svg{max-width:100%;max-height:100%}";

/// Nome de arquivo para salvar o artefato: o título em letras minúsculas, com
/// hífen no lugar do resto, e a extensão do tipo.
pub fn file_name(title: &str, kind: Kind) -> String {
    let base = clean_id(title).unwrap_or_else(|| "artefato".to_string());
    format!("{base}.{}", kind.extension())
}

/// Identifica o conteúdo que está na pré-visualização: muda quando muda a
/// versão ou o texto dela.
pub fn fingerprint(id: &str, version: usize, content: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    (id, version, content).hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Block;
    use serde_json::json;

    fn turn(role: Role, content: Vec<Block>) -> Turn {
        Turn {
            role,
            content,
            attachments: Vec::new(),
            usage: None,
            thinking_ms: None,
            helper_traces: Vec::new(),
            file_changes: Vec::new(),
        }
    }

    fn call(id: &str, input: Value) -> Block {
        Block::ToolUse {
            id: id.to_string(),
            name: TOOL.to_string(),
            input,
        }
    }

    fn result(id: &str, is_error: bool) -> Block {
        Block::ToolResult {
            tool_use_id: id.to_string(),
            content: "ok".to_string(),
            is_error,
        }
    }

    /// Uma chamada certa.
    fn page() -> Value {
        json!({"id": "painel", "type": "text/html", "title": "Painel de vendas", "content": "<p>oi</p>"})
    }

    #[test]
    fn a_call_needs_type_title_and_content() {
        let ok = parse("c1", &page()).unwrap();
        assert_eq!(
            ok,
            Created {
                id: "painel".to_string(),
                title: "Painel de vendas".to_string(),
                kind: Kind::Html,
                content: "<p>oi</p>".to_string(),
            }
        );
        // Sem id, vale o da chamada.
        assert_eq!(
            parse(
                "call_7",
                &json!({"type": "text/html", "title": "T", "content": "x"})
            )
            .unwrap()
            .id,
            "call_7"
        );
        // Id solto vira texto limpo.
        assert_eq!(parse("c", &json!({"id": "  Painel De Vendas! ", "type": "text/html", "title": "T", "content": "x"})).unwrap().id, "painel-de-vendas");
        assert_eq!(clean_id("---"), None);
        // O que falta é dito.
        let missing = |input: Value| parse("c", &input).unwrap_err();
        assert!(missing(json!({"type": "text/html", "title": "T"})).contains("`content`"));
        assert!(missing(json!({"type": "text/html", "content": "x"})).contains("`title`"));
        assert!(
            missing(json!({"type": "application/x-nada", "title": "T", "content": "x"}))
                .contains("Tipos aceitos")
        );
        assert!(
            missing(json!({"type": "text/html", "title": "T", "content": "   "})).contains("vazio")
        );
        let big = json!({"type": "text/html", "title": "T", "content": "x".repeat(MAX_CHARS + 1)});
        assert!(missing(big).contains("caracteres"));
    }

    #[test]
    fn the_artifacts_of_a_conversation_come_from_its_calls() {
        let first =
            json!({"id": "painel", "type": "text/html", "title": "Painel", "content": "v1"});
        let second =
            json!({"id": "painel", "type": "text/html", "title": "Painel v2", "content": "v2"});
        let drawing =
            json!({"id": "fluxo", "type": "image/svg+xml", "title": "Fluxo", "content": "<svg/>"});
        let refused =
            json!({"id": "recusado", "type": "text/html", "title": "Recusado", "content": "x"});
        let history = vec![
            turn(
                Role::Assistant,
                vec![call("a", first.clone()), call("b", drawing.clone())],
            ),
            turn(Role::User, vec![result("a", false), result("b", false)]),
            turn(Role::Assistant, vec![call("c", second.clone())]),
            turn(Role::User, vec![result("c", false)]),
            // Chamada que deu erro não vira artefato.
            turn(Role::Assistant, vec![call("d", refused.clone())]),
            turn(Role::User, vec![result("d", true)]),
        ];
        let list = from_history(&history);
        assert_eq!(list.len(), 2, "{list:?}");
        assert_eq!(list[0].id, "painel");
        assert_eq!(
            list[0].versions.len(),
            2,
            "mesmo id: versões do mesmo artefato"
        );
        assert_eq!(list[0].latest().content, "v2");
        assert_eq!(list[0].latest().call, "c");
        assert_eq!(
            (list[1].id.as_str(), list[1].latest().kind),
            ("fluxo", Kind::Svg)
        );

        // Ainda sem resultado (execução em andamento): também não conta.
        assert!(from_history(&[turn(Role::Assistant, vec![call("a", first.clone())])]).is_empty());
        // A mesma coisa, alimentando a lista aos poucos, como a interface faz
        // durante a execução.
        let mut live = Vec::new();
        add(&mut live, &parse("a", &first).unwrap(), "a");
        add(&mut live, &parse("c", &second).unwrap(), "c");
        add(&mut live, &parse("b", &drawing).unwrap(), "b");
        assert_eq!(live[0], list[0]);
        assert_eq!(live[1].id, "fluxo");
    }

    #[test]
    fn each_kind_becomes_a_page_with_the_accents_intact() {
        // HTML sem a declaração do conjunto de caracteres ganha uma.
        assert_eq!(
            html_page("<!DOCTYPE html><html><HEAD><title>Relatório</title></head><body>ção</body></html>"),
            "<!DOCTYPE html><html><HEAD><meta charset=\"utf-8\"><title>Relatório</title></head><body>ção</body></html>"
        );
        // Já declarado: fica como está.
        let declared = "<html><head><meta charset=\"iso-8859-1\"></head></html>";
        assert_eq!(html_page(declared), declared);
        // Sem <head>: entra na frente.
        assert_eq!(
            html_page("<p>ção</p>"),
            "<meta charset=\"utf-8\"><p>ção</p>"
        );

        let svg = document(Kind::Svg, "<svg viewBox=\"0 0 10 10\"></svg>").unwrap();
        assert!(
            svg.starts_with("<!doctype html>")
                && svg.contains("utf-8")
                && svg.ends_with("<svg viewBox=\"0 0 10 10\"></svg></body></html>")
        );
        assert!(document(Kind::Html, "<p>oi</p>").is_some());

        // Documento em Markdown não tem página: o aplicativo mesmo o desenha.
        assert_eq!(document(Kind::Markdown, "# Título"), None);
    }

    #[test]
    fn the_file_name_follows_the_title_and_the_type() {
        assert_eq!(
            file_name("Painel de vendas: 2026!", Kind::Html),
            "painel-de-vendas-2026.html"
        );
        assert_eq!(
            file_name("Fluxo do sistema", Kind::Svg),
            "fluxo-do-sistema.svg"
        );
        assert_eq!(file_name("---", Kind::Markdown), "artefato.md");
    }

    #[test]
    fn the_fingerprint_changes_with_version_or_content() {
        let base = fingerprint("a", 0, "x");
        assert_eq!(base, fingerprint("a", 0, "x"));
        assert_ne!(base, fingerprint("a", 1, "x"));
        assert_ne!(base, fingerprint("a", 0, "y"));
        assert_ne!(base, fingerprint("b", 0, "x"));
    }
}
