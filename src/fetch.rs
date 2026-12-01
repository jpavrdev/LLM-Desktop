//! Leitura de páginas da web sem o navegador embutido: um pedido HTTP simples
//! e a conversão do HTML em texto.
//!
//! Só os auxiliares usam (ver `helper`), para lerem várias páginas ao mesmo
//! tempo sem tomar a tela do usuário: o navegador embutido é um só e fica com
//! o assistente principal. Página feita com JavaScript, que só ganha texto
//! depois de rodar no navegador, volta quase vazia por aqui.

use crate::browser::normalize_url;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::time::Duration;

/// Quanto esperar pelo site.
const TIMEOUT: Duration = Duration::from_secs(25);
/// Até onde baixar. Página maior que isso não é texto que valha ler inteiro.
const MAX_BYTES: usize = 2 * 1024 * 1024;
/// Até onde ir no texto da página.
const MAX_CHARS: usize = 20_000;
/// Quantos links listar.
const MAX_LINKS: usize = 40;

/// Lê a página de `input`: um endereço, ou termos que viram uma busca. Devolve
/// título, texto e links, como a leitura do navegador embutido.
pub fn read(input: &str) -> Result<String, String> {
    let url = normalize_url(input);
    if url.is_empty() {
        return Err(
            "A chamada precisa do endereço da página, ou dos termos de uma busca.".to_string(),
        );
    }
    check_address(&url)?;
    let response = ureq::get(&url)
        .set("User-Agent", "Mozilla/5.0 (compatible; GLM-Desktop)")
        .set(
            "Accept",
            "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5",
        )
        .set("Accept-Language", "pt-BR,pt;q=0.9,en;q=0.8")
        .timeout(TIMEOUT)
        .call()
        .map_err(|error| match error {
            ureq::Error::Status(code, _) => {
                format!("O site respondeu com HTTP {code} para `{url}`.")
            }
            other => format!("Não consegui chegar a `{url}`: {other}"),
        })?;

    let content_type = response.content_type().to_string();
    let final_url = response.get_url().to_string();
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("A leitura de `{final_url}` falhou: {error}"))?;
    let truncated = bytes.len() > MAX_BYTES;
    bytes.truncate(MAX_BYTES);

    let (mime, charset) = content_kind(&content_type);
    let readable = mime.is_empty()
        || mime.starts_with("text/")
        || mime.contains("html")
        || mime.contains("xml")
        || mime.contains("json");
    if !readable || bytes.starts_with(b"%PDF") {
        return Err(format!(
            "`{final_url}` não devolve uma página de texto, e sim `{mime}`. \
             Para abrir no navegador embutido, peça ao assistente principal."
        ));
    }
    let charset = if charset.is_empty() {
        declared_in_page(&bytes)
    } else {
        charset
    };
    let body = decode(&bytes, &charset);

    // Texto puro e JSON já são texto: vão como estão.
    let plain = mime.starts_with("text/plain") || mime.contains("json");
    let mut out = if plain {
        let mut out = format!("# {final_url}\nEndereço: {final_url}\n\n## Texto da página\n");
        out.push_str(&cut(body.trim(), MAX_CHARS));
        out
    } else {
        let page = html_to_text(&body, &final_url);
        let mut out = format!(
            "# {}\nEndereço: {final_url}\n\n## Texto da página\n",
            if page.title.trim().is_empty() {
                "Sem título"
            } else {
                page.title.trim()
            }
        );
        if page.text.is_empty() {
            out.push_str(
                "(A página não tem texto que dê para ler sem o navegador. \
                 Ela pode ser feita com JavaScript.)",
            );
        } else {
            out.push_str(&cut(&page.text, MAX_CHARS));
        }
        if !page.links.is_empty() {
            out.push_str("\n\n## Links (para ler um, use o endereço com fetch_page)\n");
            let mut listed = 0;
            for (text, href) in &page.links {
                if listed == MAX_LINKS {
                    let rest = page.links.len() - listed;
                    out.push_str(&format!("… (mais {rest} links, não listados)\n"));
                    break;
                }
                out.push_str(&format!("[{listed}] {text} -> {href}\n"));
                listed += 1;
            }
        }
        out
    };
    if truncated {
        out.push_str("\n(A página é grande e foi cortada.)\n");
    }
    Ok(out)
}

/// Só páginas abertas da web. Endereço da própria máquina ou da rede local
/// fica de fora: esta leitura não aparece na tela, e não é jeito de alcançar
/// serviços que só existem ali (servidor local de modelo, roteador).
fn check_address(url: &str) -> Result<(), String> {
    let Some((scheme, _)) = url.split_once("://") else {
        return Err("Só leio páginas que começam com http:// ou https://.".to_string());
    };
    if !matches!(scheme, "http" | "https") {
        return Err(format!(
            "Só leio páginas http e https, não `{scheme}`. Peça ao assistente principal."
        ));
    }
    let host = host_of(url).unwrap_or("");
    let inside = host.is_empty()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.parse::<IpAddr>().is_ok_and(is_inside)
        // Um nome de fora pode apontar para dentro da rede.
        || resolves_inside(host, port_of(url));
    if inside {
        return Err(format!(
            "Por segurança não leio endereços da própria máquina nem da rede local (`{host}`)."
        ));
    }
    Ok(())
}

/// Se um endereço é da própria máquina ou de uma rede fechada.
fn is_inside(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => inside_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => inside_v4(v4),
            None => {
                let first = u16::from(v6.octets()[0]) << 8 | u16::from(v6.octets()[1]);
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    // fc00::/7 (rede fechada) e fe80::/10 (link local)
                    || first & 0xfe00 == 0xfc00
                    || first & 0xffc0 == 0xfe80
            }
        },
    }
}

fn inside_v4(v4: Ipv4Addr) -> bool {
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_unspecified()
}

/// Se o nome resolve para um endereço de dentro. Sem resposta do servidor de
/// nomes, não é possível saber: a conexão em seguida também vai falhar.
fn resolves_inside(host: &str, port: u16) -> bool {
    (host, port)
        .to_socket_addrs()
        .map(|mut addresses| addresses.any(|address| is_inside(address.ip())))
        .unwrap_or(false)
}

/// O nome do computador dentro do endereço, sem usuário, porta nem colchetes.
fn host_of(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    if let Some(end) = authority.find(']') {
        return Some(authority[..end].trim_start_matches('['));
    }
    Some(authority.split(':').next()?)
}

/// A porta do endereço, ou a padrão do esquema.
fn port_of(url: &str) -> u16 {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // No IPv6 a porta vem depois de `]`; nos outros, depois do último `:`.
    let port_text = match authority.rsplit_once(']') {
        Some((_, after)) => after.strip_prefix(':'),
        None => authority.rsplit_once(':').map(|(_, port)| port),
    };
    port_text
        .and_then(|port| port.parse().ok())
        .unwrap_or(if url.starts_with("http://") { 80 } else { 443 })
}

/// Tipo e conjunto de caracteres declarados no cabeçalho da resposta, como
/// `text/html` e `utf-8` em `text/html; charset=utf-8`.
fn content_kind(content_type: &str) -> (String, String) {
    let mut mime = String::new();
    let mut charset = String::new();
    for (index, part) in content_type.split(';').enumerate() {
        let part = part.trim();
        if index == 0 {
            mime = part.to_ascii_lowercase();
        } else if let Some(value) = part
            .split_once('=')
            .filter(|(name, _)| name.trim().eq_ignore_ascii_case("charset"))
            .map(|(_, value)| value)
        {
            charset = value.trim().trim_matches('"').to_ascii_lowercase();
        }
    }
    (mime, charset)
}

/// Conjunto de caracteres declarado no próprio HTML (`<meta charset>`), nos
/// primeiros bytes da página.
fn declared_in_page(bytes: &[u8]) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
    let Some(at) = head.find("charset") else {
        return String::new();
    };
    let after = head[at + "charset".len()..].trim_start();
    let Some(after) = after.strip_prefix('=') else {
        return String::new();
    };
    after
        .trim_start()
        .trim_start_matches([' ', '"', '\''])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect()
}

/// O texto da resposta. É UTF-8, salvo em site antigo que declare outro
/// conjunto latino: aí cada byte vira a letra correspondente.
fn decode(bytes: &[u8], charset: &str) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) if charset.is_empty() || is_latin(charset) => {
            bytes.iter().map(|&byte| byte as char).collect()
        }
        Err(_) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn is_latin(charset: &str) -> bool {
    charset.contains("8859") || charset.contains("1252") || charset.contains("latin")
}

/// Texto até `max` caracteres, com um aviso quando corta.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max).collect();
    let total = text.chars().count();
    format!("{kept}\n… (texto cortado: a página tem {total} caracteres)")
}

/// O que interessa numa página.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Page {
    pub title: String,
    pub text: String,
    /// Texto e endereço de cada link, na ordem em que aparecem.
    pub links: Vec<(String, String)>,
}

/// Elementos cujo conteúdo é texto corrido até o fechamento, sem marcação
/// dentro (scripts, estilos…). O que há dentro deles não é da página.
const RAW: [&str; 9] = [
    "script", "style", "noscript", "template", "svg", "iframe", "canvas", "object", "textarea",
];

/// Elementos inteiros que não trazem conteúdo: menus e rodapés de site.
const IGNORED: [&str; 4] = ["nav", "footer", "aside", "dialog"];

/// O que abre parágrafo: fica uma linha em branco antes.
const PARAGRAPH: [&str; 15] = [
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "table",
    "ul",
    "ol",
    "pre",
    "blockquote",
    "form",
    "section",
    "article",
];

/// O que quebra linha, sem linha em branco.
const BLOCK: [&str; 22] = [
    "div",
    "li",
    "tr",
    "dt",
    "dd",
    "dl",
    "main",
    "header",
    "figure",
    "figcaption",
    "details",
    "summary",
    "fieldset",
    "legend",
    "address",
    "center",
    "option",
    "hr",
    "thead",
    "tbody",
    "tfoot",
    "caption",
];

/// Um elemento cujo conteúdo não interessa. `open` diz quantos dele ainda
/// estão por fechar, para parar no fechamento certo quando um está dentro do
/// outro.
struct Skipped {
    name: String,
    open: usize,
}

/// Transforma o HTML em título, texto e links, mais ou menos como o texto
/// visível da página. `base` é o endereço dela, para completar os links.
pub(crate) fn html_to_text(html: &str, base: &str) -> Page {
    let bytes = html.as_bytes();
    let lower = html.to_ascii_lowercase();
    let mut page = Page::default();
    let mut out = String::new();
    // Link aberto: onde o texto dele começa em `out`, e para onde aponta.
    let mut link: Option<(usize, String)> = None;
    let mut skipped: Option<Skipped> = None;
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] != b'<' {
            let start = i;
            while i < bytes.len() && bytes[i] != b'<' && bytes[i] != b'&' {
                i += 1;
            }
            if i == start {
                // Uma entidade como `&amp;`.
                match entity(&html[i..]) {
                    Some((text, used)) => {
                        // Dentro de um elemento ignorado, o texto não entra.
                        if skipped.is_none() {
                            out.push_str(&text);
                        }
                        i += used;
                    }
                    None => {
                        if skipped.is_none() {
                            out.push('&');
                        }
                        i += 1;
                    }
                }
            } else if skipped.is_none() {
                out.push_str(&html[start..i]);
            }
            continue;
        }

        // Daqui em diante é marcação, a começar de `<`.
        if html[i..].starts_with("<!--") {
            i = lower[i + 4..]
                .find("-->")
                .map_or(bytes.len(), |at| i + 4 + at + 3);
            continue;
        }
        if html[i..].starts_with("<!") || html[i..].starts_with("<?") {
            i = lower[i..].find('>').map_or(bytes.len(), |at| i + at + 1);
            continue;
        }
        let Some(end) = tag_end(bytes, i) else {
            // Marcação sem fechar no fim da página: o que sobra não é texto.
            break;
        };
        let after = bytes.get(i + 1).copied().unwrap_or(b'>');
        if !after.is_ascii_alphabetic() && after != b'/' {
            // Um `<` que não é marcação, como em "a < b".
            out.push('<');
            i += 1;
            continue;
        }
        let is_end = after == b'/';
        let name_at = i + 1 + usize::from(is_end);
        let name_len = lower[name_at..end]
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-' || *byte == b'_')
            .count();
        let name = &lower[name_at..name_at + name_len];
        let attributes = &html[name_at + name_len..end - 1];
        let self_closing = bytes[end - 2] == b'/';
        i = end;

        // Texto corrido: pula até o fechamento, mesmo dentro do que já foi
        // ignorado (um script pode ter `</nav>` escrito no meio).
        if !is_end && RAW.contains(&name) {
            let (_, next) = raw_text(&lower, html, i, name);
            i = next;
            if skipped.is_none() {
                line_break(&mut out);
            }
            continue;
        }

        // Dentro de um elemento ignorado: só conta onde ele fecha.
        if let Some(state) = &mut skipped {
            if state.name == name {
                if is_end || self_closing {
                    state.open -= 1;
                    if state.open == 0 {
                        skipped = None;
                    }
                } else {
                    state.open += 1;
                }
            }
            continue;
        }

        if is_end {
            match name {
                "a" => {
                    if let Some((start, href)) = link.take() {
                        if !href.is_empty() {
                            let entry = (link_label(&out[start..]), href);
                            if !page.links.contains(&entry) {
                                page.links.push(entry);
                            }
                        }
                    }
                }
                "td" | "th" => out.push('\t'),
                _ => {}
            }
            if PARAGRAPH.contains(&name) || BLOCK.contains(&name) {
                line_break(&mut out);
            }
            continue;
        }

        if name == "title" {
            let (text, next) = raw_text(&lower, html, i, "title");
            page.title = unescape(text.trim());
            i = next;
            continue;
        }
        if IGNORED.contains(&name) || hidden(attributes) {
            skipped = Some(Skipped {
                name: name.to_string(),
                open: 1,
            });
            line_break(&mut out);
            continue;
        }
        match name {
            "a" => {
                if link.is_none() {
                    if let Some(href) = attribute(attributes, "href") {
                        link = Some((out.len(), resolve(base, &unescape(&href))));
                    }
                }
            }
            "br" => out.push('\n'),
            _ => {}
        }
        if PARAGRAPH.contains(&name) {
            blank_line(&mut out);
        } else if BLOCK.contains(&name) {
            line_break(&mut out);
        }
    }

    page.text = tidy(&out);
    page
}

/// Onde termina a marcação que começa em `from` (um `<`): logo depois do `>`,
/// sem contar os que aparecem dentro de aspas.
fn tag_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut quote = b' ';
    for (at, &byte) in bytes.iter().enumerate().skip(from + 1) {
        match byte {
            b'"' | b'\'' if quote == b' ' => quote = byte,
            b'"' | b'\'' if byte == quote => quote = b' ',
            b'>' if quote == b' ' => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// O conteúdo de um elemento de texto corrido (como `script`) e onde ele
/// termina. Sem fechamento, vai até o fim.
fn raw_text<'a>(lower: &str, html: &'a str, from: usize, name: &str) -> (&'a str, usize) {
    let Some(at) = lower[from..].find(&format!("</{name}")) else {
        return (&html[from..], html.len());
    };
    let end = from + at;
    let next = lower[end..].find('>').map_or(html.len(), |at| end + at + 1);
    (&html[from..end], next)
}

/// Se o elemento nasce escondido, ou é menu, aviso ou diálogo pelo papel:
/// conteúdo que não ajuda a entender a página.
fn hidden(attributes: &str) -> bool {
    let boolean = attributes
        .split_whitespace()
        .any(|field| field == "hidden" || field.starts_with("hidden="));
    let aria = attribute(attributes, "aria-hidden")
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("true"));
    boolean || aria || decoration(attributes)
}

fn decoration(attributes: &str) -> bool {
    matches!(
        attribute(attributes, "role")
            .as_deref()
            .map(|role| role.trim().to_ascii_lowercase())
            .as_deref(),
        Some(
            "navigation"
                | "banner"
                | "complementary"
                | "dialog"
                | "alertdialog"
                | "alert"
                | "menu"
                | "menubar"
                | "toolbar"
                | "tooltip"
                | "contentinfo"
        )
    )
}

/// O valor de um atributo, ainda com as entidades por decodificar.
fn attribute(attributes: &str, wanted: &str) -> Option<String> {
    let lower = attributes.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(wanted) {
        let start = from + at;
        from = start + wanted.len();
        // Tem de ser um atributo inteiro: antes há um espaço, e depois vem `=`.
        if start > 0 && !lower.as_bytes()[start - 1].is_ascii_whitespace() {
            continue;
        }
        let rest = attributes[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let value = rest.trim_start();
        let quote = value.as_bytes().first().copied().unwrap_or(b' ');
        if quote == b'"' || quote == b'\'' {
            let end = value[1..].find(quote as char)?;
            return Some(value[1..1 + end].to_string());
        }
        let end = value
            .find(char::is_whitespace)
            .unwrap_or(value.len())
            .min(value.find('>').unwrap_or(value.len()));
        return Some(value[..end].to_string());
    }
    None
}

/// O endereço de um link em forma completa, a partir do da página. Vazio
/// quando não leva a lugar nenhum que dê para abrir (âncora, JavaScript).
fn resolve(base: &str, href: &str) -> String {
    let href = href.trim();
    if href.starts_with("http://") || href.starts_with("https://") {
        return unwrap_redirect(href.to_string());
    }
    if let Some(rest) = href.strip_prefix("//") {
        let scheme = base
            .split_once("://")
            .map_or("https:", |(scheme, _)| scheme);
        return unwrap_redirect(format!("{scheme}://{}", normalize_path(rest)));
    }
    // Onde começa o caminho, depois do nome do computador.
    let host_end = base.find("://").map_or(0, |at| at + 3);
    let path_start = base[host_end..]
        .find(['/', '?', '#'])
        .map_or(base.len(), |at| host_end + at);
    let origin = &base[..path_start];
    // O caminho da página, sem a busca nem a âncora.
    let page_path = base[path_start..].split(['?', '#']).next().unwrap_or("");

    if href.starts_with('/') {
        return format!("{origin}{}", normalize_path(href));
    }
    if href.is_empty() || href.starts_with('#') || href.starts_with("javascript:") {
        return String::new();
    }
    if href.contains(':') {
        return href.to_string();
    }
    if href.starts_with('?') {
        // Só a busca muda: o caminho é o mesmo.
        return format!("{origin}{page_path}{href}");
    }
    // Caminho relativo ao da página: sai da pasta dele.
    let directory = match page_path.rfind('/') {
        Some(at) => &page_path[..=at],
        None => "/",
    };
    format!("{origin}{}", normalize_path(&format!("{directory}{href}")))
}

/// Os sites de busca devolvem links que passam por eles, com o endereço de
/// destino codificado dentro. Para o modelo ler a página de verdade, o link
/// tem de ser o destino.
fn unwrap_redirect(url: String) -> String {
    let Some((prefix, query)) = url.split_once('?') else {
        return url;
    };
    let parameter = |wanted: &str| {
        query.split('&').find_map(|pair| {
            let (name, value) = pair.split_once('=')?;
            (name == wanted).then_some(value)
        })
    };
    let bing = prefix.starts_with("https://www.bing.com/ck/a")
        || prefix.starts_with("http://www.bing.com/ck/a");
    let duck = [
        "https://duckduckgo.com/l/",
        "https://html.duckduckgo.com/l/",
    ]
    .iter()
    .any(|start| prefix.starts_with(start));
    let target = if bing {
        // `u=a1` seguido do endereço em base64 para URLs.
        parameter("u")
            .and_then(|value| value.strip_prefix("a1"))
            .and_then(base64_url)
    } else if duck {
        parameter("uddg").and_then(percent_decode)
    } else {
        None
    };
    match target {
        Some(target) if target.starts_with("http://") || target.starts_with("https://") => target,
        _ => url,
    }
}

/// Texto em base64 para URLs (sem padding), como os navegadores usam.
fn base64_url(text: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for c in text.chars() {
        let value = match c {
            'A'..='Z' => u32::from(c as u8 - b'A'),
            'a'..='z' => u32::from(c as u8 - b'a') + 26,
            '0'..='9' => u32::from(c as u8 - b'0') + 52,
            '-' => 62,
            '_' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    String::from_utf8(out).ok()
}

/// Texto com `%XX` no lugar de cada byte especial.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'%' {
            // Cada escape tem dois dígitos; pela metade, não é um escape válido.
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(if byte == b'+' { b' ' } else { byte });
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Tira do caminho os `.` e `..`, como os navegadores fazem.
fn normalize_path(path: &str) -> String {
    let (path, query) = match path.find('?') {
        Some(at) => (&path[..at], &path[at..]),
        None => (path, ""),
    };
    let mut kept: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                kept.pop();
            }
            other => kept.push(other),
        }
    }
    let mut out = kept.join("/");
    if path.starts_with('/') || out.is_empty() {
        out.insert(0, '/');
    }
    if path.ends_with('/') && !out.ends_with('/') {
        out.push('/');
    }
    out.push_str(query);
    out
}

const NAMED: &[(&str, &str)] = &[
    ("amp;", "&"),
    ("lt;", "<"),
    ("gt;", ">"),
    ("quot;", "\""),
    ("apos;", "'"),
    ("nbsp;", "\u{a0}"),
    ("ensp;", " "),
    ("emsp;", " "),
    ("thinsp;", " "),
    ("shy;", ""),
    ("copy;", "©"),
    ("reg;", "®"),
    ("trade;", "™"),
    ("deg;", "°"),
    ("micro;", "µ"),
    ("para;", "¶"),
    ("sect;", "§"),
    ("middot;", "·"),
    ("bull;", "•"),
    ("hellip;", "…"),
    ("mdash;", "—"),
    ("ndash;", "–"),
    ("lsquo;", "‘"),
    ("rsquo;", "’"),
    ("ldquo;", "“"),
    ("rdquo;", "”"),
    ("laquo;", "«"),
    ("raquo;", "»"),
    ("euro;", "€"),
    ("pound;", "£"),
    ("yen;", "¥"),
    ("cent;", "¢"),
    ("times;", "×"),
    ("divide;", "÷"),
    ("rarr;", "→"),
    ("larr;", "←"),
    ("uarr;", "↑"),
    ("darr;", "↓"),
    ("aacute;", "á"),
    ("agrave;", "à"),
    ("acirc;", "â"),
    ("atilde;", "ã"),
    ("auml;", "ä"),
    ("aring;", "å"),
    ("aelig;", "æ"),
    ("ccedil;", "ç"),
    ("eacute;", "é"),
    ("egrave;", "è"),
    ("ecirc;", "ê"),
    ("euml;", "ë"),
    ("iacute;", "í"),
    ("igrave;", "ì"),
    ("icirc;", "î"),
    ("ntilde;", "ñ"),
    ("oacute;", "ó"),
    ("ograve;", "ò"),
    ("ocirc;", "ô"),
    ("otilde;", "õ"),
    ("ouml;", "ö"),
    ("uacute;", "ú"),
    ("ugrave;", "ù"),
    ("ucirc;", "û"),
    ("uuml;", "ü"),
    ("Aacute;", "Á"),
    ("Agrave;", "À"),
    ("Acirc;", "Â"),
    ("Atilde;", "Ã"),
    ("Aring;", "Å"),
    ("AElig;", "Æ"),
    ("Ccedil;", "Ç"),
    ("Eacute;", "É"),
    ("Egrave;", "È"),
    ("Ecirc;", "Ê"),
    ("Iacute;", "Í"),
    ("Ntilde;", "Ñ"),
    ("Oacute;", "Ó"),
    ("Otilde;", "Õ"),
    ("Ouml;", "Ö"),
    ("Uacute;", "Ú"),
    ("Uuml;", "Ü"),
    ("ordf;", "ª"),
    ("ordm;", "º"),
];

/// A entidade que começa em `rest` (que começa com `&`): seu texto e quantos
/// bytes ocupa. `None` quando não é uma entidade.
fn entity(rest: &str) -> Option<(String, usize)> {
    let semi = rest[1..].find(';')?;
    if semi == 0 || semi > 8 {
        return None;
    }
    // `semi` conta a partir do `&`, então o corpo vai até o `;` seguinte.
    let body = &rest[1..=semi + 1];
    let text = if let Some(number) = body.strip_prefix('#') {
        let number = &number[..number.len() - 1];
        let value = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => number.parse::<u32>().ok(),
        }?;
        char::from_u32(value).unwrap_or('\u{fffd}').to_string()
    } else {
        NAMED
            .iter()
            .find(|(name, _)| *name == body)
            .map(|(_, text)| text.to_string())?
    };
    Some((text, semi + 2))
}

/// O texto com as entidades decodificadas.
fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        match entity(tail) {
            Some((decoded, used)) => {
                out.push_str(&decoded);
                rest = &tail[used..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn line_break(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn blank_line(out: &mut String) {
    if out.is_empty() || out.ends_with("\n\n") {
        return;
    }
    out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
}

/// Espaços repetidos viram um só, e sobra no máximo uma linha em branco entre
/// dois blocos.
fn tidy(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in text.split(['\n', '\r']) {
        let mut clean = String::new();
        let mut spaced = false;
        for c in line.chars() {
            if c == '\t' {
                if !clean.ends_with('\t') {
                    clean.push('\t');
                }
                spaced = false;
            } else if c.is_whitespace() {
                if !spaced && !clean.is_empty() {
                    clean.push(' ');
                }
                spaced = true;
            } else {
                clean.push(c);
                spaced = false;
            }
        }
        let clean = clean.trim_end().to_string();
        if clean.is_empty() {
            if lines.last().is_some_and(|last| !last.is_empty()) {
                lines.push(String::new());
            }
        } else {
            lines.push(clean);
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

/// O texto de um link como aparece na lista: uma linha só, e curto.
fn link_label(text: &str) -> String {
    let text = tidy(text)
        .split('\n')
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        return "(sem texto)".to_string();
    }
    let kept: String = text.chars().take(80).collect();
    if text.chars().count() > 80 {
        format!("{kept}…")
    } else {
        kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://exemplo.com.br/guia/intro.html";

    #[test]
    fn turns_html_into_title_text_and_links() {
        let html = r##"<!DOCTYPE html>
<html lang="pt-BR"><head><meta charset="utf-8"><title>Guia de Rust &amp; ureq</title>
<style>body { color: red }</style>
<script>var a = "</div>"; if (1 < 2) { alert("oi"); }</script></head>
<body>
<nav><a href="/">Início</a> <a href="/blog">Blog</a></nav>
<header><a class="logo" href='https://exemplo.com.br'>Exemplo</a></header>
<main>
<h1>Primeiros passos</h1>
<p>O ureq é <b>leve</b> e tem suporte a&nbsp;gzip.
Veja <a href="../api.html">a API</a> e <a href="https://docs.rs/ureq">a documentação</a>.</p>
<ul><li>Primeiro item</li><li>Segundo &lt;item&gt;</li></ul>
<table><tr><td>Nome</td><td>Preço</td></tr><tr><td>SSD</td><td>R$ 500</td></tr></table>
<div hidden><a href="/oculto">Não aparecer</a>conteúdo oculto</div>
<div aria-hidden="true">cookie banner</div>
<div role="navigation"><a href="/menu">Menu</a></div>
<p>Se a &lt; b, então a &gt; 0. H2O &#61; &#x1F600;</p>
<a href="mailto:oi@exemplo.com.br">Fale conosco</a>
<a href="javascript:void(0)">Clique aqui</a>
<a href="#topo">Topo</a>
<a href="/guia/api.html">a API</a>
</main>
<footer>Rodapé do site</footer>
</body></html>"##;

        let page = html_to_text(html, BASE);
        assert_eq!(page.title, "Guia de Rust & ureq");

        assert_eq!(
            page.text,
            "Exemplo\n\
             \n\
             Primeiros passos\n\
             \n\
             O ureq é leve e tem suporte a gzip.\n\
             Veja a API e a documentação.\n\
             \n\
             Primeiro item\n\
             Segundo <item>\n\
             \n\
             Nome\tPreço\n\
             SSD\tR$ 500\n\
             \n\
             Se a < b, então a > 0. H2O = 😀\n\
             \n\
             Fale conosco\n\
             Clique aqui\n\
             Topo\n\
             a API"
        );

        // Ordem do documento, sem repetir, sem o que está escondido e sem os
        // links que não levam a página alguma.
        assert_eq!(
            page.links,
            vec![
                ("Exemplo".to_string(), "https://exemplo.com.br".to_string()),
                (
                    "a API".to_string(),
                    "https://exemplo.com.br/api.html".to_string()
                ),
                (
                    "a documentação".to_string(),
                    "https://docs.rs/ureq".to_string()
                ),
                (
                    "Fale conosco".to_string(),
                    "mailto:oi@exemplo.com.br".to_string()
                ),
                (
                    "a API".to_string(),
                    "https://exemplo.com.br/guia/api.html".to_string()
                ),
            ]
        );
    }

    #[test]
    fn stops_ignoring_at_the_right_closing_tag() {
        // Um menu dentro do outro: o primeiro `</nav>` não encerra o de fora.
        let html = "<nav>menu<a>um</a><nav>submenu<b>dois</b></nav>ainda menu</nav><p>Texto</p>";
        assert_eq!(html_to_text(html, BASE).text, "Texto");
        assert!(html_to_text(html, BASE).links.is_empty());

        // Marcação que não fecha no fim da página não vira texto.
        assert_eq!(
            html_to_text("<p>Antes</p><div class=\"a", BASE).text,
            "Antes"
        );

        // `<script>` até o fechamento dele, mesmo com `</div>` no meio.
        assert_eq!(
            html_to_text("<script>if (a</div>) {}</SCRIPT><p>Depois</p>", BASE).text,
            "Depois"
        );
        // ...inclusive dentro de um elemento ignorado.
        assert_eq!(
            html_to_text("<nav>a<script>x</nav>y</script>b</nav><p>Ok</p>", BASE).text,
            "Ok"
        );
    }

    #[test]
    fn counts_nested_ignored_elements() {
        // O elemento ignorado tem outro igual dentro: o primeiro fechamento
        // não encerra o de fora.
        let html = "<aside>fora<aside>dentro</aside>ainda fora</aside><p>Conteúdo</p>";
        assert_eq!(html_to_text(html, BASE).text, "Conteúdo");
        // O mesmo nome fora dele não confunde.
        let html = "<nav><div>a</div></nav><div><nav>b</nav>c</div>";
        assert_eq!(html_to_text(html, BASE).text, "c");
    }

    #[test]
    fn keeps_text_that_only_looks_like_markup() {
        // `<b</p>` é lido como marcação, como num navegador: o resto some.
        assert_eq!(html_to_text("<p>Se a <b</p>", BASE).text, "Se a");
        assert_eq!(
            html_to_text("<p>a < 3 e 5 > 2</p>", BASE).text,
            "a < 3 e 5 > 2"
        );
        assert_eq!(
            html_to_text("<p title=\"x>y\">Texto</p>", BASE).text,
            "Texto"
        );
        // Título sem fechar e página vazia.
        assert_eq!(html_to_text("", BASE), Page::default());
        assert_eq!(
            html_to_text("<title>Sem fechamento", BASE).title,
            "Sem fechamento"
        );
    }

    #[test]
    fn reads_attributes() {
        assert_eq!(
            attribute(" class=\"logo\" HREF ='https://a.com/?x=1&amp;y=2'", "href"),
            Some("https://a.com/?x=1&amp;y=2".to_string())
        );
        // `data-href` não é `href`.
        assert_eq!(
            attribute("data-href=\"x\" href=\"y\"", "href"),
            Some("y".to_string())
        );
        assert_eq!(attribute("hrefless id=\"a\"", "href"), None);
        assert_eq!(attribute(" href=/a b=1", "href"), Some("/a".to_string()));

        assert!(hidden(" hidden"));
        assert!(hidden(" aria-hidden=\"TRUE\""));
        assert!(hidden(" role=\" Navigation \""));
        assert!(!hidden(" class=\"menu\""));
        assert!(!hidden(" data-hidden=\"1\""));
        assert!(!hidden(" aria-hidden=\"false\""));
    }

    #[test]
    fn resolves_link_addresses() {
        let base = "https://exemplo.com.br/guia/intro.html?x=1#a";
        assert_eq!(resolve(base, "https://a.com/b"), "https://a.com/b");
        assert_eq!(resolve(base, "//cdn.com/x.js"), "https://cdn.com/x.js");
        assert_eq!(resolve(base, "/sobre"), "https://exemplo.com.br/sobre");
        assert_eq!(
            resolve(base, "api.html"),
            "https://exemplo.com.br/guia/api.html"
        );
        assert_eq!(
            resolve(base, "./api.html"),
            "https://exemplo.com.br/guia/api.html"
        );
        assert_eq!(resolve(base, "../x"), "https://exemplo.com.br/x");
        assert_eq!(resolve(base, "../../../x"), "https://exemplo.com.br/x");
        assert_eq!(
            resolve(base, "?q=a"),
            "https://exemplo.com.br/guia/intro.html?q=a"
        );
        assert_eq!(resolve(base, "#topo"), "");
        assert_eq!(resolve(base, "javascript:void(0)"), "");
        assert_eq!(resolve(base, "mailto:a@b.com"), "mailto:a@b.com");
        // Página na raiz do site, sem barra no fim.
        assert_eq!(resolve("https://a.com", "b.html"), "https://a.com/b.html");
        assert_eq!(
            resolve("https://a.com/pasta/", "b.html"),
            "https://a.com/pasta/b.html"
        );
        assert_eq!(resolve("https://a.com", "/x"), "https://a.com/x");
        assert_eq!(resolve("http://a.com", "//b.com/x"), "http://b.com/x");
    }

    #[test]
    fn search_result_links_point_to_the_destination() {
        // O Bing codifica o destino em base64 depois de `a1`.
        let bing =
            "https://www.bing.com/ck/a?!&&p=3ce6&ptn=3&u=a1aHR0cHM6Ly9kb2NzLnJzL3VyZXEv&ntb=1";
        assert_eq!(resolve(BASE, bing), "https://docs.rs/ureq/");
        // O DuckDuckGo codifica em %XX.
        let duck =
            "https://duckduckgo.com/l/?uddg=https%3A%2F%2Fgithub.com%2Falgesten%2Fureq&rut=1";
        assert_eq!(resolve(BASE, duck), "https://github.com/algesten/ureq");
        // Fora desses casos, o endereço fica como está.
        for url in [
            "https://www.bing.com/images/search?q=a",
            "https://example.com/?u=a1bm9v",
            "https://example.com/?uddg=https%3A%2F%2Fa.com",
            "https://www.bing.com/ck/a?u=a1____",
        ] {
            assert_eq!(resolve(BASE, url), url);
        }
        assert_eq!(
            base64_url("aHR0cHM6Ly9kb2NzLnJzL3VyZXE"),
            Some("https://docs.rs/ureq".to_string())
        );
        assert_eq!(base64_url("b-*-_-"), None);
        assert_eq!(percent_decode("a%20b+c%2Bd"), Some("a b c+d".to_string()));
        assert_eq!(percent_decode("a%2"), None);
        assert_eq!(percent_decode("caf%C3%A9"), Some("café".to_string()));
    }

    #[test]
    fn reads_only_open_web_addresses() {
        for url in [
            "https://example.com",
            "http://example.com/a?b=1#c",
            "https://172.15.0.1",
            "https://172.32.0.1",
        ] {
            check_address(url).unwrap_or_else(|error| panic!("{url}: {error}"));
        }
        for url in [
            "https://localhost",
            "http://localhost:11434/api/tags",
            "http://127.0.0.1:8080/",
            "http://10.0.0.5/",
            "http://192.168.1.1/",
            "http://172.16.0.1/",
            "http://172.31.255.255/",
            "http://169.254.169.254/latest/meta-data",
            "http://[::1]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[fd00::1]:8080/",
            "http://[fe80::1]/",
            "http://usuario:senha@127.0.0.1/",
            "http://meupc.local/",
            "http://servidor.localhost/",
            "http://servidor.internal/",
            "http://0.0.0.0/",
            "file:///C:/Windows/win.ini",
            "ftp://example.com/",
            "https:///caminho",
        ] {
            assert!(check_address(url).is_err(), "deveria recusar {url}");
        }
        assert_eq!(host_of("http://u:s@[::1]:8080/a?b"), Some("::1"));
        assert_eq!(port_of("http://[::1]:8080/a"), 8080);
        assert_eq!(port_of("http://a.com/a"), 80);
        assert_eq!(port_of("https://a.com:8443/a"), 8443);
        assert_eq!(port_of("https://u:p@a.com/a"), 443);
    }

    #[test]
    fn reads_the_declared_charset() {
        assert_eq!(
            content_kind("text/html; charset=ISO-8859-1"),
            ("text/html".to_string(), "iso-8859-1".to_string())
        );
        assert_eq!(
            content_kind("application/json"),
            ("application/json".to_string(), String::new())
        );
        assert_eq!(
            declared_in_page(b"<html><head><meta charset=\"windows-1252\">"),
            "windows-1252"
        );
        assert_eq!(
            declared_in_page(
                b"<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=ISO-8859-1\">"
            ),
            "iso-8859-1"
        );
        assert_eq!(
            declared_in_page(b"<html><head><title>Sem charset</title>"),
            ""
        );
        // Site antigo em português: cada byte vira a letra dele.
        assert_eq!(decode(b"cora\xe7\xe3o", "iso-8859-1"), "coração");
        assert_eq!(decode(b"cora\xe7\xe3o", ""), "coração");
        assert_eq!(decode("coração".as_bytes(), ""), "coração");
    }

    #[test]
    fn decodes_entities() {
        // O que não termina em `;` não é entidade e fica como está.
        assert_eq!(
            unescape("a &amp; b &lt;c&gt; &quot;d&quot; &#65;&#x42; &ccedil; &desconhecida; &amp"),
            "a & b <c> \"d\" AB ç &desconhecida; &amp"
        );
        assert_eq!(unescape("sem entidades"), "sem entidades");
    }

    #[test]
    fn cuts_long_text_with_a_notice() {
        assert_eq!(cut("abc", 10), "abc");
        let text = "x".repeat(20);
        assert_eq!(
            cut(&text, 10),
            format!(
                "{}\n… (texto cortado: a página tem 20 caracteres)",
                "x".repeat(10)
            )
        );
    }

    /// Lê uma página de verdade. Fica desativado: rode com `cargo test --
    /// --ignored --nocapture`.
    #[test]
    #[ignore]
    fn reads_a_real_page() {
        let page = read("https://example.com/").unwrap();
        eprintln!("{page}");
        assert!(page.contains("# Example Domain"), "{page}");
        assert!(
            page.contains("This domain is for use in documentation examples"),
            "{page}"
        );
    }

    /// Uma busca devolve resultados com os endereços deles.
    #[test]
    #[ignore]
    fn reads_a_search_results_page() {
        let page = read("ureq rust http client").unwrap();
        eprintln!("{}", &page[..page.len().min(3500)]);
        assert!(
            page.contains("https://docs.rs/ureq"),
            "{}",
            &page[..page.len().min(4000)]
        );
    }
}
