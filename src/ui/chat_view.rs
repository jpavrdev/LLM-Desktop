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
        /// Numa chamada de `delegate_task`, o que o auxiliar já fez.
        helper: Option<HelperView>,
    },
}

/// O que um auxiliar fez, ou está fazendo, numa chamada de `delegate_task`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HelperView {
    /// Cada ferramenta que ele usou, na ordem. A última pode ainda estar rodando.
    pub steps: Vec<HelperStepView>,
    /// Preenchidos quando ele terminou.
    pub elapsed_ms: Option<u64>,
    pub tokens: Option<u64>,
}

impl HelperView {
    /// Começa um passo (a ferramenta está rodando).
    pub fn begin(&mut self, summary: String) {
        self.steps.push(HelperStepView {
            summary,
            running: true,
            is_error: false,
        });
    }

    /// Encerra o passo em andamento, que é sempre o último.
    pub fn end(&mut self, is_error: bool) {
        if let Some(last) = self.steps.last_mut() {
            last.running = false;
            last.is_error = is_error;
        }
    }

    /// Do que ficou guardado na conversa, quando ela é recarregada.
    pub fn saved(trace: &crate::model::HelperTrace) -> Self {
        HelperView {
            steps: trace
                .steps
                .iter()
                .map(|step| HelperStepView {
                    summary: step.summary.clone(),
                    running: false,
                    is_error: step.is_error,
                })
                .collect(),
            elapsed_ms: Some(trace.elapsed_ms),
            tokens: Some(trace.tokens),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperStepView {
    pub summary: String,
    /// Ainda está rodando.
    pub running: bool,
    pub is_error: bool,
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
                    // Numa delegação, o caminho do auxiliar ficou guardado junto do resultado.
                    let helper = (name == crate::helper::TOOL)
                        .then(|| find_trace(messages, index, &id))
                        .flatten()
                        .as_ref()
                        .map(HelperView::saved);
                    items.push(Item::Tool {
                        id,
                        name,
                        summary,
                        input,
                        output: Some(output),
                        is_error,
                        helper,
                    });
                }
            }
        }
    }
    items
}

/// Procura, nos turnos de usuário seguintes, o registro do auxiliar de uma
/// chamada de `delegate_task`.
fn find_trace(messages: &[Turn], from: usize, id: &str) -> Option<crate::model::HelperTrace> {
    messages.iter().skip(from + 1).find_map(|turn| {
        turn.helper_traces
            .iter()
            .find(|trace| trace.tool_use_id == id)
            .cloned()
    })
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

/// Um auxiliar começou a usar uma ferramenta: entra como passo em andamento
/// na linha da delegação que o criou.
pub fn helper_begin(live: &mut [Item], id: &str, summary: String) {
    if let Some(helper) = helper_of(live, id) {
        helper.begin(summary);
    }
}

pub fn helper_end(live: &mut [Item], id: &str, is_error: bool) {
    if let Some(helper) = helper_of(live, id) {
        helper.end(is_error);
    }
}

pub fn helper_finished(live: &mut [Item], id: &str, elapsed_ms: u64, tokens: u64) {
    if let Some(helper) = helper_of(live, id) {
        helper.elapsed_ms = Some(elapsed_ms);
        helper.tokens = Some(tokens);
    }
}

/// O que o auxiliar já fez na linha da delegação `id`.
fn helper_of<'a>(live: &'a mut [Item], id: &str) -> Option<&'a mut HelperView> {
    live.iter_mut().rev().find_map(|item| match item {
        Item::Tool {
            id: tool_id,
            helper: helper @ Some(_),
            ..
        } if tool_id == id => helper.as_mut(),
        _ => None,
    })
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
                        helper,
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
                        let helper = helper.clone();
                        // Numa delegação, a linha diz o que o auxiliar fez, não
                        // como foi a chamada.
                        let label = match &helper {
                            Some(helper) => helper_label(summary, helper),
                            None => summary.clone(),
                        };
                        activity_row(
                            ui,
                            id,
                            &label,
                            state,
                            failed,
                            first,
                            position == last,
                            |ui| {
                                if let Some(helper) = &helper {
                                    helper_body(
                                        ui,
                                        &input,
                                        helper,
                                        output.as_deref(),
                                        failed,
                                        start + position,
                                    );
                                    return;
                                }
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

/// O texto da linha de uma delegação. Enquanto o auxiliar trabalha, diz o que
/// ele está lendo; no fim, quantas leituras fez e quanto demorou.
fn helper_label(title: &str, helper: &HelperView) -> String {
    let Some(elapsed_ms) = helper.elapsed_ms else {
        return match helper.steps.last().filter(|step| step.running) {
            Some(step) => format!("{title} · {}", step.summary),
            None => title.to_string(),
        };
    };
    let reads = match helper.steps.len() {
        0 => String::new(),
        1 => " · 1 leitura".to_string(),
        count => format!(" · {count} leituras"),
    };
    format!("{title}{reads} · {}", duration_text(elapsed_ms))
}

/// O que aparece ao abrir a linha de uma delegação: a tarefa, o caminho do
/// auxiliar e a resposta dele.
fn helper_body(
    ui: &mut Ui,
    input: &Value,
    helper: &HelperView,
    output: Option<&str>,
    failed: bool,
    id: usize,
) {
    fn caption(ui: &mut Ui, text: String) {
        ui.horizontal(|ui| {
            ui.add_space(30.0);
            ui.label(theme::label(text, 12.0, theme::FAINT));
        });
    }

    ui.add_space(2.0);
    // A tarefa em texto corrido: o resto da chamada não diz nada ao usuário.
    caption(ui, "Tarefa".to_string());
    framed_text(
        ui,
        &clip(input["tarefa"].as_str().unwrap_or(""), MAX_INPUT_SHOWN),
        "tarefa",
        id,
        false,
    );

    for step in &helper.steps {
        helper_step_row(ui, step);
    }
    if let (Some(elapsed_ms), Some(tokens)) = (helper.elapsed_ms, helper.tokens) {
        caption(
            ui,
            format!(
                "{} · {} tokens",
                duration_text(elapsed_ms),
                crate::usage::thousands(tokens)
            ),
        );
    }

    caption(
        ui,
        if failed {
            "Resposta (erro)"
        } else {
            "Resposta"
        }
        .to_string(),
    );
    match output {
        Some(text) => framed_text(ui, &clip(text, MAX_OUTPUT_SHOWN), "saida", id, failed),
        None => {
            // Ainda sem nenhum passo, está decidindo por onde começar.
            let waiting = if helper.steps.is_empty() {
                "pensando…"
            } else {
                "trabalhando…"
            };
            ui.horizontal(|ui| {
                ui.add_space(30.0);
                ui.spinner();
                ui.label(theme::label(waiting, 13.0, theme::MUTED));
            });
        }
    }
    ui.add_space(4.0);
}

/// Um passo do auxiliar: o estado à esquerda e o resumo da ferramenta.
fn helper_step_row(ui: &mut Ui, step: &HelperStepView) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width() - 14.0, 22.0), Sense::hover());
    let y = rect.center().y;
    let painter = ui.painter();
    let center = pos2(rect.left() + 44.0, y);
    if step.running {
        icons::pulse(painter, center, theme::ACCENT, ui.input(|i| i.time));
    } else if step.is_error {
        icons::cross(painter, center, theme::ERROR);
    } else {
        icons::check(painter, center, theme::OK);
    }
    // O texto é cortado pela margem direita, sem quebrar linha.
    let clip = Rect::from_min_max(
        pos2(rect.left() + 60.0, rect.top()),
        pos2(rect.right(), rect.bottom()),
    );
    painter.with_clip_rect(clip).text(
        pos2(clip.left(), y),
        Align2::LEFT_CENTER,
        &step.summary,
        egui::FontId::proportional(13.0),
        if step.is_error {
            theme::ERROR
        } else {
            theme::TEXT_2
        },
    );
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

/// Modo de teste (GLM_DESKTOP_PREVIA=raciocinio ou auxiliares): as linhas de
/// raciocínio e as delegações vêm abertas, para dar para conferir o visual.
#[cfg(debug_assertions)]
fn preview_open() -> bool {
    matches!(
        std::env::var("GLM_DESKTOP_PREVIA").as_deref(),
        Ok("raciocinio" | "auxiliares")
    )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{HelperStep as SavedStep, HelperTrace};
    use serde_json::json;

    const TITLE: &str = "Auxiliar: Levantar os números";

    fn delegation(id: &str, helper: HelperView) -> Item {
        Item::Tool {
            id: id.to_string(),
            name: "delegate_task".to_string(),
            summary: TITLE.to_string(),
            input: json!({"tarefa": "Leia os arquivos da pasta"}),
            output: None,
            is_error: false,
            helper: Some(helper),
        }
    }

    fn view(live: &mut [Item], id: &str) -> HelperView {
        helper_of(live, id).cloned().expect("a linha da delegação")
    }

    #[test]
    fn the_row_of_a_helper_follows_its_steps() {
        let alone = helper_label(TITLE, &HelperView::default());
        assert_eq!(alone, TITLE);
        let mut live = vec![
            delegation("a", HelperView::default()),
            delegation("b", HelperView::default()),
        ];

        // Enquanto lê, a linha diz o que está lendo, cada auxiliar na sua.
        helper_begin(&mut live, "b", "Ler o arquivo b.txt".to_string());
        helper_begin(&mut live, "a", "Ler o arquivo a.txt".to_string());
        assert_eq!(
            helper_label(TITLE, &view(&mut live, "a")),
            format!("{TITLE} · Ler o arquivo a.txt")
        );
        assert_eq!(
            helper_label(TITLE, &view(&mut live, "b")),
            format!("{TITLE} · Ler o arquivo b.txt")
        );
        helper_end(&mut live, "a", false);
        assert_eq!(helper_label(TITLE, &view(&mut live, "a")), TITLE);
        helper_begin(
            &mut live,
            "a",
            "Ler a página https://exemplo.com".to_string(),
        );
        helper_end(&mut live, "a", true);
        assert_eq!(
            view(&mut live, "a").steps,
            [
                HelperStepView {
                    summary: "Ler o arquivo a.txt".to_string(),
                    running: false,
                    is_error: false,
                },
                HelperStepView {
                    summary: "Ler a página https://exemplo.com".to_string(),
                    running: false,
                    is_error: true,
                },
            ]
        );

        // No fim, quantas leituras fez e quanto demorou. O outro não muda.
        helper_finished(&mut live, "a", 41_200, 18_400);
        assert_eq!(
            helper_label(TITLE, &view(&mut live, "a")),
            format!("{TITLE} · 2 leituras · 42 s")
        );
        assert_eq!(
            helper_label(TITLE, &view(&mut live, "b")),
            format!("{TITLE} · Ler o arquivo b.txt")
        );
        finish_tool(&mut live, "a", "resposta", false);
        let Item::Tool { output, helper, .. } = &live[0] else {
            panic!("esperava uma ferramenta")
        };
        assert_eq!(output.as_deref(), Some("resposta"));
        assert_eq!(helper.as_ref().unwrap().tokens, Some(18_400));

        // Passos de uma chamada comum não têm onde entrar.
        helper_begin(&mut live, "desconhecida", "qualquer".to_string());
        assert_eq!(view(&mut live, "a").steps.len(), 2);
    }

    #[test]
    fn a_saved_delegation_shows_the_path_of_the_helper() {
        let turn = |role, content, helper_traces| Turn {
            role,
            content,
            attachments: Vec::new(),
            usage: None,
            thinking_ms: None,
            helper_traces,
        };
        let history = vec![
            turn(Role::Assistant, vec![], Vec::new()),
            turn(
                Role::Assistant,
                vec![
                    Block::ToolUse {
                        id: "t1".to_string(),
                        name: "delegate_task".to_string(),
                        input: json!({"tarefa": "Leia os relatórios e some as vendas"}),
                    },
                    Block::ToolUse {
                        id: "t2".to_string(),
                        name: "read_file".to_string(),
                        input: json!({"path": "a.txt"}),
                    },
                ],
                Vec::new(),
            ),
            turn(
                Role::User,
                vec![
                    Block::ToolResult {
                        tool_use_id: "t1".to_string(),
                        content: "resposta".to_string(),
                        is_error: false,
                    },
                    Block::ToolResult {
                        tool_use_id: "t2".to_string(),
                        content: "conteúdo".to_string(),
                        is_error: false,
                    },
                ],
                vec![HelperTrace {
                    tool_use_id: "t1".to_string(),
                    steps: vec![SavedStep {
                        summary: "Ler o arquivo a.txt".to_string(),
                        is_error: false,
                    }],
                    elapsed_ms: 1_500,
                    tokens: 900,
                }],
            ),
        ];
        let items = items_from_history(&history);
        let tools: Vec<&Item> = items
            .iter()
            .filter(|item| matches!(item, Item::Tool { .. }))
            .collect();
        let [Item::Tool {
            helper,
            summary,
            output,
            ..
        }, Item::Tool { helper: plain, .. }] = &tools[..]
        else {
            panic!("esperava duas ferramentas: {tools:?}")
        };
        let helper = helper
            .as_ref()
            .expect("a delegação traz o caminho do auxiliar");
        assert_eq!(helper.steps.len(), 1);
        assert_eq!(
            helper_label(summary, helper),
            format!("{summary} · 1 leitura · 2 s")
        );
        assert_eq!(output.as_deref(), Some("resposta"));
        // O resumo vem da tarefa, e não do título de mentira do teste.
        assert!(
            summary.starts_with("Auxiliar: Leia os relatórios"),
            "{summary}"
        );
        assert!(plain.is_none(), "chamada comum não tem auxiliar");
    }

    #[test]
    fn an_old_conversation_without_the_record_still_opens() {
        // Conversa salva antes de existirem os auxiliares: carrega, sem registro.
        let saved = r#"{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1",
            "content":"x","is_error":false}],"attachments":[]}"#;
        let turn: Turn = serde_json::from_str(saved).unwrap();
        assert!(turn.helper_traces.is_empty());
        // O que foi guardado não entra na conversa que o modelo recebe.
        let mut with_record = turn.clone();
        with_record.helper_traces.push(HelperTrace {
            tool_use_id: "t1".to_string(),
            steps: vec![SavedStep {
                summary: "Ler o arquivo a.txt".to_string(),
                is_error: false,
            }],
            elapsed_ms: 1,
            tokens: 1,
        });
        let saved = serde_json::to_string(&with_record).unwrap();
        assert!(saved.contains("helper_traces"), "o registro é salvo");
        assert!(
            !with_record.to_api().to_string().contains("Ler o arquivo"),
            "mas não vai para o modelo"
        );
        let reloaded: Turn = serde_json::from_str(&saved).unwrap();
        assert_eq!(reloaded.helper_traces.len(), 1);
        // Sem registro, a linha de uma delegação mostra só o título.
        let call = Turn {
            role: Role::Assistant,
            content: vec![Block::ToolUse {
                id: "t1".to_string(),
                name: "delegate_task".to_string(),
                input: json!({"tarefa": "qualquer"}),
            }],
            attachments: Vec::new(),
            usage: None,
            thinking_ms: None,
            helper_traces: Vec::new(),
        };
        let items = items_from_history(&[call, turn]);
        let Some(Item::Tool { helper, .. }) =
            items.iter().find(|item| matches!(item, Item::Tool { .. }))
        else {
            panic!("esperava uma ferramenta: {items:?}")
        };
        assert!(helper.is_none());
    }
}
