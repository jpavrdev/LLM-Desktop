//! Outros serviços de IA além da Z.ai: onde cada um atende, por qual formato
//! de API o aplicativo fala com ele e como ler a lista de modelos com a chave
//! do usuário. Assim, para usar a própria IA, basta colar a chave.

use crate::config::Source;
use serde_json::Value;
use std::time::Duration;

/// Um serviço de IA conhecido.
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    /// Endereço base das chamadas de conversa.
    pub base: &'static str,
    /// O formato de API do serviço.
    pub source: Source,
    /// Contexto comum aos modelos do serviço, em tokens. É uma aproximação
    /// para o aviso de contexto; o limite exato muda de modelo para modelo.
    pub context: u32,
    /// Onde se cria uma chave.
    pub site: &'static str,
}

/// Os serviços conhecidos. A ordem é a dos botões na janela "Outras IAs".
pub const PROVIDERS: [Provider; 8] = [
    Provider {
        id: "openai",
        name: "OpenAI",
        base: "https://api.openai.com/v1",
        source: Source::OpenAi,
        context: 128_000,
        site: "https://platform.openai.com/api-keys",
    },
    Provider {
        id: "anthropic",
        name: "Claude",
        base: "https://api.anthropic.com",
        source: Source::Anthropic,
        context: 200_000,
        site: "https://console.anthropic.com/settings/keys",
    },
    Provider {
        id: "gemini",
        name: "Gemini",
        base: "https://generativelanguage.googleapis.com/v1beta/openai",
        source: Source::OpenAi,
        context: 1_000_000,
        site: "https://aistudio.google.com/apikey",
    },
    Provider {
        id: "deepseek",
        name: "DeepSeek",
        base: "https://api.deepseek.com/v1",
        source: Source::OpenAi,
        context: 128_000,
        site: "https://platform.deepseek.com/api_keys",
    },
    Provider {
        id: "groq",
        name: "Groq",
        base: "https://api.groq.com/openai/v1",
        source: Source::OpenAi,
        context: 128_000,
        site: "https://console.groq.com/keys",
    },
    Provider {
        id: "mistral",
        name: "Mistral",
        base: "https://api.mistral.ai/v1",
        source: Source::OpenAi,
        context: 128_000,
        site: "https://console.mistral.ai/api-keys",
    },
    Provider {
        id: "openrouter",
        name: "OpenRouter",
        base: "https://openrouter.ai/api/v1",
        source: Source::OpenAi,
        context: 128_000,
        site: "https://openrouter.ai/keys",
    },
    Provider {
        id: "xai",
        name: "xAI",
        base: "https://api.x.ai/v1",
        source: Source::OpenAi,
        context: 128_000,
        site: "https://console.x.ai",
    },
];

/// Um modelo que o serviço oferece.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    pub id: String,
    /// Nome de capa para a interface.
    pub label: String,
}

/// Nomes de modelos que não conversam (embeddings, áudio, imagem…) e que por
/// isso não interessam na lista.
const NOT_CHAT: [&str; 10] = [
    "embed",
    "tts",
    "whisper",
    "transcribe",
    "audio",
    "dall-e",
    "image",
    "moderation",
    "realtime",
    "computer-use",
];

/// Lê os modelos que um serviço oferece a esta chave. `provider` é o
/// identificador dele em [`PROVIDERS`], ou "outro" para um endereço digitado
/// pelo usuário, e `address` é o endereço base das chamadas de conversa.
pub fn list(
    provider: &str,
    address: &str,
    source: Source,
    key: &str,
) -> Result<Vec<Offered>, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Cole a chave do serviço para ver os modelos.".to_string());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout(Duration::from_secs(40))
        .build();
    let value = if provider == "gemini" {
        // O Gemini não lista no endereço compatível com a OpenAI; a lista dele
        // tem outro formato e aceita a chave no cabeçalho próprio.
        let url = "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000";
        get(&agent, url, &[("x-goog-api-key", key)], "o Google")?
    } else if source == Source::Anthropic {
        let url = format!("{}/v1/models?limit=1000", origin_of(address));
        get(
            &agent,
            &url,
            &[("x-api-key", key), ("anthropic-version", "2023-06-01")],
            "a Anthropic",
        )?
    } else {
        let base = crate::openai::normalize_base_url(address);
        if base == "http://" || base.is_empty() {
            return Err("Digite o endereço do serviço.".to_string());
        }
        let bearer = format!("Bearer {key}");
        get(
            &agent,
            &format!("{base}/models"),
            &[("Authorization", bearer.as_str())],
            "o serviço",
        )?
    };
    Ok(parse(provider, &value))
}

fn get(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(&str, &str)],
    who: &str,
) -> Result<Value, String> {
    let mut request = agent.get(url).set("Accept", "application/json");
    for (name, value) in headers {
        request = request.set(name, value);
    }
    match request.call() {
        Ok(response) => {
            let text = response
                .into_string()
                .map_err(|e| format!("Não consegui ler a resposta: {e}"))?;
            serde_json::from_str(&text)
                .map_err(|e| format!("A resposta de {who} não é a esperada: {e}"))
        }
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let detail = crate::api::describe_error(&text);
            // A maioria recusa a chave inválida com 401 ou 403; o Gemini, com 400.
            if crate::api::is_key_problem(code, &detail) {
                return Err(crate::api::key_refused(&detail));
            }
            // Só a primeira linha do erro: o resto costuma ser um pedido de
            // ajuda em inglês, que não ajuda quem só quer saber o que houve.
            let first = detail.lines().next().unwrap_or("").trim().to_string();
            Err(if first.is_empty() {
                format!("{who} respondeu com erro (HTTP {code}).")
            } else {
                format!("{who} respondeu com erro: {first} (HTTP {code}).")
            })
        }
        Err(ureq::Error::Transport(_)) => Err(format!(
            "Não consegui falar com {who}. Confira a conexão com a internet."
        )),
    }
}

/// Tira da resposta os modelos que servem para conversar.
fn parse(provider: &str, value: &Value) -> Vec<Offered> {
    let mut offered: Vec<Offered> = if provider == "gemini" {
        value["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|model| {
                // Só os que geram texto; há modelos de embedding e de áudio na lista.
                model["supportedGenerationMethods"]
                    .as_array()
                    .is_none_or(|methods| {
                        methods
                            .iter()
                            .any(|method| method.as_str() == Some("generateContent"))
                    })
            })
            .filter_map(|model| {
                let id = model["name"].as_str()?.trim_start_matches("models/");
                Some(Offered {
                    id: id.to_string(),
                    label: model["displayName"]
                        .as_str()
                        .map(String::from)
                        .unwrap_or_else(|| crate::openai::pretty_name(id)),
                })
            })
            .collect()
    } else {
        value["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|model| {
                let id = model["id"].as_str()?;
                if NOT_CHAT.iter().any(|word| id.contains(word)) {
                    return None;
                }
                Some(Offered {
                    label: model["display_name"]
                        .as_str()
                        .map(String::from)
                        .unwrap_or_else(|| crate::openai::pretty_name(id)),
                    id: id.to_string(),
                })
            })
            .collect()
    };
    offered.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    offered.dedup_by(|a, b| a.id == b.id);
    offered
}

/// Tira o `/v1` do fim do endereço, quando tem: é o formato que o cliente da
/// API Messages espera (ele mesmo completa com `/v1/messages`).
pub fn trim_v1(address: &str) -> String {
    let address = address.trim().trim_end_matches('/');
    match address.strip_suffix("/v1") {
        Some(rest) => rest.to_string(),
        None => address.to_string(),
    }
}

/// Só o servidor do endereço, sem o caminho.
fn origin_of(address: &str) -> String {
    let address = address.trim().trim_end_matches('/');
    match address.find("://") {
        Some(at) => {
            let rest = &address[at + 3..];
            match rest.find('/') {
                Some(slash) => address[..at + 3 + slash].to_string(),
                None => address.to_string(),
            }
        }
        None => address.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::sync::mpsc::Receiver;

    #[test]
    fn the_known_services_are_consistent() {
        let mut seen = std::collections::HashSet::new();
        for provider in &PROVIDERS {
            assert!(seen.insert(provider.id), "id repetido: {}", provider.id);
            assert!(provider.base.starts_with("https://"), "{}", provider.name);
            assert!(provider.site.starts_with("https://"), "{}", provider.name);
            assert!(provider.context > 0);
            // O Gemini conversa no formato da OpenAI, mas o Claude não.
            assert_eq!(
                provider.source == Source::Anthropic,
                provider.id == "anthropic"
            );
        }
    }

    #[test]
    fn reads_the_lists_of_each_service() {
        // OpenAI, Groq, Mistral, OpenRouter…: uma lista só de identificadores.
        let openai = json!({"object":"list","data":[
            {"id":"text-embedding-3-large","object":"model"},
            {"id":"gpt-5.4","object":"model"},
            {"id":"whisper-1","object":"model"},
            {"id":"o3","object":"model"}
        ]});
        assert_eq!(
            parse("openai", &openai),
            // Em ordem de nome; os que não conversam (embedding, áudio) ficam fora.
            vec![
                Offered {
                    id: "gpt-5.4".to_string(),
                    label: "GPT 5.4".to_string()
                },
                Offered {
                    id: "o3".to_string(),
                    label: "O3".to_string()
                },
            ]
        );

        // Claude: traz também o nome de exibição.
        let claude = json!({"data":[{"id":"claude-opus-4-6","display_name":"Claude Opus 4.6"},
                                    {"id":"claude-sonnet-4-6","display_name":"Claude Sonnet 4.6"}],"has_more":false});
        assert_eq!(
            parse("anthropic", &claude)
                .into_iter()
                .map(|model| model.label)
                .collect::<Vec<_>>(),
            ["Claude Opus 4.6", "Claude Sonnet 4.6"]
        );

        // Gemini: a lista é outro formato, e traz modelos que não conversam.
        let gemini = json!({"models":[
            {"name":"models/gemini-2.5-pro","displayName":"Gemini 2.5 Pro",
             "supportedGenerationMethods":["generateContent","countTokens"]},
            {"name":"models/text-embedding-004","displayName":"Embedding",
             "supportedGenerationMethods":["embedContent"]}
        ]});
        assert_eq!(
            parse("gemini", &gemini),
            vec![Offered {
                id: "gemini-2.5-pro".to_string(),
                label: "Gemini 2.5 Pro".to_string()
            }]
        );
    }

    /// Um servidor de mentira que devolve o pedido recebido pelo canal.
    fn fake_server(body: &str) -> (String, Receiver<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let body = body.to_string();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let n = stream.read(&mut buffer).unwrap();
                assert!(n > 0);
                request.extend_from_slice(&buffer[..n]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&request).to_string());
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body.as_bytes()).unwrap();
            stream.flush().unwrap();
        });
        (address, rx)
    }

    #[test]
    fn asks_the_service_for_its_models_with_the_key() {
        let (address, sent) = fake_server(r#"{"data":[{"id":"gpt-5.4"},{"id":"o3"}]}"#);
        let models = list("openai", &address, Source::OpenAi, " sk-teste ").unwrap();
        let request = sent.recv().unwrap();
        assert!(request.starts_with("GET /v1/models "), "{request}");
        assert!(
            request.contains("Authorization: Bearer sk-teste\r\n"),
            "a chave vai no pedido:\n{request}"
        );
        assert_eq!(models.len(), 2);

        // Sem chave, nem tenta.
        assert!(list("openai", &address, Source::OpenAi, "  ").is_err());
    }

    #[test]
    fn origin_keeps_only_the_server() {
        assert_eq!(
            origin_of("https://api.anthropic.com/"),
            "https://api.anthropic.com"
        );
        assert_eq!(
            origin_of("https://exemplo.com/api/anthropic"),
            "https://exemplo.com"
        );
        assert_eq!(
            trim_v1("https://api.anthropic.com/v1/"),
            "https://api.anthropic.com"
        );
        assert_eq!(
            trim_v1("https://api.z.ai/api/anthropic"),
            "https://api.z.ai/api/anthropic"
        );
    }

    /// Contra os serviços de verdade, com uma chave que não existe: cada um
    /// recusa, e o aviso tem de dizer que o problema é a chave. Roda com
    /// `cargo test -- --ignored --nocapture`; não gasta nada.
    #[test]
    #[ignore]
    fn real_services_refuse_a_fake_key_with_a_clear_message() {
        for provider in &PROVIDERS {
            let result = list(
                provider.id,
                provider.base,
                provider.source,
                "chave-que-nao-existe",
            );
            if provider.id == "openrouter" {
                // O catálogo do OpenRouter é público: lista mesmo sem chave.
                eprintln!("{}: catálogo público", provider.name);
                assert!(
                    result.as_ref().is_ok_and(|models| !models.is_empty()),
                    "{result:?}"
                );
                continue;
            }
            let error = result.expect_err("uma chave falsa não pode ser aceita");
            eprintln!("{}: {error}", provider.name);
            assert!(
                error.contains("chave"),
                "{} deveria dizer que a chave foi recusada: {error}",
                provider.name
            );
        }
        // A conversa também, pelos dois formatos de API.
        let chat =
            crate::openai::Client::new(PROVIDERS[0].base, "chave-que-nao-existe", "gpt-5.4", 64);
        let error = chat.stream("sistema", &[], &[], &mut |_| true).unwrap_err();
        eprintln!("conversa (OpenAI): {error}");
        assert!(error.contains("chave"), "{error}");
        let claude = crate::api::Client::new(
            PROVIDERS[1].base,
            "chave-que-nao-existe",
            "claude-sonnet-4-5",
            64,
        );
        let error = claude
            .stream("sistema", &[], &[], &mut |_| true)
            .unwrap_err();
        eprintln!("conversa (Claude): {error}");
        assert!(error.contains("chave"), "{error}");
    }
}
