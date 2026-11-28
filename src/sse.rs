//! Leitor de Server-Sent Events, o formato de streaming da API Messages.

use std::io::{BufRead, BufReader, Read};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

impl SseEvent {
    /// Nome do evento, caindo para "message" quando o campo `event` não vem.
    pub fn name(&self) -> &str {
        self.event.as_deref().unwrap_or("message")
    }
}

/// Lê um evento por vez. Devolve `Ok(None)` no fim do fluxo.
pub fn read_event<R: BufRead>(reader: &mut R) -> std::io::Result<Option<SseEvent>> {
    let mut event: Option<String> = None;
    let mut data: Vec<String> = Vec::new();
    let mut seen_any = false;

    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if seen_any {
                break;
            }
            continue;
        }
        if line.starts_with(':') {
            continue; // comentário: não faz parte de um evento
        }
        seen_any = true;
        let (field, value) = match line.find(':') {
            Some(pos) => {
                let rest = &line[pos + 1..];
                (
                    line[..pos].to_string(),
                    rest.strip_prefix(' ').unwrap_or(rest).to_string(),
                )
            }
            None => (line.to_string(), String::new()),
        };
        match field.as_str() {
            "event" => event = Some(value),
            "data" => data.push(value),
            _ => {}
        }
    }

    if !seen_any {
        return Ok(None);
    }
    Ok(Some(SseEvent {
        event,
        data: data.join("\n"),
    }))
}

pub fn reader<R: Read>(inner: R) -> BufReader<R> {
    BufReader::new(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_events_and_skips_comments() {
        let stream = "event: ping\ndata: {\"a\":1}\n\n: comment\n\ndata: line1\ndata: line2\n\n";
        let mut r = stream.as_bytes();
        let first = read_event(&mut r).unwrap().unwrap();
        assert_eq!(first.name(), "ping");
        assert_eq!(first.data, "{\"a\":1}");
        let second = read_event(&mut r).unwrap().unwrap();
        assert_eq!(second.name(), "message");
        assert_eq!(second.data, "line1\nline2");
        assert!(read_event(&mut r).unwrap().is_none());
    }

    #[test]
    fn handles_crlf_and_unterminated_tail() {
        let stream = "event: x\r\ndata: tail";
        let mut r = stream.as_bytes();
        let ev = read_event(&mut r).unwrap().unwrap();
        assert_eq!(ev.name(), "x");
        assert_eq!(ev.data, "tail");
    }
}
