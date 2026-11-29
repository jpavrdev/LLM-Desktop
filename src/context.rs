//! Quanto da janela de contexto do modelo a conversa já ocupa, e o aviso de
//! quando ela está acabando.

use crate::model::Turn;
use crate::usage;

/// O aviso aparece quando resta este tanto da janela, ou menos.
pub const WARN_AT_PERCENT_LEFT: u64 = 15;
/// Com este tanto restante, ou menos, o aviso passa a ser urgente.
pub const URGENT_AT_PERCENT_LEFT: u64 = 5;

/// Quantos tokens a conversa ocupa, segundo o uso que o modelo informou na
/// última resposta dele: o que entrou mais o que saiu.
pub fn used(messages: &[Turn]) -> Option<u64> {
    messages
        .iter()
        .rev()
        .find_map(|turn| turn.usage.map(|usage| usage.total()))
}

/// Quanto resta da janela, em por cento (0 quando já passou do limite).
pub fn percent_left(window: u64, used: u64) -> u64 {
    if window == 0 {
        return 100;
    }
    (window.saturating_sub(used) * 100 / window).min(100)
}

/// O aviso de contexto de uma conversa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// Tamanho da janela do modelo, em tokens.
    pub window: u64,
    /// O que a conversa ocupa, em tokens.
    pub used: u64,
    /// O que resta da janela, em por cento.
    pub percent_left: u64,
}

impl Warning {
    pub fn overflowed(&self) -> bool {
        self.used >= self.window
    }

    /// Quase no limite, ou já passado dele: é hora de agir.
    pub fn urgent(&self) -> bool {
        self.overflowed() || self.percent_left <= URGENT_AT_PERCENT_LEFT
    }

    /// A frase do aviso.
    pub fn text(&self) -> String {
        let window = usage::thousands(self.window);
        if self.overflowed() {
            format!(
                "Esta conversa passou do limite de contexto do modelo ({window} tokens). \
                 A próxima mensagem pode falhar."
            )
        } else {
            format!(
                "Faltam {}% do contexto desta conversa ({} de {window} tokens).",
                self.percent_left,
                usage::thousands(self.used)
            )
        }
    }

    /// A explicação que aparece com o ponteiro em cima do aviso.
    pub fn explanation(&self) -> String {
        "O contexto é o quanto o modelo consegue ler de cada vez. Quando falta pouco, \
         ele começa a esquecer o começo da conversa ou recusa a mensagem. \
         Para seguir com o assunto, comece uma conversa nova e leve um resumo."
            .to_string()
    }
}

/// O aviso a dar numa conversa. `None` enquanto sobra mais de
/// [`WARN_AT_PERCENT_LEFT`] da janela, e também quando ainda não se sabe
/// quanto ela ocupa (o modelo só conta depois da primeira resposta).
pub fn warning(window: u64, messages: &[Turn]) -> Option<Warning> {
    let used = used(messages)?;
    let percent_left = percent_left(window, used);
    (percent_left <= WARN_AT_PERCENT_LEFT).then_some(Warning {
        window,
        used,
        percent_left,
    })
}

/// Se uma mensagem de erro diz que o pedido passou do tamanho que o modelo
/// aceita. Cada servidor escreve isso de um jeito.
pub fn says_overflow(message: &str) -> bool {
    let text = message.to_lowercase();
    let about_size = [
        "prompt is too long",
        "context_length_exceeded",
        "context window",
        "maximum context length",
        "input length",
    ]
    .iter()
    .any(|phrase| text.contains(phrase));
    if about_size {
        return true;
    }
    let mentions_context = text.contains("context") || text.contains("contexto");
    let mentions_excess = [
        "exceed",
        "excede",
        "too long",
        "long demais",
        "too many tokens",
        "maximum",
        "máximo",
    ]
    .iter()
    .any(|word| text.contains(word));
    mentions_context && mentions_excess
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(input: u64, output: u64) -> Turn {
        serde_json::from_value(json!({
            "role": "assistant",
            "content": [{"type": "text", "text": "ok"}],
            "usage": {"input_tokens": input, "output_tokens": output}
        }))
        .unwrap()
    }

    #[test]
    fn counts_what_the_last_answer_says_the_conversation_takes() {
        // O uso mais recente é o que vale: já inclui tudo que veio antes.
        let messages = vec![
            answer(1_000, 50),
            answer(4_000, 500),
            serde_json::from_value(json!({"role": "assistant", "content": []})).unwrap(),
        ];
        assert_eq!(used(&messages), Some(4_500));
        assert_eq!(used(&[]), None);
        // Antes da primeira resposta não se sabe.
        let question = serde_json::from_value::<Turn>(
            json!({"role": "user", "content": [{"type": "text", "text": "oi"}]}),
        )
        .unwrap();
        assert_eq!(used(&[question]), None);
    }

    #[test]
    fn warns_when_15_percent_is_left() {
        let window = 8_192;
        // 17% de sobra: ainda em silêncio.
        assert!(warning(window, &[answer(6_700, 100)]).is_none());
        // 15% de sobra: avisa.
        let messages = vec![answer(6_900, 60)];
        let notice = warning(window, &messages).expect("deveria avisar");
        assert_eq!(notice.percent_left, 15);
        assert!(!notice.urgent());
        assert!(
            notice
                .text()
                .starts_with("Faltam 15% do contexto desta conversa (6.960 de 8.192 tokens)."),
            "{}",
            notice.text()
        );
        // 4% de sobra: urgente.
        let notice = warning(window, &[answer(7_800, 0)]).unwrap();
        assert!(notice.urgent(), "{}", notice.text());
        // Passou do limite: urgente, e diz isso.
        let notice = warning(window, &[answer(9_000, 300)]).unwrap();
        assert!(notice.overflowed());
        assert!(notice.urgent());
        assert!(
            notice.text().starts_with("Esta conversa passou do limite"),
            "{}",
            notice.text()
        );
        assert_eq!(notice.percent_left, 0);
    }

    #[test]
    fn tells_a_size_error_from_any_server() {
        assert!(says_overflow(
            "prompt is too long: 210123 tokens > 200000 maximum"
        ));
        assert!(says_overflow(
            "input length and `max_tokens` exceed context limit: 199000 + 8192 > 200000"
        ));
        assert!(says_overflow("HTTP 400: context_length_exceeded"));
        assert!(says_overflow("O pedido excede o contexto do modelo."));
        // Erros que não são de tamanho.
        assert!(!says_overflow(
            "HTTP 429: rate_limit_error: Rate limit reached for requests"
        ));
        assert!(!says_overflow(
            "A resposta foi cortada porque atingiu o limite de tamanho."
        ));
        assert!(!says_overflow(
            "Ninguém respondeu em http://localhost:11434/v1."
        ));
    }
}
