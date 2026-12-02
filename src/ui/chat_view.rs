//! Conversão dos turnos em itens de tela e a renderização da conversa.

use super::{icons, md, theme};
use crate::artifacts;
use crate::changes;
use crate::model::{is_program_notice, Block, FileChange, Role, Turn, Usage};
use crate::tools;
use egui::{
    pos2, vec2, Align, Align2, Color32, Layout, Margin, Rect, Sense, Stroke, TextWrapMode, Ui,
    UiBuilder,
};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

const MAX_INPUT_SHOWN: usize = 600;
const MAX_OUTPUT_SHOWN: usize = 12_000;
/// Até quantas linhas da diferença desenhar. Depois disso, um aviso.
const MAX_DIFF_LINES: usize = 60;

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
        /// Quando a ferramenta alterou um arquivo: o registro, para mostrar a
        /// diferença e desfazer.
        change: Option<FileChange>,
    },
}

/// O que o usuário pediu de dentro da conversa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Desfaz a alteração de id dado.
    Undo(String),
    /// Devolve a versão anterior de uma alteração que não dá para desfazer
    /// sem apagar o que veio depois (o usuário já viu o aviso).
    Restore(String),
    /// Mostra um artefato na pré-visualização ao lado da conversa.
    ShowArtifact(String),
}

/// O que a conversa precisa de fora para ser desenhada.
pub struct View<'a> {
    /// A diferença de cada alteração, calculada quando a linha abre.
    pub diffs: &'a mut changes::DiffCache,
    /// Alterações cujo arquivo mudou depois: nelas só resta restaurar.
    pub blocked: &'a HashSet<String>,
    /// Com o assistente trabalhando, não se desfaz: ele pode estar no meio de
    /// uma sequência de edições no mesmo arquivo.
    pub busy: bool,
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
    // Artefatos já criados nesta conversa: a próxima chamada com o mesmo id atualiza.
    let mut created: HashSet<String> = HashSet::new();
    // A mensagem seguinte do assistente emenda na anterior.
    let mut merge_next = false;
    for (index, turn) in messages.iter().enumerate() {
        match turn.role {
            Role::User => {
                // O que o usuário escreveu. Avisos do programa vão para o
                // modelo e não aparecem.
                let Some(prompt) = turn.content.iter().find_map(|b| match b {
                    Block::Text { text } if !is_program_notice(text) => Some(text.clone()),
                    _ => None,
                }) else {
                    // Sem texto do usuário: só resultados de ferramenta ou só
                    // avisos. No segundo caso, o programa mandou o modelo seguir
                    // depois de uma resposta cortada: o texto dele emenda na
                    // mensagem anterior.
                    merge_next |= turn.tool_results().is_empty();
                    continue;
                };
                items.push(Item::User {
                    text: prompt,
                    attachments: turn.attachments.clone(),
                });
            }
            Role::Assistant => {
                let text = turn.text();
                let thinking = turn.thinking();
                // Depois de recarregar, a linha continua dizendo quanto
                // o modelo pensou.
                let mut thinking_ms = turn.thinking_ms;
                let merged = if merge_next {
                    match items.last_mut() {
                        Some(Item::Assistant {
                            text: into,
                            thinking: thought,
                            usage,
                            thinking_ms: total,
                        }) => {
                            into.push_str(&text);
                            thought.push_str(&thinking);
                            // O tamanho da conversa é o da resposta mais recente;
                            // o tempo de pensamento se soma.
                            *usage = turn.usage;
                            *total = match (*total, thinking_ms) {
                                (Some(a), Some(b)) => Some(a + b),
                                (single, None) => single,
                                (None, later) => later,
                            };
                            thinking_ms = None;
                            true
                        }
                        _ => false,
                    }
                } else {
                    false
                };
                if !merged {
                    items.push(Item::Assistant {
                        text,
                        thinking,
                        usage: turn.usage,
                        thinking_ms,
                    });
                }
                merge_next = false;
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
                    let summary = if name == artifacts::TOOL {
                        // A linha diz se cria ou atualiza, conforme as versões
                        // que já deram certo.
                        let artifact_id = artifacts::parse(&id, &input)
                            .map(|created| created.id)
                            .unwrap_or_else(|_| id.clone());
                        let first = is_error || created.insert(artifact_id);
                        artifact_summary(&input, first)
                    } else {
                        tools::summarize(&name, &input)
                    };
                    // O registro da alteração ficou guardado junto do resultado.
                    let change = find_change(messages, index, &id);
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
                        change,
                    });
                }
            }
        }
    }
    items
}

/// Os turnos de usuário que respondem ao turno `from`: os que vêm logo depois
/// dele, até a primeira fala do assistente. É onde ficam os resultados das
/// chamadas e os registros delas.
fn replies(messages: &[Turn], from: usize) -> impl Iterator<Item = &Turn> {
    messages
        .iter()
        .skip(from + 1)
        .take_while(|turn| turn.role == Role::User)
}

/// Procura o registro do auxiliar de uma chamada de `delegate_task`. Como a
/// conversa é redesenhada a todo momento, só olha os turnos da resposta: nunca
/// a conversa inteira.
fn find_trace(messages: &[Turn], from: usize, id: &str) -> Option<crate::model::HelperTrace> {
    replies(messages, from).find_map(|turn| {
        turn.helper_traces
            .iter()
            .find(|trace| trace.tool_use_id == id)
            .cloned()
    })
}

/// Procura o registro da alteração que uma chamada de `write_file` ou
/// `edit_file` fez num arquivo.
fn find_change(messages: &[Turn], from: usize, id: &str) -> Option<FileChange> {
    replies(messages, from).find_map(|turn| {
        turn.file_changes
            .iter()
            .find(|change| change.tool_use_id == id)
            .cloned()
    })
}

/// Procura o resultado de uma chamada nos turnos de usuário seguintes.
fn find_result(messages: &[Turn], from: usize, id: &str) -> (String, bool) {
    for turn in replies(messages, from) {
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

/// Tira do fim do texto em andamento o que uma tentativa que falhou tinha
/// posto: a próxima tenta escreve a resposta de novo, e sem isso o texto
/// ficaria repetido. As contas são em caracteres, como o programa as manda.
pub fn rewind(live: &mut [Item], drop_text: usize, drop_thinking: usize) {
    if let Some(Item::Assistant { text, thinking, .. }) = live.last_mut() {
        drop_chars(text, drop_text);
        drop_chars(thinking, drop_thinking);
    }
}

fn drop_chars(text: &mut String, count: usize) {
    let keep = text.chars().count().saturating_sub(count);
    let cut = text
        .char_indices()
        .nth(keep)
        .map_or(text.len(), |(at, _)| at);
    text.truncate(cut);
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

pub fn finish_tool(
    live: &mut [Item],
    id: &str,
    output: &str,
    is_error: bool,
    change: Option<FileChange>,
) {
    if let Some(item) = live
        .iter_mut()
        .rev()
        .find(|i| matches!(i, Item::Tool { id: tool_id, output: None, .. } if tool_id == id))
    {
        if let Item::Tool {
            output: slot,
            is_error: flag,
            change: record,
            ..
        } = item
        {
            *slot = Some(output.to_string());
            *flag = is_error;
            // Só a ferramenta que deu certo deixou alteração no arquivo.
            *record = if is_error { None } else { change };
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

/// Desenha a conversa e devolve o que o usuário pediu nela (por enquanto, só
/// desfazer alterações).
pub fn render(ui: &mut Ui, items: &[Item], view: &mut View) -> Vec<Action> {
    let mut actions = Vec::new();
    let mut index = 0;
    while index < items.len() {
        let item = &items[index];
        if is_activity(item) {
            // Raciocínio e ferramentas em sequência formam um bloco só de linhas
            // compactas, como a lista de etapas do Claude.
            activity_block(ui, items, &mut index, view, &mut actions);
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
                    // A linha do raciocínio fica em cima do texto. Cada item
                    // tem a sua: uma mensagem com texto não é linha de atividade.
                    let only = [item.clone()];
                    activity_rows(ui, &only, index, false, view, &mut actions);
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
    actions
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
fn activity_block(
    ui: &mut Ui,
    items: &[Item],
    index: &mut usize,
    view: &mut View,
    actions: &mut Vec<Action>,
) {
    let start = *index;
    while items.get(*index).is_some_and(is_activity) {
        *index += 1;
    }
    // Se o bloco vai até o fim da conversa e o assistente está trabalhando,
    // a última linha pode ser o raciocínio que está chegando.
    let arriving = view.busy && *index == items.len();
    activity_rows(ui, &items[start..*index], start, arriving, view, actions);
}

/// Quanto do raciocínio aparece enquanto ele chega, em caracteres. Mostra-se
/// o fim, que é o que o modelo está pensando agora: o texto inteiro, que pode
/// ser longo, voltaria a ser desenhado a cada instante.
const ARRIVING_CHARS: usize = 800;

/// O pedaço final de um texto, com até `max` caracteres. Começa numa quebra
/// de linha, quando ela está perto do começo do pedaço.
fn tail<'a>(text: &'a str, max: usize) -> &'a str {
    if text.chars().count() <= max {
        return text;
    }
    let start = text
        .char_indices()
        .rev()
        .nth(max - 1)
        .map_or(0, |(at, _)| at);
    match text[start..].find('\n') {
        Some(at) if at < 200 => &text[start + at + 1..],
        _ => &text[start..],
    }
}

/// As linhas de uma sequência de atividade. `arriving` diz se a última pode
/// ser o raciocínio em andamento, que vem aberto.
fn activity_rows(
    ui: &mut Ui,
    steps: &[Item],
    start: usize,
    arriving: bool,
    view: &mut View,
    actions: &mut Vec<Action>,
) {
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
                        text,
                        ..
                    } => {
                        // Enquanto o modelo pensa, o raciocínio aparece chegando.
                        // Fechado, um raciocínio longo parece travamento.
                        let arriving = arriving && position == last && text.trim().is_empty();
                        let shown = if arriving {
                            tail(thinking, ARRIVING_CHARS)
                        } else {
                            thinking.as_str()
                        };
                        activity_row(
                            ui,
                            id,
                            &thought_label(*thinking_ms),
                            if arriving {
                                Step::Running
                            } else {
                                Step::Neutral
                            },
                            arriving,
                            first,
                            position == last,
                            |ui| {
                                ui.add_space(2.0);
                                prose(ui, shown, start + position);
                                ui.add_space(4.0);
                            },
                            |_| {},
                        )
                    }
                    Item::Tool {
                        id: call,
                        name,
                        summary,
                        input,
                        output,
                        is_error,
                        helper,
                        change,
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
                        let change = change.clone();
                        // Artefato: a linha mostra o conteúdo e leva à pré-visualização.
                        let artifact = if name == artifacts::TOOL {
                            artifacts::parse(call, &input).ok()
                        } else {
                            None
                        };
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
                                if let Some(created) = &artifact {
                                    artifact_body(ui, created, running, start + position);
                                    return;
                                }
                                if let Some(change) = &change {
                                    change_body(ui, change, view.diffs, &view.blocked);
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
                            |ui| {
                                undo_control(
                                    ui,
                                    change.as_ref(),
                                    &view.blocked,
                                    view.busy,
                                    actions,
                                );
                                // Artefato criado: à direita, o atalho para a
                                // pré-visualização.
                                if let Some(created) = &artifact {
                                    if !running
                                        && !failed
                                        && theme::text_button(ui, "Ver", 12.5, theme::MUTED)
                                            .on_hover_text(
                                                "Abre na pré-visualização ao lado da conversa",
                                            )
                                            .clicked()
                                    {
                                        actions.push(Action::ShowArtifact(created.id.clone()));
                                    }
                                }
                            },
                        );
                    }
                    Item::User { .. } => unreachable!("mensagens do usuário não são atividade"),
                }
            }
        });
}

/// O texto da linha de um artefato: criar na primeira versão, atualizar nas
/// seguintes.
pub fn artifact_summary(input: &Value, first: bool) -> String {
    let title = input["title"].as_str().map(str::trim).unwrap_or_default();
    if title.is_empty() {
        return "Criar um artefato".to_string();
    }
    format!(
        "{} o artefato {}",
        if first { "Criar" } else { "Atualizar" },
        tools::clip(title, 70)
    )
}

/// O que aparece ao abrir a linha de um artefato: o tipo, o título e o
/// conteúdo. Enquanto a ferramenta roda, só o aviso.
fn artifact_body(ui: &mut Ui, created: &artifacts::Created, running: bool, id: usize) {
    ui.add_space(2.0);
    caption(ui, format!("{} · {}", created.kind.label(), created.title));
    if running {
        ui.horizontal(|ui| {
            ui.add_space(30.0);
            ui.spinner();
            ui.label(theme::label("criando…", 13.0, theme::MUTED));
        });
    } else {
        framed_text(
            ui,
            &clip(&created.content, MAX_OUTPUT_SHOWN),
            "artefato",
            id,
            false,
        );
    }
    ui.add_space(4.0);
}

/// A entrada da ferramenta `tool` cujo resultado acabou de chegar, entre os
/// itens em andamento. É por ela que a interface fica sabendo, por exemplo, do
/// conteúdo de um artefato. Outra ferramenta com o mesmo id não conta.
pub fn tool_input(live: &[Item], id: &str, tool: &str) -> Option<Value> {
    live.iter().rev().find_map(|item| match item {
        Item::Tool {
            id: tool_id,
            name,
            input,
            ..
        } if tool_id == id && name == tool => Some(input.clone()),
        _ => None,
    })
}

/// À direita da linha de uma alteração em arquivo: o botão de desfazer. Fica
/// à vista mesmo com a linha fechada, porque é o que o usuário mais procura
/// depois de ver que o assistente errou.
fn undo_control(
    ui: &mut Ui,
    change: Option<&FileChange>,
    blocked: &HashSet<String>,
    busy: bool,
    actions: &mut Vec<Action>,
) {
    let Some(change) = change else {
        return;
    };
    if change.undone {
        ui.label(theme::label("Desfeita", 12.5, theme::MUTED));
    } else if busy {
        // Enquanto o assistente trabalha, não se desfaz: ele pode estar no
        // meio de uma sequência de edições no mesmo arquivo.
    } else if blocked.contains(&change.id) {
        if change.created {
            ui.label(theme::label("Não dá para desfazer", 12.5, theme::FAINT))
                .on_hover_text(changes::CHANGED_AFTER);
        } else if theme::text_button(ui, "Restaurar", 12.5, theme::MUTED)
            .on_hover_text(
                "O arquivo mudou depois desta alteração. Isso grava a versão \
                 anterior por cima do que há agora.",
            )
            .clicked()
        {
            actions.push(Action::Restore(change.id.clone()));
        }
    } else if theme::text_button(ui, "Desfazer", 12.5, theme::MUTED)
        .on_hover_text(if change.created {
            "Apaga o arquivo, que não existia antes desta resposta"
        } else {
            "Devolve o arquivo ao que era antes desta edição"
        })
        .clicked()
    {
        actions.push(Action::Undo(change.id.clone()));
    }
}

/// O que aparece ao abrir a linha de uma alteração em arquivo: o arquivo, o
/// que mudou linha a linha e o estado do desfazer.
fn change_body(
    ui: &mut Ui,
    change: &FileChange,
    diffs: &mut changes::DiffCache,
    blocked: &HashSet<String>,
) {
    ui.add_space(2.0);
    caption(ui, format!("Arquivo `{}`", change.path));
    let shown = diffs.show(change);
    diff_view(ui, &shown);
    if change.undone {
        caption(
            ui,
            if change.created {
                "Alteração desfeita. O arquivo foi apagado, porque não existia antes."
            } else {
                "Alteração desfeita. O arquivo voltou ao que era antes."
            }
            .to_string(),
        );
    } else if blocked.contains(&change.id) {
        note(ui, changes::CHANGED_AFTER);
    }
    ui.add_space(4.0);
}

/// A diferença entre a versão de antes e a de depois, linha a linha.
fn diff_view(ui: &mut Ui, shown: &Arc<changes::Shown>) {
    match shown.as_ref() {
        changes::Shown::Missing => note(
            ui,
            "A cópia desta alteração não existe mais no computador, então não dá \
             para mostrar a diferença.",
        ),
        changes::Shown::Binary => note(
            ui,
            "O arquivo não é de texto, então não dá para mostrar a diferença.",
        ),
        changes::Shown::Diff(diff) => {
            caption(ui, line_counts(diff.added, diff.removed));
            if diff.lines.is_empty() {
                return;
            }
            ui.horizontal(|ui| {
                ui.add_space(30.0);
                egui::Frame::new()
                    .fill(theme::CODE_BG)
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(6, 6))
                    .show(ui, |ui| {
                        // A linha de atividade é horizontal: as linhas da diferença
                        // vão uma sob a outra, dentro da largura da conversa. Não
                        // há rolagem própria: quem rola é a conversa.
                        let available = (ui.available_width() - 40.0).max(120.0);
                        ui.set_min_width(available);
                        ui.vertical(|ui| {
                            ui.set_width(available - 12.0);
                            for line in diff.lines.iter().take(MAX_DIFF_LINES) {
                                diff_line(ui, line);
                            }
                            if diff.lines.len() > MAX_DIFF_LINES {
                                let rest = diff.lines.len() - MAX_DIFF_LINES;
                                note(ui, &format!("… mais {rest} linhas, não mostradas."));
                            }
                        });
                    });
            });
        }
    }
}

/// Uma linha da diferença: o sinal à esquerda e o texto, com fundo colorido
/// no que entrou e no que saiu.
fn diff_line(ui: &mut Ui, line: &changes::Line) {
    let (fill, color, sign, text): (Option<Color32>, Color32, &str, Cow<'_, str>) = match line {
        changes::Line::Same(text) => (None, theme::CODE_TEXT, " ", Cow::Borrowed(text)),
        changes::Line::Removed(text) => (
            Some(theme::DIFF_REMOVE),
            theme::DIFF_REMOVE_TEXT,
            "-",
            Cow::Borrowed(text),
        ),
        changes::Line::Added(text) => (
            Some(theme::DIFF_ADD),
            theme::DIFF_ADD_TEXT,
            "+",
            Cow::Borrowed(text),
        ),
        changes::Line::Gap(count) => (
            Some(theme::SECONDARY),
            theme::FAINT,
            "…",
            Cow::Owned(if *count == 1 {
                "1 linha igual, não mostrada".to_string()
            } else {
                format!("{count} linhas iguais, não mostradas")
            }),
        ),
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, 3.0, fill);
    }
    let y = rect.center().y;
    // A linha vai até a borda e corta, sem quebrar; inteira, aparece ao parar
    // o mouse em cima.
    let painter = ui.painter().with_clip_rect(rect.shrink2(vec2(8.0, 0.0)));
    painter.text(
        pos2(rect.left() + 8.0, y),
        Align2::LEFT_CENTER,
        sign,
        egui::FontId::monospace(12.5),
        color,
    );
    painter.text(
        pos2(rect.left() + 26.0, y),
        Align2::LEFT_CENTER,
        text.as_ref(),
        egui::FontId::monospace(12.5),
        color,
    );
    if text.chars().count() > 120 {
        response.on_hover_text(text.to_string());
    }
}

/// "3 linhas adicionadas, 1 removida".
fn line_counts(added: usize, removed: usize) -> String {
    let mut parts = Vec::new();
    if added > 0 {
        parts.push(if added == 1 {
            "1 linha adicionada".to_string()
        } else {
            format!("{added} linhas adicionadas")
        });
    }
    if removed > 0 {
        parts.push(if removed == 1 {
            "1 linha removida".to_string()
        } else {
            format!("{removed} linhas removidas")
        });
    }
    if parts.is_empty() {
        "Nenhuma linha de texto mudou.".to_string()
    } else {
        parts.join(", ")
    }
}

/// Texto pequeno e claro, alinhado com o conteúdo das linhas.
fn caption(ui: &mut Ui, text: String) {
    ui.horizontal(|ui| {
        ui.add_space(30.0);
        ui.label(theme::label(text, 12.0, theme::FAINT));
    });
}

/// Aviso em texto corrido, quebrando nas linhas.
fn note(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(30.0);
        ui.add(
            egui::Label::new(theme::label(text.to_string(), 12.5, theme::MUTED))
                .wrap_mode(TextWrapMode::Wrap),
        );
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
/// seta à direita que abre os detalhes. `trailing` desenha, antes da seta, o
/// que a linha oferece além de abrir (por enquanto, desfazer).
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
    trailing: impl FnOnce(&mut Ui),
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
    // O que vem à direita entra da borda para dentro, até a seta. Vem depois
    // do retângulo da linha, por isso fica por cima e fica com o clique.
    let mut tail = ui.new_child(
        UiBuilder::new()
            .id_salt(format!("cauda{}", id.value()))
            .max_rect(Rect::from_min_max(
                pos2(rect.right() - 260.0, rect.top()),
                pos2(rect.right() - 26.0, rect.bottom()),
            ))
            .layout(Layout::right_to_left(Align::Center)),
    );
    trailing(&mut tail);
    let used = tail.min_rect();
    let label_right = if used.width() > 0.0 && used.height() > 0.0 {
        used.left() - 8.0
    } else {
        rect.right() - 30.0
    };
    let left = if state == Step::Neutral { 10.0 } else { 28.0 };
    // O texto é cortado pela margem da seta, sem quebrar linha.
    let clip = Rect::from_min_max(
        pos2(rect.left() + left, rect.top()),
        pos2(label_right, rect.bottom()),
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

/// Modo de teste (GLM_DESKTOP_PREVIA=raciocinio, auxiliares ou alteracoes): as
/// linhas de raciocínio, as delegações e as alterações vêm abertas, para dar
/// para conferir o visual.
#[cfg(debug_assertions)]
fn preview_open() -> bool {
    matches!(
        std::env::var("GLM_DESKTOP_PREVIA").as_deref(),
        Ok("raciocinio" | "auxiliares" | "alteracoes")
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
    use crate::ui::test_ui;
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
            change: None,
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
        finish_tool(&mut live, "a", "resposta", false, None);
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
            file_changes: Vec::new(),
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
        assert!(turn.file_changes.is_empty());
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
        with_record.file_changes.push(FileChange {
            id: "c1".to_string(),
            tool_use_id: "t1".to_string(),
            path: "nota.txt".to_string(),
            created: false,
            created_dirs: Vec::new(),
            undone: false,
            told: false,
        });
        assert!(
            !with_record.to_api().to_string().contains("nota.txt"),
            "o registro de alteração também não vai para o modelo"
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
            file_changes: Vec::new(),
        };
        let items = items_from_history(&[call, turn]);
        let Some(Item::Tool { helper, .. }) =
            items.iter().find(|item| matches!(item, Item::Tool { .. }))
        else {
            panic!("esperava uma ferramenta: {items:?}")
        };
        assert!(helper.is_none());
    }

    fn change(id: &str, created: bool, undone: bool) -> FileChange {
        FileChange {
            id: id.to_string(),
            tool_use_id: format!("chamada-{id}"),
            path: format!(r"C:\projeto\{id}.txt"),
            created,
            created_dirs: Vec::new(),
            undone,
            told: false,
        }
    }

    fn edit(id: &str, change: Option<FileChange>) -> Item {
        Item::Tool {
            id: format!("chamada-{id}"),
            name: "edit_file".to_string(),
            summary: "Editar o arquivo nota.txt".to_string(),
            input: json!({"path": "nota.txt"}),
            output: Some("Arquivo `nota.txt` atualizado.".to_string()),
            is_error: false,
            helper: None,
            change,
        }
    }

    /// Desenha a conversa com os eventos dados e devolve as ações pedidas
    /// nela e o retângulo do bloco de linhas (a primeira ocupa 26 pixels).
    fn drawn(
        ctx: &egui::Context,
        items: Vec<Item>,
        events: Vec<egui::Event>,
        blocked: &[&str],
        busy: bool,
    ) -> (Vec<Action>, Rect) {
        let mut diffs = changes::DiffCache::new();
        let blocked: HashSet<String> = blocked.iter().map(|id| id.to_string()).collect();
        let mut block = Rect::NOTHING;
        let actions = test_ui::pass_sized(ctx, egui::vec2(700.0, 300.0), events, |ui| {
            let mut view = View {
                diffs: &mut diffs,
                blocked: &blocked,
                busy,
            };
            let actions = render(ui, &items, &mut view);
            block = ui.min_rect();
            actions
        });
        (actions, block)
    }

    /// Onde fica o botão de desfazer da primeira linha: à direita, antes da seta.
    fn on_undo(block: Rect) -> egui::Pos2 {
        pos2(block.right() - 63.0, block.top() + 13.0)
    }

    /// Clica no botão de desfazer da linha e devolve o que foi pedido.
    fn click_undo(item: Item, blocked: &[&str], busy: bool) -> Vec<Action> {
        let ctx = egui::Context::default();
        let (_, block) = drawn(&ctx, vec![item.clone()], Vec::new(), blocked, busy);
        drawn(
            &ctx,
            vec![item],
            test_ui::tap(on_undo(block)),
            blocked,
            busy,
        )
        .0
    }

    #[test]
    fn the_line_of_a_changed_file_offers_undo_without_opening() {
        let ctx = egui::Context::default();
        let item = edit("c1", Some(change("c1", false, false)));
        let (actions, block) = drawn(&ctx, vec![item.clone()], Vec::new(), &[], false);
        assert!(actions.is_empty());
        // A linha começa fechada: uma linha de 26 pixels e o respiro de depois.
        let closed = block.height();
        assert!(closed < 45.0, "linha fechada é baixa: {block:?}");
        let on_button = on_undo(block);
        assert!(
            on_button.x < block.right() - 26.0 && on_button.x > block.right() - 200.0,
            "o botão fica entre o texto e a seta: {block:?}"
        );

        // Um clique no botão pede para desfazer aquela alteração…
        let (actions, _) = drawn(
            &ctx,
            vec![item.clone()],
            test_ui::tap(on_button),
            &[],
            false,
        );
        assert_eq!(actions, [Action::Undo("c1".to_string())]);
        // …e o clique é do botão, não da linha: ela continua fechada.
        let (actions, after) = drawn(&ctx, vec![item.clone()], Vec::new(), &[], false);
        assert!(actions.is_empty());
        assert!(
            (after.height() - closed).abs() < 1.0,
            "a linha não abre pelo botão: {after:?}"
        );

        // Um clique no resto da linha abre a diferença, sem pedir nada. (Os
        // quadros usam a mesma tela, então o que um abriu o outro encontra.)
        let on_label = pos2(block.left() + 120.0, block.top() + 13.0);
        let (actions, _) = drawn(&ctx, vec![item.clone()], test_ui::tap(on_label), &[], false);
        assert!(actions.is_empty());
        let (_, open) = drawn(&ctx, vec![item], Vec::new(), &[], false);
        assert!(open.height() > closed + 40.0, "a linha abriu: {open:?}");
    }

    #[test]
    fn what_the_undo_button_does_depends_on_the_change() {
        let edited = || edit("c1", Some(change("c1", false, false)));
        // Com o assistente trabalhando, não se desfaz.
        assert!(click_undo(edited(), &[], true).is_empty());
        // Arquivo que mudou depois: só resta restaurar a versão anterior.
        assert_eq!(
            click_undo(edited(), &["c1"], false),
            [Action::Restore("c1".to_string())]
        );
        // Arquivo criado e mudado depois não tem versão anterior.
        let created = edit("c1", Some(change("c1", true, false)));
        assert!(click_undo(created, &["c1"], false).is_empty());
        // Já desfeita.
        let undone = edit("c1", Some(change("c1", false, true)));
        assert!(click_undo(undone, &[], false).is_empty());
        // Linha sem alteração (uma leitura, por exemplo) não tem o botão.
        assert!(click_undo(edit("c1", None), &[], false).is_empty());
    }

    #[test]
    fn the_change_arrives_with_the_end_of_the_tool() {
        let mut live = vec![Item::Tool {
            id: "chamada-c1".to_string(),
            name: "write_file".to_string(),
            summary: String::new(),
            input: json!({}),
            output: None,
            is_error: false,
            helper: None,
            change: None,
        }];
        // Ferramenta que deu certo: a linha passa a ter a alteração…
        finish_tool(
            &mut live,
            "chamada-c1",
            "ok",
            false,
            Some(change("c1", true, false)),
        );
        assert!(matches!(
            &live[0],
            Item::Tool {
                output: Some(_),
                change: Some(_),
                ..
            }
        ));
        // …e que falhou depois de registrar não deixa alteração.
        let mut live = vec![Item::Tool {
            id: "chamada-c1".to_string(),
            name: "write_file".to_string(),
            summary: String::new(),
            input: json!({}),
            output: None,
            is_error: false,
            helper: None,
            change: None,
        }];
        finish_tool(
            &mut live,
            "chamada-c1",
            "erro",
            true,
            Some(change("c1", true, false)),
        );
        assert!(matches!(
            &live[0],
            Item::Tool {
                is_error: true,
                change: None,
                ..
            }
        ));
    }

    #[test]
    fn a_saved_change_comes_back_with_its_line_and_notices_stay_hidden() {
        let turn = |role, content, file_changes| Turn {
            role,
            content,
            attachments: Vec::new(),
            usage: None,
            thinking_ms: None,
            helper_traces: Vec::new(),
            file_changes,
        };
        let notice = format!(
            "{}O usuário desfez a alteração.</aviso_do_programa>",
            crate::model::NOTICE
        );
        let history = vec![
            turn(
                Role::User,
                vec![Block::Text {
                    text: "Altere a nota".into(),
                }],
                Vec::new(),
            ),
            turn(
                Role::Assistant,
                vec![Block::ToolUse {
                    id: "c1".to_string(),
                    name: "edit_file".to_string(),
                    input: json!({"path": "nota.txt"}),
                }],
                Vec::new(),
            ),
            turn(
                Role::User,
                vec![Block::ToolResult {
                    tool_use_id: "c1".to_string(),
                    content: "ok".into(),
                    is_error: false,
                }],
                vec![FileChange {
                    tool_use_id: "c1".to_string(),
                    ..change("c1", false, true)
                }],
            ),
            // O aviso do desfazer vai junto com a mensagem seguinte.
            turn(
                Role::User,
                vec![
                    Block::Text { text: notice },
                    Block::Text {
                        text: "Agora refaça".into(),
                    },
                ],
                Vec::new(),
            ),
        ];
        let items = items_from_history(&history);
        let tool = items
            .iter()
            .find(|item| matches!(item, Item::Tool { .. }))
            .expect("a linha da edição");
        let Item::Tool {
            change: Some(record),
            ..
        } = tool
        else {
            panic!("a linha traz o registro da alteração: {tool:?}")
        };
        assert!(record.undone && record.tool_use_id == "c1");
        // O usuário vê só o que escreveu.
        let said: Vec<&str> = items
            .iter()
            .filter_map(|item| match item {
                Item::User { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(said, ["Altere a nota", "Agora refaça"]);
    }

    #[test]
    fn counts_come_in_plain_words() {
        assert_eq!(line_counts(3, 1), "3 linhas adicionadas, 1 linha removida");
        assert_eq!(line_counts(1, 0), "1 linha adicionada");
        assert_eq!(line_counts(0, 2), "2 linhas removidas");
        assert_eq!(line_counts(0, 0), "Nenhuma linha de texto mudou.");
    }

    const RESULT: &str =
        "Artefato `Painel` pronto. A pessoa o vê na pré-visualização ao lado da conversa.";

    fn artifact(call: &str, input: Value) -> Item {
        Item::Tool {
            id: call.to_string(),
            name: "artifact".to_string(),
            summary: String::new(),
            input,
            output: Some(RESULT.to_string()),
            is_error: false,
            helper: None,
            change: None,
        }
    }

    /// Onde fica o atalho "Ver" da primeira linha (texto curto, encostado na seta).
    fn on_view(block: Rect) -> egui::Pos2 {
        pos2(block.right() - 47.0, block.top() + 13.0)
    }

    #[test]
    fn the_row_of_an_artifact_opens_the_preview() {
        let ctx = egui::Context::default();
        let item = artifact(
            "a",
            json!({"id": "painel", "type": "text/html", "title": "Painel de vendas", "content": "<p>oi</p>"}),
        );
        let (actions, block) = drawn(&ctx, vec![item.clone()], Vec::new(), &[], false);
        assert!(actions.is_empty());
        // Um clique em "Ver" pede a pré-visualização do artefato…
        let (actions, _) = drawn(
            &ctx,
            vec![item.clone()],
            test_ui::tap(on_view(block)),
            &[],
            false,
        );
        assert_eq!(actions, [Action::ShowArtifact("painel".to_string())]);
        // …também com o assistente trabalhando: só ver, não muda nada…
        let (actions, _) = drawn(
            &ctx,
            vec![item.clone()],
            test_ui::tap(on_view(block)),
            &[],
            true,
        );
        assert_eq!(actions.len(), 1);
        // …e o clique é do botão: a linha continua fechada.
        let (_, closed) = drawn(&ctx, vec![item.clone()], Vec::new(), &[], false);
        assert!(
            (closed.height() - block.height()).abs() < 1.0,
            "a linha não abre pelo botão: {closed:?}"
        );
        // Aberta, a linha mostra o conteúdo, e não a chamada em JSON.
        let on_label = pos2(block.left() + 120.0, block.top() + 13.0);
        let _ = drawn(&ctx, vec![item.clone()], test_ui::tap(on_label), &[], false);
        let (_, open) = drawn(&ctx, vec![item], Vec::new(), &[], false);
        assert!(open.height() > block.height() + 40.0, "{open:?}");
    }

    #[test]
    fn a_failed_artifact_has_no_shortcut() {
        let ctx = egui::Context::default();
        let mut item = artifact(
            "a",
            json!({"id": "x", "type": "nada", "title": "T", "content": "c"}),
        );
        if let Item::Tool {
            output, is_error, ..
        } = &mut item
        {
            *output = Some("Tipos aceitos: text/html…".to_string());
            *is_error = true;
        }
        let (actions, block) = drawn(&ctx, vec![item.clone()], Vec::new(), &[], false);
        assert!(actions.is_empty());
        let (actions, _) = drawn(&ctx, vec![item], test_ui::tap(on_view(block)), &[], false);
        assert!(actions.is_empty());
    }

    #[test]
    fn artifact_rows_say_whether_they_create_or_update() {
        let turn = |role, content, file_changes| Turn {
            role,
            content,
            attachments: Vec::new(),
            usage: None,
            thinking_ms: None,
            helper_traces: Vec::new(),
            file_changes,
        };
        let call = |id: &str, input: Value| Block::ToolUse {
            id: id.to_string(),
            name: "artifact".to_string(),
            input,
        };
        let result = |id: &str, is_error: bool| Block::ToolResult {
            tool_use_id: id.to_string(),
            content: "ok".to_string(),
            is_error,
        };
        let page = |title: &str, kind: &str| json!({"id": "painel", "type": kind, "title": title, "content": "<p>oi</p>"});
        let history = vec![
            turn(
                Role::Assistant,
                vec![call("a", page("Painel", "text/html"))],
                Vec::new(),
            ),
            turn(Role::User, vec![result("a", false)], Vec::new()),
            turn(
                Role::Assistant,
                vec![call("b", page("Painel v2", "text/html"))],
                Vec::new(),
            ),
            turn(Role::User, vec![result("b", false)], Vec::new()),
            // Chamada que deu erro não conta como versão.
            turn(
                Role::Assistant,
                vec![call("c", page("Quebrado", "nada"))],
                Vec::new(),
            ),
            turn(Role::User, vec![result("c", true)], Vec::new()),
            turn(
                Role::Assistant,
                vec![call("d", page("Painel v3", "text/html"))],
                Vec::new(),
            ),
            turn(Role::User, vec![result("d", false)], Vec::new()),
            turn(
                Role::Assistant,
                vec![call(
                    "e",
                    json!({"type": "text/html", "title": "Sem título", "content": "x"}),
                )],
                Vec::new(),
            ),
            turn(Role::User, vec![result("e", false)], Vec::new()),
        ];
        let said: Vec<String> = items_from_history(&history)
            .iter()
            .filter_map(|item| match item {
                Item::Tool { summary, .. } => Some(summary.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            said,
            [
                "Criar o artefato Painel",
                "Atualizar o artefato Painel v2",
                "Criar o artefato Quebrado",
                "Atualizar o artefato Painel v3",
                "Criar o artefato Sem título",
            ]
        );
    }

    #[test]
    fn the_input_of_a_finished_tool_is_found_among_the_running_items() {
        let mut live = vec![
            artifact("a", json!({"id": "painel"})),
            artifact("b", json!({"id": "outro"})),
        ];
        if let Item::Tool { output, .. } = &mut live[1] {
            *output = None;
        }
        assert_eq!(
            tool_input(&live, "b", "artifact").unwrap(),
            json!({"id": "outro"})
        );
        assert_eq!(tool_input(&live, "a", "artifact").unwrap()["id"], "painel");
        assert!(tool_input(&live, "nada", "artifact").is_none());
        // Só a ferramenta pedida: outra com o mesmo id não vale.
        assert!(tool_input(&live, "a", "write_file").is_none());
    }

    fn said(text: &str) -> Block {
        Block::Text {
            text: text.to_string(),
        }
    }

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

    fn texts(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                Item::User { text, .. } => format!("usuário: {text}"),
                Item::Assistant { text, .. } => format!("assistente: {text}"),
                Item::Tool { summary, .. } => format!("ferramenta: {summary}"),
            })
            .collect()
    }

    #[test]
    fn an_answer_cut_by_the_limit_shows_as_one_message() {
        // O programa mandou o modelo continuar: o aviso some da tela e o texto
        // emenda na mensagem que foi cortada.
        let history = vec![
            turn(Role::User, vec![said("Explique")]),
            Turn {
                usage: Some(Usage {
                    input_tokens: 1_000,
                    output_tokens: 2_000,
                    ..Default::default()
                }),
                thinking_ms: Some(4_000),
                ..turn(Role::Assistant, vec![said("A primeira parte da resp")])
            },
            turn(
                Role::User,
                vec![said(&crate::model::program_notice(
                    "Continue exatamente de onde parou.",
                ))],
            ),
            Turn {
                usage: Some(Usage {
                    input_tokens: 3_100,
                    output_tokens: 500,
                    ..Default::default()
                }),
                thinking_ms: Some(1_000),
                ..turn(Role::Assistant, vec![said("osta, até o fim.")])
            },
        ];
        let items = items_from_history(&history);
        assert_eq!(
            texts(&items),
            [
                "usuário: Explique",
                "assistente: A primeira parte da resposta, até o fim."
            ]
        );
        // O tamanho é o da resposta mais recente; o tempo de pensamento se soma.
        let Item::Assistant {
            usage, thinking_ms, ..
        } = &items[1]
        else {
            unreachable!()
        };
        assert_eq!(usage.map(|usage| usage.input_tokens), Some(3_100));
        assert_eq!(*thinking_ms, Some(5_000));
    }

    #[test]
    fn program_notices_never_show_as_a_message() {
        // Só raciocínio antes do aviso: nada ficou no histórico do assistente, e
        // o aviso não vira bolha vazia.
        let items = items_from_history(&[
            turn(Role::User, vec![said("Monte o projeto")]),
            turn(
                Role::User,
                vec![said(&crate::model::program_notice("Responda agora."))],
            ),
            turn(Role::Assistant, vec![said("Feito.")]),
        ]);
        assert_eq!(
            texts(&items),
            ["usuário: Monte o projeto", "assistente: Feito."]
        );
        // Resultados de ferramenta com um aviso no fim também não aparecem.
        let items = items_from_history(&[
            turn(
                Role::Assistant,
                vec![Block::ToolUse {
                    id: "t".to_string(),
                    name: "read_file".to_string(),
                    input: json!({"path": "a.txt"}),
                }],
            ),
            turn(
                Role::User,
                vec![
                    Block::ToolResult {
                        tool_use_id: "t".to_string(),
                        content: "alpha=1".to_string(),
                        is_error: false,
                    },
                    said(&crate::model::program_notice("As chamadas acima rodaram.")),
                ],
            ),
            turn(Role::Assistant, vec![said("alpha vale 1.")]),
        ]);
        // (A resposta com a chamada entra como mensagem vazia, como sempre:
        // o que se vê é a linha da ferramenta.)
        assert_eq!(
            texts(&items),
            [
                "assistente: ",
                "ferramenta: Ler o arquivo a.txt",
                "assistente: alpha vale 1."
            ]
        );
    }

    /// Uma tentativa que falhou tira do fim da mensagem o que ela tinha posto,
    /// e deixa o que veio antes: a próxima tentativa escreve a resposta de novo.
    #[test]
    fn a_failed_attempt_takes_back_what_it_had_written() {
        let mut live: Vec<Item> = Vec::new();
        start_response(&mut live);
        if let Item::Assistant { text, thinking, .. } = push_text_target(&mut live) {
            text.push_str("Primeira parte. ");
            thinking.push_str("pensei ");
        }
        // A tentativa que falhou tinha posto isto…
        if let Item::Assistant { text, thinking, .. } = push_text_target(&mut live) {
            text.push_str("Repetindo ção");
            thinking.push_str("e depois");
        }
        rewind(
            &mut live,
            "Repetindo ção".chars().count(),
            "e depois".chars().count(),
        );
        let Item::Assistant { text, thinking, .. } = &live[0] else {
            panic!("deveria ser um texto do assistente");
        };
        assert_eq!(text, "Primeira parte. ");
        assert_eq!(thinking, "pensei ");

        // A resposta nova emenda sem repetir nada.
        if let Item::Assistant { text, .. } = push_text_target(&mut live) {
            text.push_str("A resposta inteira.");
        }
        let Item::Assistant { text, .. } = &live[0] else {
            panic!("deveria ser um texto do assistente");
        };
        assert_eq!(text, "Primeira parte. A resposta inteira.");

        // Uma resposta que vinha de antes da execução (depois de um corte)
        // também fica inteira.
        let mut live = vec![
            Item::Assistant {
                text: "Texto anterior. ".to_string(),
                thinking: String::new(),
                usage: None,
                thinking_ms: None,
            },
            Item::Tool {
                id: "t".to_string(),
                name: "list_dir".to_string(),
                summary: "Ler a pasta".to_string(),
                input: json!({}),
                output: Some("a.txt".to_string()),
                is_error: false,
                helper: None,
                change: None,
            },
        ];
        start_response(&mut live);
        if let Item::Assistant { text, .. } = push_text_target(&mut live) {
            text.push_str("pela metade");
        }
        rewind(&mut live, "pela metade".chars().count(), 0);
        assert_eq!(
            live.len(),
            3,
            "não tira a linha da ferramenta nem a mensagem"
        );
        let Item::Assistant { text, .. } = &live[0] else {
            panic!("deveria ser um texto do assistente");
        };
        assert_eq!(text, "Texto anterior. ");
        // Pedir mais do que há não passa do começo.
        rewind(&mut live, 5_000, 0);
        let Item::Assistant { text, .. } = &live[2] else {
            panic!("deveria ser um texto do assistente");
        };
        assert_eq!(text, "");
    }

    /// Uma resposta do assistente, com ou sem raciocínio.
    fn assistant(text: &str, thinking: &str, thinking_ms: Option<u64>) -> Item {
        Item::Assistant {
            text: text.to_string(),
            thinking: thinking.to_string(),
            usage: None,
            thinking_ms,
        }
    }

    /// Onde fica a linha de raciocínio de uma resposta que começa no alto: é a
    /// primeira coisa desenhada, com 26 pixels de altura.
    fn on_line(block: Rect) -> egui::Pos2 {
        pos2(block.left() + 120.0, block.top() + 13.0)
    }

    /// Uma resposta com texto também tem a linha do raciocínio, em cima do
    /// texto. Antes ela nem aparecia.
    #[test]
    fn the_reasoning_of_an_answer_with_text_has_its_own_line() {
        let plain = assistant("Resposta.", "", Some(1_000));
        let thought = assistant("Resposta.", "Primeiro pensei um bocado.", Some(4_700));
        let ctx = egui::Context::default();
        let (_, without) = drawn(&ctx, vec![plain], Vec::new(), &[], false);
        let (_, closed) = drawn(&ctx, vec![thought.clone()], Vec::new(), &[], false);
        // A linha ocupa 26 pixels, mais o espaço em volta dela.
        let added = closed.height() - without.height();
        assert!(
            (26.0..=40.0).contains(&added),
            "{added} ({without:?} {closed:?})"
        );
        // Fechada por padrão; um clique na linha abre o raciocínio.
        let _ = drawn(
            &ctx,
            vec![thought.clone()],
            test_ui::tap(on_line(closed)),
            &[],
            false,
        );
        let (_, open) = drawn(&ctx, vec![thought], Vec::new(), &[], false);
        assert!(
            open.height() > closed.height() + 20.0,
            "{open:?} {closed:?}"
        );
    }

    /// Abrir o raciocínio de uma resposta não abre o das outras.
    #[test]
    fn each_answer_opens_its_own_reasoning() {
        let first = assistant("Primeira.", "Pensei isto.", Some(1_000));
        let second = assistant(
            "Segunda.",
            "Pensei aquilo bem mais devagar, com várias linhas de raciocínio para a \
             diferença de altura aparecer quando abre.\n\nMais um parágrafo, para abrir \
             mais alto ainda.",
            Some(2_000),
        );
        let ctx = egui::Context::default();
        let (_, both_closed) = drawn(
            &ctx,
            vec![first.clone(), second.clone()],
            Vec::new(),
            &[],
            false,
        );
        let _ = drawn(
            &ctx,
            vec![first.clone(), second.clone()],
            test_ui::tap(on_line(both_closed)),
            &[],
            false,
        );
        let (_, both) = drawn(
            &ctx,
            vec![first.clone(), second.clone()],
            Vec::new(),
            &[],
            false,
        );

        // Sozinhas, em outra conversa: a primeira aberta pelo mesmo clique e a
        // segunda fechada.
        let fresh = egui::Context::default();
        let (_, one_closed) = drawn(&fresh, vec![first.clone()], Vec::new(), &[], false);
        let _ = drawn(
            &fresh,
            vec![first.clone()],
            test_ui::tap(on_line(one_closed)),
            &[],
            false,
        );
        let (_, one_open) = drawn(&fresh, vec![first], Vec::new(), &[], false);
        // Em outra conversa ainda, porque sozinha ela fica no lugar da primeira.
        let (_, two_closed) = drawn(
            &egui::Context::default(),
            vec![second],
            Vec::new(),
            &[],
            false,
        );
        // Entre as duas respostas há 6 pixels, e sozinha cada uma leva 12 no fim.
        let expected = one_open.height() + two_closed.height() - 6.0;
        assert!(
            (both.height() - expected).abs() < 1.5,
            "as duas: {} | esperado {expected}",
            both.height()
        );
    }

    /// Enquanto o modelo pensa, o raciocínio aparece chegando. Fechado, um
    /// raciocínio longo parece travamento.
    #[test]
    fn the_reasoning_shows_arriving_while_the_model_thinks() {
        let ctx = egui::Context::default();
        let (_, arriving) = drawn(
            &ctx,
            vec![assistant("", "Estou pensando na resposta.", None)],
            Vec::new(),
            &[],
            true,
        );
        let (_, saved) = drawn(
            &egui::Context::default(),
            vec![assistant("", "Estou pensando na resposta.", None)],
            Vec::new(),
            &[],
            false,
        );
        assert!(
            arriving.height() > saved.height() + 20.0,
            "{arriving:?} {saved:?}"
        );

        // Quando o texto começa a chegar, a linha se fecha e dá lugar ao texto.
        let writing = assistant("Agora vou responder.", "Estou pensando na resposta.", None);
        let (_, with_text) = drawn(
            &egui::Context::default(),
            vec![writing.clone()],
            Vec::new(),
            &[],
            true,
        );
        let (_, after) = drawn(
            &egui::Context::default(),
            vec![writing],
            Vec::new(),
            &[],
            false,
        );
        assert!(
            (with_text.height() - after.height()).abs() < 1.0,
            "{with_text:?} {after:?}"
        );
    }

    #[test]
    fn the_arriving_reasoning_shows_its_end() {
        assert_eq!(tail("curto", 10), "curto");
        // Corta numa quebra de linha perto do começo do pedaço.
        let long = format!("{}\núltima linha ção", "a".repeat(1000));
        let shown = tail(&long, 100);
        assert_eq!(shown, "última linha ção");
        assert!(long.ends_with(shown));
        // Sem quebra de linha ali, corta onde for, sem partir uma letra.
        let plain = "ç".repeat(500);
        assert_eq!(tail(&plain, 100).chars().count(), 100);
        assert!(plain.ends_with(tail(&plain, 100)));
    }
}
