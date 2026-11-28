//! Extrai texto de arquivos anexados (texto, PDF, Word, PowerPoint e Excel).

use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;
use zip::ZipArchive;

/// Limite de caracteres por arquivo anexado, para não estourar o contexto.
const MAX_CHARS: usize = 120_000;

pub fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Lê o arquivo e devolve o texto, já truncado se for muito grande.
pub fn extract(path: &Path) -> Result<String, String> {
    let raw = read_raw(path)?;
    let (text, truncated) = truncate(&raw);
    if truncated {
        Ok(format!(
            "{text}\n\n[Arquivo truncado: só as primeiras {MAX_CHARS} caracteres foram incluídas.]"
        ))
    } else {
        Ok(text)
    }
}

fn read_raw(path: &Path) -> Result<String, String> {
    match extension(path).as_str() {
        "pdf" => {
            pdf_extract::extract_text(path).map_err(|e| format!("Não consegui ler o PDF: {e}"))
        }
        "docx" => read_docx(path),
        "pptx" => read_pptx(path),
        "xlsx" => read_xlsx(path),
        _ => read_text(path),
    }
}

fn read_text(path: &Path) -> Result<String, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| format!("Não consegui abrir: {e}"))?
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Não consegui ler: {e}"))?;
    if bytes.iter().take(8192).any(|&b| b == 0) {
        return Err("Esse formato de arquivo binário ainda não é suportado.".to_string());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn truncate(text: &str) -> (String, bool) {
    if text.chars().count() <= MAX_CHARS {
        (text.to_string(), false)
    } else {
        (text.chars().take(MAX_CHARS).collect(), true)
    }
}

fn open_zip(path: &Path) -> Result<ZipArchive<File>, String> {
    let file = File::open(path).map_err(|e| format!("Não consegui abrir: {e}"))?;
    ZipArchive::new(file).map_err(|e| format!("Arquivo corrompido ou inválido: {e}"))
}

fn zip_text<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> Option<String> {
    let mut entry = zip.by_name(name).ok()?;
    let mut text = String::new();
    entry.read_to_string(&mut text).ok()?;
    Some(text)
}

fn read_docx(path: &Path) -> Result<String, String> {
    let mut zip = open_zip(path)?;
    let xml = zip_text(&mut zip, "word/document.xml")
        .ok_or_else(|| "Esse arquivo .docx não tem o conteúdo esperado.".to_string())?;
    Ok(word_xml_to_text(&xml))
}

fn read_pptx(path: &Path) -> Result<String, String> {
    let mut zip = open_zip(path)?;
    let mut slides: Vec<String> = zip
        .file_names()
        .flatten()
        .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
        .map(String::from)
        .collect();
    slides.sort_by_key(|n| slide_number(n));
    let mut out = String::new();
    for (i, slide) in slides.iter().enumerate() {
        if let Some(xml) = zip_text(&mut zip, slide) {
            out.push_str(&format!("--- Slide {} ---\n", i + 1));
            out.push_str(&slide_xml_to_text(&xml));
            out.push('\n');
        }
    }
    Ok(out)
}

fn slide_number(name: &str) -> usize {
    let digits: String = name
        .trim_start_matches("ppt/slides/slide")
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().unwrap_or(0)
}

fn read_xlsx(path: &Path) -> Result<String, String> {
    let mut zip = open_zip(path)?;
    let shared: Vec<String> = zip_text(&mut zip, "xl/sharedStrings.xml")
        .map(|xml| shared_strings(&xml))
        .unwrap_or_default();
    let mut sheets: Vec<String> = zip
        .file_names()
        .flatten()
        .filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .map(String::from)
        .collect();
    sheets.sort();
    let mut out = String::new();
    for sheet in &sheets {
        if let Some(xml) = zip_text(&mut zip, sheet) {
            out.push_str(&sheet_to_text(&xml, &shared));
            out.push('\n');
        }
    }
    Ok(out.trim_end().to_string())
}

fn shared_strings(xml: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<si>") {
        let after = &rest[start..];
        match after.find("</si>") {
            Some(end) => {
                items.push(tag_text(&after[..end], "t"));
                rest = &after[end + 5..];
            }
            None => break,
        }
    }
    items
}

/// Soma o texto de todas as tags `<t ...>...</t>` dentro de `xml`.
fn tag_text(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::new();
    let mut rest = xml;
    while let Some(start) = find_tag(rest, &open) {
        let after = &rest[start..];
        let Some(tag_end) = after.find('>') else {
            break;
        };
        let after = &after[tag_end + 1..];
        match after.find(&close) {
            Some(end) => {
                out.push_str(&unescape(&after[..end]));
                rest = &after[end + close.len()..];
            }
            None => break,
        }
    }
    out
}

/// Acha o início de uma tag, sem confundir `<c` com `<cols` ou `<t` com `<tbl>`.
fn find_tag(xml: &str, open: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(pos) = xml[from..].find(open) {
        let abs = from + pos;
        let next = xml[abs + open.len()..].chars().next();
        if matches!(
            next,
            Some('>') | Some(' ') | Some('\t') | Some('\n') | Some('\r')
        ) {
            return Some(abs);
        }
        from = abs + open.len();
    }
    None
}

fn sheet_to_text(xml: &str, shared: &[String]) -> String {
    let mut out = String::new();
    let mut rest = xml;
    loop {
        let Some(start) = find_tag(rest, "<c") else {
            break;
        };
        let after = &rest[start..];
        let Some(tag_end) = after.find('>') else {
            break;
        };
        let open_tag = &after[..tag_end];
        if open_tag.trim_end().ends_with('/') {
            // Célula vazia, escrita como <c .../>.
            out.push('\t');
            rest = &after[tag_end + 1..];
        } else {
            let is_shared = open_tag.contains("t=\"s\"");
            let is_inline = open_tag.contains("t=\"inlineStr\"");
            let Some(close) = after.find("</c>") else {
                break;
            };
            let inner = &after[tag_end + 1..close];
            let value = if is_inline {
                tag_text(inner, "t")
            } else {
                inner
                    .find("<v>")
                    .and_then(|s| {
                        inner[s + 3..]
                            .find("</v>")
                            .map(|e| &inner[s + 3..s + 3 + e])
                    })
                    .map(unescape)
                    .unwrap_or_default()
            };
            if is_shared {
                if let Some(text) = value
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| shared.get(i))
                {
                    out.push_str(text);
                }
            } else {
                out.push_str(&value);
            }
            out.push('\t');
            rest = &after[close + 4..];
        }
        if !row_ended(rest, &mut out) {
            break;
        }
    }
    out.trim_end().to_string()
}

/// Marca o fim de uma linha, quando ela acabou. Devolve `false` quando não há
/// mais nada para ler.
fn row_ended(rest: &str, out: &mut String) -> bool {
    match rest.find("</row>") {
        Some(row_end) if find_tag(&rest[..row_end], "<c").is_none() => {
            end_row(out);
            true
        }
        Some(_) => true,
        None => false,
    }
}

/// Fim de linha: tira o separador da última célula e quebra a linha.
fn end_row(out: &mut String) {
    if out.ends_with('\t') {
        out.pop();
    }
    out.push('\n');
}

fn word_xml_to_text(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end) = after.find('>') else {
            break;
        };
        let tag = after[1..end].trim().trim_end_matches('/');
        rest = &after[end + 1..];
        match tag {
            "w:tab" => out.push('\t'),
            "w:br" | "w:cr" => out.push('\n'),
            "/w:p" | "/w:tr" => out.push('\n'),
            "/w:tc" => out.push('\t'),
            _ => {}
        }
    }
    collapse(&unescape(&out))
}

fn slide_xml_to_text(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(start) = find_tag(rest, "<a:p") {
        let after = &rest[start..];
        match after.find("</a:p>") {
            Some(end) => {
                let line = tag_text(&after[..end], "a:t");
                if !line.trim().is_empty() {
                    out.push_str(line.trim());
                    out.push('\n');
                }
                rest = &after[end + 6..];
            }
            None => break,
        }
    }
    out
}

/// Remove linhas vazias em excesso, comuns na conversão de XML.
fn collapse(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            if blank <= 1 {
                out.push('\n');
            }
        } else {
            blank = 0;
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let Some(end) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        let entity = &after[1..end];
        let replacement = match entity {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse::<u32>().ok()))
                .and_then(char::from_u32),
        };
        match replacement {
            Some(c) => out.push(c),
            None => out.push_str(&after[..end + 1]),
        }
        if end + 1 > after.len() {
            break;
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescapes_entities() {
        assert_eq!(
            unescape("a &amp; b &lt;c&gt; &#233; &#x1F600; &desconhecido;"),
            "a & b <c> é 😀 &desconhecido;"
        );
    }

    #[test]
    fn converts_word_xml() {
        let xml = "<w:document><w:body><w:p><w:r><w:t xml:space=\"preserve\">Olá </w:t></w:r><w:r><w:t>mundo</w:t></w:r></w:p><w:p><w:r><w:t>Segundo</w:t></w:r></w:p></w:body></w:document>";
        assert_eq!(word_xml_to_text(xml), "Olá mundo\nSegundo\n");
    }

    #[test]
    fn converts_sheet_with_shared_strings() {
        let shared = shared_strings("<sst><si><t>Nome</t></si><si><t>Idade</t></si></sst>");
        let xml = "<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"s\"><v>1</v></c></row><row r=\"2\"><c r=\"A2\" t=\"s\"><v>0</v></c><c r=\"B2\"><v>42</v></c></row></sheetData></worksheet>";
        assert_eq!(sheet_to_text(xml, &shared), "Nome\tIdade\nNome\t42");
    }

    #[test]
    fn does_not_confuse_cell_with_cols() {
        let xml = "<worksheet><cols><col min=\"1\" max=\"1\"/></cols><sheetData><row><c r=\"A1\"><v>7</v></c></row></sheetData></worksheet>";
        assert_eq!(sheet_to_text(xml, &[]), "7");
    }

    #[test]
    fn keeps_empty_cells_in_place() {
        let xml = "<sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c><c r=\"B1\" s=\"1\"/><c r=\"C1\"><v>3</v></c></row><row r=\"2\"><c r=\"A2\"><v>4</v></c></row></sheetData>";
        assert_eq!(sheet_to_text(xml, &[]), "1\t\t3\n4");
    }
}
