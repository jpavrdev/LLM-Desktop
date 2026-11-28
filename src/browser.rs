//! Navegador embutido: o que o assistente pode fazer com a página aberta.
//!
//! A página em si é desenhada pelo WebView2 do Windows, sempre na thread da
//! interface (ver `ui/browser.rs`). Este módulo é a metade que o agente usa: os
//! comandos que ele manda para aquela thread e os scripts que leem a página,
//! clicam e digitam.

use serde_json::{json, Value};
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::Duration;

/// Quanto o agente espera a interface responder a um comando.
pub const TIMEOUT: Duration = Duration::from_secs(60);

const MAX_LINKS: usize = 40;
const MAX_FIELDS: usize = 15;

#[derive(Debug, Clone)]
pub enum Command {
    Open {
        url: String,
    },
    Read,
    Click {
        target: Target,
    },
    Type {
        target: Target,
        text: String,
        submit: bool,
    },
    Back,
}

/// Como chegar a um elemento da página: pelo número que aparece na leitura da
/// página, pelo texto visível ou por um seletor CSS.
#[derive(Debug, Clone, Default)]
pub struct Target {
    pub index: Option<u64>,
    pub text: Option<String>,
    pub selector: Option<String>,
}

impl Target {
    fn from_input(input: &Value, text_key: &str) -> Result<Target, String> {
        let text = || {
            input[text_key]
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(String::from)
        };
        let selector = || {
            input["seletor"]
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(String::from)
        };
        let target = Target {
            index: input["indice"].as_u64(),
            text: text(),
            selector: selector(),
        };
        if target.index.is_none() && target.text.is_none() && target.selector.is_none() {
            return Err(
                "Diga onde está o elemento: use `indice` (o número da leitura da página), `texto` ou `seletor`."
                    .to_string(),
            );
        }
        Ok(target)
    }

    /// Os três valores como literais JavaScript (`null` quando ausentes).
    fn script_values(&self) -> String {
        format!(
            "const index = {}; const text = {}; const selector = {};",
            json!(self.index),
            json!(self.text),
            json!(self.selector)
        )
    }
}

pub type Reply = SyncSender<Result<String, String>>;
pub type Envelope = (Command, Reply);

/// Lado do agente: manda comandos para a thread da interface e espera a resposta.
#[derive(Clone)]
pub struct Handle {
    tx: std::sync::mpsc::Sender<Envelope>,
}

impl Handle {
    /// Devolve o lado do agente e o canal que a interface drena.
    pub fn new() -> (Handle, Receiver<Envelope>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (Handle { tx }, rx)
    }

    pub fn send(&self, command: Command) -> Result<String, String> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        self.tx
            .send((command, tx))
            .map_err(|_| "O navegador embutido não está disponível nesta execução.".to_string())?;
        rx.recv_timeout(TIMEOUT).map_err(|_| {
            "A interface demorou demais para atender ao comando do navegador.".to_string()
        })?
    }
}

/// Executa uma ferramenta de navegador pedida pelo modelo.
pub fn run(handle: Option<&Handle>, name: &str, input: &Value) -> Result<String, String> {
    let Some(handle) = handle else {
        return Err("O navegador embutido só existe na versão para Windows.".to_string());
    };
    match name {
        "browser_open" => {
            let url = input["url"]
                .as_str()
                .map(normalize_url)
                .filter(|url| !url.is_empty())
                .ok_or_else(|| "A chamada precisa do campo `url`.".to_string())?;
            handle.send(Command::Open { url })
        }
        "browser_read" => handle.send(Command::Read),
        "browser_click" => handle.send(Command::Click {
            target: Target::from_input(input, "texto")?,
        }),
        "browser_type" => {
            let text = input["texto"]
                .as_str()
                .ok_or_else(|| "A chamada precisa do campo `texto`.".to_string())?
                .to_string();
            Ok(handle.send(Command::Type {
                target: Target::from_input(input, "campo")?,
                text,
                submit: input["enviar"].as_bool().unwrap_or(false),
            })?)
        }
        "browser_back" => handle.send(Command::Back),
        other => Err(format!("Ferramenta de navegador desconhecida: `{other}`")),
    }
}

/// Texto solto vira busca; endereço sem esquema ganha `https://`.
pub fn normalize_url(input: &str) -> String {
    let input = input.trim();
    if input.is_empty() || input.contains("://") {
        return input.to_string();
    }
    let is_address =
        !input.contains(' ') && (input.contains('.') || input.starts_with("localhost"));
    if is_address {
        format!("https://{input}")
    } else {
        format!("https://www.bing.com/search?q={}", percent_encode(input))
    }
}

pub(crate) fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Funções que todos os scripts usam. As listas de links e de campos seguem
/// sempre a mesma ordem do documento, para os números não mudarem entre a
/// leitura, o clique e a digitação.
fn helpers() -> String {
    format!(
        r#"
const MAX_LINKS = {MAX_LINKS}, MAX_FIELDS = {MAX_FIELDS};
const visible = (el) => {{
  if (!el || !el.getBoundingClientRect) return false;
  const r = el.getBoundingClientRect();
  const s = getComputedStyle(el);
  return r.width > 0 && r.height > 0 && s.visibility !== "hidden" && s.display !== "none";
}};
const pageLinks = () => [...document.querySelectorAll("a[href]")]
  .filter((a) => visible(a) && !a.href.startsWith("javascript:"))
  .slice(0, MAX_LINKS);
const pageFields = () => [...document.querySelectorAll(
  "input:not([type=hidden]):not([type=submit]):not([type=button]):not([type=reset]), textarea, select, [contenteditable=true]"
)].filter(visible).slice(0, MAX_FIELDS);
const textOf = (el) => (el.innerText || el.textContent || el.value || "").trim().replace(/\s+/g, " ");
const fieldNames = (el) => [el.name, el.id, el.placeholder, el.getAttribute("aria-label"), el.getAttribute("name")]
  .map((v) => (v ? String(v).toLowerCase() : ""));
const bySelector = (selector) => {{
  try {{ return [...document.querySelectorAll(selector)].filter(visible)[0] || null; }}
  catch (e) {{ return {{ __invalid: true }}; }}
}};

"#
    )
}

fn script(body: &str) -> String {
    format!("(() => {{{}{}}})()", helpers(), body)
}

/// Lê a página: título, endereço, texto visível, links e campos numerados.
pub fn read_script() -> String {
    script(
        r#"
const clean = (s) => s.replace(/\r/g, "").replace(/[ \t]+\n/g, "\n").replace(/\n{3,}/g, "\n\n").replace(/[ \t]{2,}/g, " ");
const links = pageLinks().map((a, i) => ({ i, text: textOf(a).slice(0, 80), href: a.href }));
const inputs = pageFields().map((el, i) => ({
  i, tag: el.tagName.toLowerCase(), type: el.type || "",
  name: el.name || el.id || el.placeholder || el.getAttribute("aria-label") || "",
  value: String(el.value || "").slice(0, 60),
}));
return JSON.stringify({
  title: document.title || "",
  url: location.href,
  text: clean(document.body ? document.body.innerText : "").slice(0, 8000),
  links,
  inputs,
});
"#,
    )
}

pub fn click_script(target: &Target) -> String {
    script(&format!(
        r#"{values}
let el = null;
if (index !== null) el = pageLinks()[index] || null;
if (!el && text !== null) {{
  const wanted = text.toLowerCase();
  const candidates = [...document.querySelectorAll(
    "a, button, [role=button], [role=link], [role=menuitem], [role=tab], [role=option], [role=switch], input[type=submit], input[type=button], summary, label"
  )].filter(visible);
  el = candidates.find((c) => textOf(c).toLowerCase() === wanted)
    || candidates.find((c) => textOf(c).toLowerCase().includes(wanted))
    || null;
}}
if (!el && selector !== null) {{
  const found = bySelector(selector);
  if (found && found.__invalid) return JSON.stringify({{ error: "o seletor CSS é inválido" }});
  el = found;
}}
if (!el) return JSON.stringify({{ error: "nenhum link ou botão correspondente foi encontrado na página" }});
el.scrollIntoView({{ block: "center", inline: "center" }});
el.click();
return JSON.stringify({{ ok: true, tag: el.tagName.toLowerCase(), text: textOf(el).slice(0, 80) }});
"#,
        values = target.script_values()
    ))
}

pub fn type_script(target: &Target, text: &str, submit: bool) -> String {
    script(&format!(
        r#"{values}
const value = {value};
const submit = {submit};
let el = null;
if (index !== null) el = pageFields()[index] || null;
if (!el && text !== null) {{
  const wanted = text.toLowerCase();
  el = pageFields().find((f) => fieldNames(f).some((n) => n && n.includes(wanted))) || null;
  if (!el) {{
    const label = [...document.querySelectorAll("label")].filter(visible)
      .find((l) => textOf(l).toLowerCase().includes(wanted));
    if (label) el = (label.htmlFor && document.getElementById(label.htmlFor)) || label.querySelector("input, textarea, select");
  }}
}}
if (!el && selector !== null) {{
  const found = bySelector(selector);
  if (found && found.__invalid) return JSON.stringify({{ error: "o seletor CSS é inválido" }});
  el = found;
}}
if (!el) return JSON.stringify({{ error: "nenhum campo de formulário correspondente foi encontrado na página" }});
el.scrollIntoView({{ block: "center" }});
el.focus();
const tag = el.tagName.toLowerCase();
if (tag === "select") {{
  const option = [...el.options].find((o) => o.text.toLowerCase().includes(value.toLowerCase()));
  if (!option) return JSON.stringify({{ error: "o campo não tem uma opção com esse texto" }});
  el.value = option.value;
}} else if (el.isContentEditable) {{
  el.focus();
  document.execCommand("insertText", false, value);
}} else {{
  const proto = tag === "textarea" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, "value").set;
  setter.call(el, value);
}}
el.dispatchEvent(new Event("input", {{ bubbles: true }}));
el.dispatchEvent(new Event("change", {{ bubbles: true }}));
let sent = false;
if (submit) {{
  const form = el.form || el.closest("form");
  if (form && typeof form.requestSubmit === "function") {{ form.requestSubmit(); sent = "formulario"; }}
  else if (form) {{ form.submit(); sent = "formulario"; }}
  else {{ el.dispatchEvent(new KeyboardEvent("keydown", {{ key: "Enter", code: "Enter", keyCode: 13, bubbles: true }})); sent = "enter"; }}
}}
return JSON.stringify({{ ok: true, tag, name: el.name || el.id || "", sent }});
"#,
        values = target.script_values(),
        value = json!(text),
        submit = json!(submit),
    ))
}

/// O WebView2 devolve o resultado do script como um JSON; dentro dele vem a
/// string que o script retornou, que por sua vez é outro JSON.
fn unwrap(result: &str) -> Result<Value, String> {
    let inner: String = serde_json::from_str(result)
        .map_err(|_| "A página devolveu uma resposta que não consegui ler.".to_string())?;
    serde_json::from_str(&inner)
        .map_err(|_| "A página devolveu uma resposta que não consegui ler.".to_string())
}

/// Transforma a leitura da página no texto que o modelo recebe.
pub fn format_read(result: &str) -> Result<String, String> {
    let page = unwrap(result)?;
    let mut out = format!(
        "# {}\nEndereço: {}\n\n## Texto da página\n{}\n",
        page["title"].as_str().unwrap_or("Sem título"),
        page["url"].as_str().unwrap_or(""),
        page["text"].as_str().unwrap_or("")
    );
    if let Some(links) = page["links"].as_array() {
        if !links.is_empty() {
            out.push_str("\n## Links (para abrir, use o número em browser_click)\n");
            for link in links {
                out.push_str(&format!(
                    "[{}] {} -> {}\n",
                    link["i"],
                    link["text"].as_str().unwrap_or(""),
                    link["href"].as_str().unwrap_or("")
                ));
            }
        }
    }
    if let Some(inputs) = page["inputs"].as_array() {
        if !inputs.is_empty() {
            out.push_str(
                "\n## Campos de formulário (para digitar, use o número em browser_type)\n",
            );
            for field in inputs {
                out.push_str(&format!(
                    "[{}] <{} type=\"{}\"> nome=\"{}\" valor=\"{}\"\n",
                    field["i"],
                    field["tag"].as_str().unwrap_or(""),
                    field["type"].as_str().unwrap_or(""),
                    field["name"].as_str().unwrap_or(""),
                    field["value"].as_str().unwrap_or("")
                ));
            }
        }
    }
    Ok(out)
}

/// Transforma a resposta de um clique ou de uma digitação no texto do modelo.
pub fn format_action(result: &str) -> Result<String, String> {
    let value = unwrap(result)?;
    if let Some(error) = value["error"].as_str() {
        return Err(error.to_string());
    }
    Ok(match value["sent"].as_str() {
        Some("formulario") => "Texto digitado e formulário enviado.".to_string(),
        Some("enter") => "Texto digitado e Enter pressionado.".to_string(),
        _ => match value["text"].as_str() {
            Some(text) if !text.is_empty() => format!("Clicou em \"{text}\"."),
            _ => "Feito.".to_string(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_addresses_and_turns_text_into_search() {
        assert_eq!(normalize_url("example.com"), "https://example.com");
        assert_eq!(normalize_url(" example.com/a "), "https://example.com/a");
        assert_eq!(
            normalize_url("exemplo.org/a b"),
            "https://www.bing.com/search?q=exemplo.org%2Fa%20b"
        );
        assert_eq!(normalize_url("http://a.org"), "http://a.org");
        assert_eq!(
            normalize_url("vagas de dados"),
            "https://www.bing.com/search?q=vagas%20de%20dados"
        );
        assert_eq!(normalize_url("   "), "");
    }

    #[test]
    fn formats_what_the_page_returned() {
        let page = json!({
            "title": "Portal", "url": "https://example.org/", "text": "Bem-vindo.",
            "links": [{ "i": 0, "text": "Contato", "href": "https://example.org/contato" }],
            "inputs": [{ "i": 0, "tag": "input", "type": "search", "name": "q", "value": "" }]
        });
        let result = json!(page.to_string()).to_string();
        let text = format_read(&result).unwrap();
        assert!(text.contains("# Portal"));
        assert!(text.contains("[0] Contato -> https://example.org/contato"));
        assert!(text.contains("[0] <input type=\"search\"> nome=\"q\""));
    }

    #[test]
    fn reports_page_errors() {
        let result = json!(json!({ "error": "não achou" }).to_string()).to_string();
        assert_eq!(format_action(&result).unwrap_err(), "não achou");
        let ok = json!(json!({ "ok": true, "sent": "enter" }).to_string()).to_string();
        assert_eq!(
            format_action(&ok).unwrap(),
            "Texto digitado e Enter pressionado."
        );
    }

    #[test]
    fn scripts_carry_their_values_as_json() {
        let target = Target {
            index: Some(3),
            text: Some("a\"b".to_string()),
            selector: None,
        };
        let script = click_script(&target);
        assert!(script.contains("const index = 3; const text = \"a\\\"b\"; const selector = null;"));
        let typed = type_script(&Target::default(), "olá \"mundo\"", true);
        assert!(typed.contains("const value = \"olá \\\"mundo\\\"\";"));
        assert!(typed.contains("const submit = true;"));
        assert!(typed.starts_with("(() => {") && typed.ends_with("})()"));
    }

    #[test]
    fn a_target_needs_at_least_one_way_in() {
        assert!(Target::from_input(&json!({}), "texto").is_err());
        let target = Target::from_input(&json!({ "indice": 2 }), "texto").unwrap();
        assert_eq!(target.index, Some(2));
    }
}
