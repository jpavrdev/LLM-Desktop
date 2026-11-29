//! Conversão dos turnos em itens de tela e a renderização da conversa.

use super::{icons, md, theme};
use crate::model::{Block, Role, Turn, Usage};
use crate::tools;
use egui::{
    pos2, vec2, Align, Align2, Color32, Layout, Margin, Rect, Sense, Stroke, TextWrapMode, Ui,
    UiBuilder,
};
use serde_json::Value;

const MAX_INPUT_SHOWN: usize = 600;
const MAX_OUTPUT_SHOWN: usize = 12_000;

/// Um bloco da conversa na tela.
#[derive(Debug, Clone)]
pub enum Item {
    User {
        text: String,
        attachments: Vec<String>,
    },
    Assistant {
        text: String,
        thinking: String,
        usage: Option<Usage>,
        /// Quanto o modelo pensou antes de responder, em milissegundos.
        thinking_ms: Option<u64>,
    },
    Tool {
        id: String,
        name: String,
        summary: String,
        input: Value,
        /// `None` enquanto executa.
        output: Option<String>,
        is_error: bool,
    },
}

/// Pedido do agente esperando uma decisão do usuário.
#[derive(Debug, Clone)]
pub enum Pending {
    Approval { id: String, summary: String },
    Question { id: String, question: String },
}

#[derive(Debug, Clone)]
pub enum PendingAction {
    Allow(String),
    Always(String),
    Deny(String),
}

pub fn items_from_history(messages: &[Turn]) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for (index, turn) in messages.iter().enumerate() {
        match turn.role {
            Role::User => {
                if turn.is_only_tool_results() {
                    continue;
                }
                let prompt = turn
                    .content
                    .iter()
                    .find_map(|b| match b {
                        Block::Text { text } => Some(text.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                items.push(Item::User {
                    text: prompt,
                    attachments: turn.attachments.clone(),
                });
            }
            Role::Assistant => {
                items.push(Item::Assistant {
                    text: turn.text(),
                    thinking: turn.thinking(),
                    usage: turn.usage,
                    // Depois de recarregar, a linha continua dizendo quanto
                    // o modelo pensou.
                    thinking_ms: turn.thinking_ms,
                });
                for (id, name, input) in turn.tool_calls() {
                    // Perguntas ao usuário aparecem como pergunta e resposta, não como ferramenta.
                    if name == "ask_user" {
                        let (answer, failed) = find_result(messages, index, &id);
                        let question = input["question"].as_str().unwrap_or("…").to_string();
                        items.push(Item::Assistant {
                            text: format!("**Pergunta:** {question}"),
                            thinking: String::new(),
                            usage: None,
                            thinking_ms: None,
                        });
                        items.push(Item::User {
                            text: if failed {
                                format!("(sem resposta) {answer}")
                            } else {
                                answer
                            },
                            attachments: Vec::new(),
                        });
                        continue;
                    }
                    let (output, is_error) = find_result(messages, index, &id);
                    let summary = tools::summarize(&name, &input);
                    items.push(Item::Tool {
                        id,
                        name,
                        summary,
                        input,
                        output: Some(output),
                        is_error,
                    });
                }
            }
        }
    }
    items
}

/// Procura o resultado de uma chamada nos turnos de usuário seguintes.
fn find_result(messages: &[Turn], from: usize, id: &str) -> (String, bool) {
    for turn in messages.iter().skip(from + 1) {
        if turn.role != Role::User {
            break;
        }
        for (tool_use_id, content, is_error) in turn.tool_results() {
            if tool_use_id == id {
                return (content, is_error);
            }
        }
    }
    (String::from("Sem resultado registrado."), true)
}

/// O item em andamento: um texto do assistente, a menos que o último item
/// já seja um texto em construção.
pub fn push_text_target(live: &mut Vec<Item>) -> &mut Item {
    if !matches!(live.last(), Some(Item::Assistant { .. })) {
        live.push(Item::Assistant {
            text: String::new(),
            thinking: String::new(),
            usage: None,
            thinking_ms: None,
        });
    }
    live.last_mut().expect("acabou de garantir um item")
}

/// Nova rodada do modelo depois de ferramentas: começa um texto novo.
pub fn start_response(live: &mut Vec<Item>) {
    if matches!(live.last(), Some(Item::Assistant { text, thinking, .. }) if text.is_empty() && thinking.is_empty())
    {
        return;
    }
    live.push(Item::Assistant {
        text: String::new(),
        thinking: String::new(),
        usage: None,
        thinking_ms: None,
    });
}

pub fn finish_tool(live: &mut [Item], id: &str, output: &str, is_error: bool) {
    if let Some(item) = live
        .iter_mut()
        .rev()
        .find(|i| matches!(i, Item::Tool { id: tool_id, output: None, .. } if tool_id == id))
    {
        if let Item::Tool {
            output: slot,
            is_error: flag,
            ..
        } = item
        {
            *slot = Some(output.to_string());
            *flag = is_error;
        }
    }
}

pub fn render(ui: &mut Ui, items: &[Item]) {
    let mut index = 0;
    while index < items.len() {
        let item = &items[index];
        if is_activity(item) {
            // Raciocínio e ferramentas em sequência formam um bloco só de linhas
            // compactas, como a lista de etapas do Claude.
            activity_block(ui, items, &mut index);
            ui.add_space(6.0);
            continue;
        }
        match item {
            Item::User { text, attachments } => {
                user_bubble(ui, text, attachments);
                ui.add_space(6.0);
            }
            Item::Assistant {
                text,
                thinking,
                usage,
                ..
            } => {
                if !thinking.trim().is_empty() {
                    let only = [item.clone()];
                    let mut skip = 0;
                    activity_block(ui, &only, &mut skip);
                    ui.add_space(4.0);
                }
                if !text.trim().is_empty() {
                    md::show(ui, text, index);
                    if let Some(usage) = usage {
                        ui.add_space(2.0);
                        ui.label(theme::label(describe_usage(*usage), 12.5, theme::FAINT));
                    }
                }
                // Mais ar antes de uma fala do usuário.
                let before_user = matches!(items.get(index + 1), None | Some(Item::User { .. }));
                ui.add_space(if before_user { 12.0 } else { 6.0 });
            }
            Item::Tool { .. } => unreachable!("ferramentas entram num bloco de atividade"),
        }
        index += 1;
    }
}

/// Itens que aparecem como linhas compactas: ferramentas e raciocínio sem texto.
fn is_activity(item: &Item) -> bool {
    match item {
        Item::Tool { .. } => true,
        Item::Assistant { text, thinking, .. } => {
            text.trim().is_empty() && !thinking.trim().is_empty()
        }
        Item::User { .. } => false,
    }
}

/// Estado de uma linha de atividade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Só um texto que pode ser aberto (raciocínio).
    Neutral,
    Running,
    Done,
    Failed,
}

/// Um retângulo de borda fina com as linhas de atividade em sequência.
fn activity_block(ui: &mut Ui, items: &[Item], index: &mut usize) {
    let start = *index;
    while items.get(*index).is_some_and(is_activity) {
        *index += 1;
    }
    let steps = &items[start..*index];
    let last = steps.len().saturating_sub(1);

    egui::Frame::new()
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (position, step) in steps.iter().enumerate() {
                if position > 0 {
                    ui.painter().hline(
                        ui.max_rect().x_range(),
                        ui.cursor().top(),
                        Stroke::new(1.0, theme::BORDER),
                    );
                }
                let id = egui::Id::unique(("etapa", start + position));
                let first = position == 0;
                match step {
                    Item::Assistant {
                        thinking,
                        thinking_ms,
                        ..
                    } => activity_row(
                        ui,
                        id,
                        &thought_label(*thinking_ms),
                        Step::Neutral,
                        false,
                        first,
                        position == last,
                        |ui| {
                            ui.add_space(2.0);
                            prose(ui, thinking, start + position);
                            ui.add_space(4.0);
                        },
                    ),
                    Item::Tool {
                        name,
                        summary,
                        input,
                        output,
                        is_error,
                        ..
                    } => {
                        let running = output.is_none();
                        let failed = *is_error && !running;
                        let state = match (running, failed) {
                            (true, _) => Step::Running,
                            (false, true) => Step::Failed,
                            (false, false) => Step::Done,
                        };
                        let input = input.clone();
                        let output = output.clone();
                        let name = name.clone();
                        activity_row(
                            ui,
                            id,
                            summary,
                            state,
                            failed,
                            first,
                            position == last,
                            |ui| {
                                ui.add_space(2.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(30.0);
                                    ui.label(theme::label(
                                        format!("Entrada ({name})"),
                                        12.0,
                                        theme::FAINT,
                                    ));
                                });
                                framed_text(
                                    ui,
                                    &clip(&pretty(&input), MAX_INPUT_SHOWN),
                                    "entrada",
                                    start + position,
                                    false,
                                );
                                ui.horizontal(|ui| {
                                    ui.add_space(30.0);
                                    ui.label(theme::label(
                                        if failed {
                                            "Resultado (erro)"
                                        } else {
                                            "Resultado"
                                        },
                                        12.0,
                                        theme::FAINT,
                                    ));
                                });
                                match &output {
                                    Some(text) => framed_text(
                                        ui,
                                        &clip(text, MAX_OUTPUT_SHOWN),
                                        "saida",
                                        start + position,
                                        failed,
                                    ),
                                    None => {
                                        ui.horizontal(|ui| {
                                            ui.add_space(30.0);
                                            ui.spinner();
                                            ui.label(theme::label(
                                                "executando…",
                                                13.0,
                                                theme::MUTED,
                                            ));
                                        });
                                    }
                                }
                                ui.add_space(4.0);
                            },
                        );
                    }
                    Item::User { .. } => unreachable!("mensagens do usuário não são atividade"),
                }
            }
        });
}

/// Uma linha de atividade: 26 pixels de altura, com o estado à esquerda e uma
/// seta à direita que abre os detalhes.
#[allow(clippy::too_many_arguments)]
fn activity_row(
    ui: &mut Ui,
    id: egui::Id,
    label: &str,
    state: Step,
    open_by_default: bool,
    first: bool,
    last: bool,
    body: impl FnOnce(&mut Ui),
) {
    let open = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(id))
        .unwrap_or(open_by_default || preview_open());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(
            rect.shrink(1.0),
            egui::CornerRadius {
                nw: if first { 9 } else { 0 },
                ne: if first { 9 } else { 0 },
                sw: if last { 9 } else { 0 },
                se: if last { 9 } else { 0 },
            },
            theme::HOVER,
        );
    }
    let y = rect.center().y;
    let text_color = match state {
        Step::Failed => theme::ERROR,
        Step::Neutral => theme::MUTED,
        _ => theme::TEXT_2,
    };
    if state != Step::Neutral {
        let center = pos2(rect.left() + 15.0, y);
        match state {
            Step::Running => {
                icons::pulse(ui.painter(), center, theme::ACCENT, ui.input(|i| i.time))
            }
            Step::Failed => icons::cross(ui.painter(), center, theme::ERROR),
            Step::Done => icons::check(ui.painter(), center, theme::OK),
            Step::Neutral => {}
        }
    }
    let left = if state == Step::Neutral { 10.0 } else { 28.0 };
    // O texto é cortado pela margem da seta, sem quebrar linha.
    let clip = Rect::from_min_max(
        pos2(rect.left() + left, rect.top()),
        pos2(rect.right() - 30.0, rect.bottom()),
    );
    ui.painter().with_clip_rect(clip).text(
        pos2(clip.left(), y),
        Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.0),
        text_color,
    );
    icons::chevron(
        ui.painter(),
        pos2(rect.right() - 14.0, y),
        theme::MUTED,
        open,
    );
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        ui.ctx().data_mut(|data| data.insert_temp(id, !open));
    }
    if open {
        body(ui);
    }
}

/// Modo de teste (GLM_DESKTOP_PREVIA=raciocinio): as linhas de raciocínio
/// vêm abertas, para dar para conferir o visual delas.
#[cfg(debug_assertions)]
fn preview_open() -> bool {
    std::env::var("GLM_DESKTOP_PREVIA").as_deref() == Ok("raciocinio")
}

#[cfg(not(debug_assertions))]
fn preview_open() -> bool {
    false
}

/// Texto monoespaçado em fundo claro, com rolagem própria quando é longo.
fn framed_text(ui: &mut Ui, text: &str, salt: &str, id: usize, is_error: bool) {
    ui.horizontal(|ui| {
        ui.add_space(30.0);
        egui::Frame::new()
            .fill(theme::CODE_BG)
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                let available = (ui.available_width() - 40.0).max(120.0);
                ui.set_min_width(available);
                egui::ScrollArea::vertical()
                    .id_salt((salt, id))
                    .max_height(280.0)
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                theme::label(text, 13.0, theme::CODE_TEXT).monospace(),
                            )
                            .wrap_mode(TextWrapMode::Wrap),
                        );
                    });
            });
        if is_error {
            ui.label(theme::label("erro", 12.0, theme::ERROR));
        }
    });
}

/// Texto do raciocínio em letra normal, sem caixa: só uma régua fina à
/// esquerda e o texto um pouco menor e mais claro do que a resposta.
fn prose(ui: &mut Ui, text: &str, id: usize) {
    let top = ui.cursor().top();
    let left = ui.max_rect().left() + 30.0;
    let mut column = ui.new_child(
        UiBuilder::new()
            .id_salt(("raciocinio", id))
            .max_rect(Rect::from_min_max(
                pos2(left, top),
                pos2(ui.max_rect().right() - 14.0, ui.max_rect().bottom()),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    // Os identificadores começam longe dos das mensagens, para não colidirem.
    md::show_quiet(&mut column, text, 1_000_000 + id, 14.5, theme::TEXT_2);
    let used = column.min_rect();
    let bar = Rect::from_min_max(
        pos2(left - 10.0, used.top() + 4.0),
        pos2(left - 8.0, used.bottom() - 6.0),
    );
    ui.painter().rect_filled(bar, 1.0, theme::BORDER_DARK);
    ui.allocate_rect(used, Sense::hover());
}

fn user_bubble(ui: &mut Ui, text: &str, attachments: &[String]) {
    let width = (ui.available_width() * 0.8).min(600.0);
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        egui::Frame::new()
            .fill(theme::USER_BUBBLE)
            .corner_radius(egui::CornerRadius::same(16))
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.set_max_width(width);
                // O balão herda o alinhamento à direita da linha; por dentro o
                // conteúdo é empilhado de cima para baixo.
                ui.vertical(|ui| {
                    ui.add(
                        egui::Label::new(theme::label(text, theme::BODY, theme::TEXT))
                            .wrap_mode(TextWrapMode::Wrap),
                    );
                    for name in attachments {
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(theme::label(
                                format!("Anexado: {name}"),
                                13.0,
                                theme::TEXT_2,
                            ))
                            .wrap_mode(TextWrapMode::Wrap),
                        );
                    }
                });
            });
    });
}

fn describe_usage(usage: Usage) -> String {
    let mut parts: Vec<String> = Vec::new();
    if usage.input_tokens > 0 {
        parts.push(format!("{} tokens de entrada", usage.input_tokens));
    }
    if usage.output_tokens > 0 {
        parts.push(format!("{} de saída", usage.output_tokens));
    }
    parts.join(", ")
}

/// Aviso de que o assistente está trabalhando mas ainda não tem o que mostrar:
/// pontos em movimento, o tempo decorrido e a palavra "Pensando".
pub fn thinking_row(ui: &mut Ui, elapsed: std::time::Duration) {
    let (rect, _) = ui.allocate_exact_size(vec2(160.0, 26.0), Sense::hover());
    let y = rect.center().y;
    icons::pulse(
        ui.painter(),
        pos2(rect.left() + 13.0, y),
        theme::ACCENT,
        ui.input(|i| i.time),
    );
    ui.painter().text(
        pos2(rect.left() + 28.0, y),
        Align2::LEFT_CENTER,
        format!("{} · Pensando", duration_text(elapsed.as_millis() as u64)),
        egui::FontId::proportional(13.0),
        theme::MUTED,
    );
}

/// Nome da linha de raciocínio: com o tempo, quando ele é conhecido.
fn thought_label(thinking_ms: Option<u64>) -> String {
    match thinking_ms {
        Some(ms) => format!("Pensou por {}", duration_text(ms)),
        None => "Raciocínio".to_string(),
    }
}

/// Duração em linguagem natural: "9 s", "1 min 05 s". Arredonda para cima, para
/// não aparecer "0 s".
fn duration_text(ms: u64) -> String {
    let seconds = ms.div_ceil(1000);
    if seconds < 60 {
        format!("{seconds} s")
    } else {
        format!("{} min {:02} s", seconds / 60, seconds % 60)
    }
}

fn pretty(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max).collect();
        format!("{cut}\n… (trecho cortado para exibição; o modelo recebeu o conteúdo inteiro)")
    }
}

pub fn render_pending(ui: &mut Ui, pending: &[Pending]) -> Vec<PendingAction> {
    let mut actions = Vec::new();
    for item in pending {
        egui::Frame::new()
            .fill(theme::BG)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(egui::CornerRadius::same(16))
            .inner_margin(Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                match item {
                    Pending::Approval { id, summary } => {
                        ui.label(theme::strong("Autorização pedida", 13.0, theme::MUTED));
                        ui.add_space(5.0);
                        ui.add(
                            egui::Label::new(theme::label(
                                summary.clone(),
                                theme::BODY,
                                theme::TEXT,
                            ))
                            .wrap_mode(TextWrapMode::Wrap),
                        );
                        ui.add_space(5.0);
                        ui.label(theme::label(
                            "Essa ação altera arquivos, executa código ou age num site.",
                            13.0,
                            theme::MUTED,
                        ));
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if theme::add_button(
                                ui,
                                theme::ButtonStyle::Primary,
                                theme::primary_button(theme::label(
                                    "Permitir",
                                    14.0,
                                    Color32::WHITE,
                                )),
                                true,
                            )
                            .on_hover_text("Atalho: Ctrl+Enter")
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                            {
                                actions.push(PendingAction::Allow(id.clone()));
                            }
                            if theme::add_button(
                                ui,
                                theme::ButtonStyle::Secondary,
                                theme::secondary_button(theme::label(
                                    "Sempre nesta conversa",
                                    14.0,
                                    theme::TEXT,
                                )),
                                true,
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                            {
                                actions.push(PendingAction::Always(id.clone()));
                            }
                            if theme::text_button(ui, "Negar", 14.0, theme::TEXT_2).clicked() {
                                actions.push(PendingAction::Deny(id.clone()));
                            }
                        });
                    }
                    Pending::Question { question, .. } => {
                        ui.label(theme::strong("O assistente perguntou", 13.0, theme::MUTED));
                        ui.add_space(5.0);
                        ui.add(
                            egui::Label::new(theme::label(
                                question.clone(),
                                theme::BODY,
                                theme::TEXT,
                            ))
                            .wrap_mode(TextWrapMode::Wrap),
                        );
                        ui.add_space(8.0);
                        ui.label(theme::label(
                            "Digite a resposta no campo abaixo e pressione Enter.",
                            13.0,
                            theme::MUTED,
                        ));
                    }
                }
            });
        ui.add_space(10.0);
    }
    actions
}
