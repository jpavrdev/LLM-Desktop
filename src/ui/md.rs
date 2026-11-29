//! Renderização de Markdown no estilo do Claude Desktop: corpo em peso normal,
//! negrito e títulos em semibold, listas, citações, tabelas e blocos de código
//! com destaque de sintaxe.

use super::theme;
use egui::epaint::text::VariationCoords;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    pos2, vec2, Align, Layout, Margin, Rect, Sense, Stroke, TextWrapMode, Ui, UiBuilder, WidgetText,
};
use egui_extras::syntax_highlighting::{self, CodeTheme};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

const MARKER_WIDTH: f32 = 24.0;

/// Diz a quem chamou por que o bloco terminou.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Eof,
    Closed,
}

/// Formatos de texto em vigor no ponto atual do documento.
#[derive(Debug, Clone)]
struct Inline {
    bold: bool,
    italic: bool,
    strike: bool,
    /// 0 fora de título; de 1 a 6 dentro de um título desse nível.
    heading: u8,
    link: Option<String>,
    /// Tamanho e cor do texto comum. Muda no raciocínio, que vem mais
    /// discreto do que a resposta.
    size: f32,
    color: egui::Color32,
}

impl Default for Inline {
    fn default() -> Self {
        Inline {
            bold: false,
            italic: false,
            strike: false,
            heading: 0,
            link: None,
            size: theme::BODY,
            color: theme::TEXT,
        }
    }
}

/// Numerador de identificadores de widgets. Começa em um valor próprio de cada
/// mensagem, para que duas mensagens não repitam identificador.
#[derive(Debug, Clone, Copy)]
struct Ids(u64);

impl Ids {
    fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }
}

/// Mostra um texto em Markdown. `base` deve ser diferente para cada mensagem na tela.
pub fn show(ui: &mut Ui, markdown: &str, base: usize) {
    show_as(ui, markdown, base, Inline::default());
}

/// Mostra um texto em Markdown num tom mais discreto: menor e em cinza, como
/// o raciocínio do modelo quando o usuário o abre.
pub fn show_quiet(ui: &mut Ui, markdown: &str, base: usize, size: f32, color: egui::Color32) {
    show_as(
        ui,
        markdown,
        base,
        Inline {
            size,
            color,
            ..Inline::default()
        },
    );
}

fn show_as(ui: &mut Ui, markdown: &str, base: usize, inline: Inline) {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut parser = Parser::new_ext(markdown, options);
    let mut inline = inline;
    let mut ids = Ids(((base as u64) << 32) | 1);
    blocks(ui, &mut parser, &mut inline, &mut ids, None);
}

fn format(inline: &Inline, code: bool) -> TextFormat {
    // No tom discreto, os títulos acompanham a proporção do corpo.
    let scale = inline.size / theme::BODY;
    let (size, weight) = match inline.heading {
        1 => (24.0 * scale, 650.0),
        2 => (20.0 * scale, 650.0),
        3 => (17.0 * scale, 650.0),
        4..=6 => (16.0 * scale, 650.0),
        _ => (inline.size, theme::WEIGHT),
    };
    let mut f = TextFormat {
        font_id: egui::FontId::proportional(size),
        color: inline.color,
        line_height: Some(size * 1.55),
        coords: VariationCoords::new([(b"wght", if inline.bold { weight + 80.0 } else { weight })]),
        ..Default::default()
    };
    f.italics = inline.italic;
    if inline.strike {
        f.strikethrough = Stroke::new(1.0, inline.color);
    }
    if code {
        f.font_id = egui::FontId::monospace(size * 0.86);
        f.background = theme::CODE_INLINE;
        f.color = theme::CODE_TEXT;
    }
    if inline.link.is_some() {
        f.color = theme::LINK;
        f.underline = Stroke::new(1.0, theme::LINK);
    }
    f
}

fn append(job: &mut LayoutJob, text: &str, f: TextFormat) {
    if !text.is_empty() {
        job.append(text, 0.0, f);
    }
}

/// Mostra o texto acumulado de um parágrafo e os links dele.
fn flush(ui: &mut Ui, job: &mut LayoutJob, links: &mut Vec<(String, String)>) {
    if !job.is_empty() {
        let job = std::mem::take(job);
        ui.add(egui::Label::new(WidgetText::from(job)).wrap_mode(TextWrapMode::Wrap));
    }
    if links.is_empty() {
        return;
    }
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(2.0);
        for (text, url) in links.iter() {
            let text = text.trim();
            let title = if text.is_empty() || text == url.as_str() {
                clip(url, 56)
            } else {
                clip(text, 40)
            };
            if theme::text_button(ui, &format!("{title} ↗"), 13.0, theme::LINK)
                .on_hover_text(url.as_str())
                .clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        }
    });
    ui.add_space(2.0);
    links.clear();
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max).collect();
        format!("{cut}…")
    }
}

/// Lê eventos até o fim do bloco atual (ou até o fim do texto). `first_event`
/// é um evento já lido por quem chamou, que precisa ser processado primeiro.
fn blocks<'a, P: Iterator<Item = Event<'a>>>(
    ui: &mut Ui,
    events: &mut P,
    inline: &mut Inline,
    ids: &mut Ids,
    first_event: Option<Event<'a>>,
) -> Flow {
    let mut job = LayoutJob::default();
    let mut links: Vec<(String, String)> = Vec::new();
    let mut link_start = 0usize;
    let mut pending = first_event;

    loop {
        let event = match pending.take() {
            Some(event) => event,
            None => match events.next() {
                Some(event) => event,
                None => break,
            },
        };
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {}
                Tag::Heading { level, .. } => {
                    inline.heading = level as u8;
                    ui.add_space(16.0);
                }
                Tag::BlockQuote(_) => {
                    flush(ui, &mut job, &mut links);
                    quote(ui, events, inline, ids);
                }
                Tag::CodeBlock(kind) => {
                    flush(ui, &mut job, &mut links);
                    let language = language_of(&kind);
                    let code = collect_code(events);
                    code_block(ui, &code, &language, ids);
                }
                Tag::List(start) => {
                    flush(ui, &mut job, &mut links);
                    list(ui, events, inline, start, 0, ids);
                }
                Tag::Table(aligns) => {
                    flush(ui, &mut job, &mut links);
                    table(ui, events, inline, aligns, ids);
                }
                Tag::Item | Tag::TableHead | Tag::TableRow | Tag::TableCell => {
                    flush(ui, &mut job, &mut links);
                    return Flow::Closed;
                }
                Tag::Strong => inline.bold = true,
                Tag::Emphasis => inline.italic = true,
                Tag::Strikethrough => inline.strike = true,
                Tag::Link { dest_url, .. } => {
                    inline.link = Some(dest_url.into_string());
                    link_start = job.text.len();
                }
                Tag::Image { dest_url, .. } => {
                    append(
                        &mut job,
                        &format!("[imagem]({dest_url})"),
                        format(inline, false),
                    );
                }
                Tag::HtmlBlock | Tag::MetadataBlock(_) => {
                    flush(ui, &mut job, &mut links);
                    skip_block(events);
                }
                Tag::FootnoteDefinition(_)
                | Tag::DefinitionList
                | Tag::DefinitionListTitle
                | Tag::DefinitionListDefinition
                | Tag::Superscript
                | Tag::Subscript => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    flush(ui, &mut job, &mut links);
                    ui.add_space(10.0);
                }
                TagEnd::Heading(_) => {
                    flush(ui, &mut job, &mut links);
                    inline.heading = 0;
                    ui.add_space(6.0);
                }
                TagEnd::Strong => inline.bold = false,
                TagEnd::Emphasis => inline.italic = false,
                TagEnd::Strikethrough => inline.strike = false,
                TagEnd::Link => {
                    let text = job.text.get(link_start..).unwrap_or("").to_string();
                    if let Some(url) = inline.link.take() {
                        links.push((text, url));
                    }
                }
                TagEnd::Item
                | TagEnd::BlockQuote(_)
                | TagEnd::TableCell
                | TagEnd::TableRow
                | TagEnd::TableHead
                | TagEnd::List(_) => {
                    flush(ui, &mut job, &mut links);
                    return Flow::Closed;
                }
                _ => {}
            },
            Event::Text(text) => append(&mut job, &text, format(inline, false)),
            Event::Code(text) => append(&mut job, &text, format(inline, true)),
            Event::InlineMath(text) | Event::DisplayMath(text) => {
                append(&mut job, &text, format(inline, true))
            }
            Event::Html(text) | Event::InlineHtml(text) => {
                let plain = strip_tags(&text);
                if !plain.trim().is_empty() {
                    append(&mut job, &plain, format(inline, false));
                }
            }
            Event::SoftBreak => append(&mut job, " ", format(inline, false)),
            Event::HardBreak => append(&mut job, "\n", format(inline, false)),
            Event::Rule => {
                flush(ui, &mut job, &mut links);
                ui.add_space(6.0);
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(rect, 0.0, theme::BORDER_DARK);
                ui.add_space(12.0);
            }
            Event::TaskListMarker(done) => append(
                &mut job,
                if done { "☑  " } else { "☐  " },
                format(inline, false),
            ),
            Event::FootnoteReference(name) => {
                append(&mut job, &format!("[{name}]"), format(inline, false))
            }
        }
    }
    flush(ui, &mut job, &mut links);
    Flow::Eof
}

fn list<'a, P: Iterator<Item = Event<'a>>>(
    ui: &mut Ui,
    events: &mut P,
    inline: &mut Inline,
    start: Option<u64>,
    depth: usize,
    ids: &mut Ids,
) {
    let mut number = start.unwrap_or(1);
    ui.add_space(2.0);
    loop {
        match events.next() {
            Some(Event::Start(Tag::Item)) => {
                item(ui, events, inline, &mut number, start.is_some(), depth, ids);
                number += 1;
            }
            Some(Event::End(TagEnd::List(_))) | None => break,
            Some(_) => {}
        }
    }
    ui.add_space(8.0);
}

fn item<'a, P: Iterator<Item = Event<'a>>>(
    ui: &mut Ui,
    events: &mut P,
    inline: &mut Inline,
    number: &mut u64,
    ordered: bool,
    depth: usize,
    ids: &mut Ids,
) {
    // Em listas de tarefas, o marcador "[x]" vem logo no início do item.
    let first = events.next();
    let (task, first) = match first {
        Some(Event::TaskListMarker(done)) => (Some(done), None),
        other => (None, other),
    };

    let left = ui.max_rect().left() + 8.0 + depth as f32 * 20.0;
    let top = ui.cursor().top();
    let bottom = ui.max_rect().bottom();
    let marker_id = ids.next();

    let marker_text = match (task, ordered) {
        (Some(true), _) => "☑".to_string(),
        (Some(false), _) => "☐".to_string(),
        (None, true) => format!("{number}."),
        (None, false) => "•".to_string(),
    };
    let mut marker_job = LayoutJob::default();
    let mut marker_format = format(inline, false);
    marker_format.color = theme::MUTED;
    append(&mut marker_job, &marker_text, marker_format);

    let horizontal = if ordered {
        Layout::left_to_right(Align::Min).with_main_align(Align::Max)
    } else {
        Layout::left_to_right(Align::Min)
    };
    let mut marker = ui.new_child(
        UiBuilder::new()
            .id_salt(("marcador", marker_id))
            .max_rect(Rect::from_min_max(
                pos2(left, top),
                pos2(left + MARKER_WIDTH, bottom),
            ))
            .layout(horizontal),
    );
    marker.add(egui::Label::new(WidgetText::from(marker_job)));

    let mut content = ui.new_child(
        UiBuilder::new()
            .id_salt(("item", marker_id))
            .max_rect(Rect::from_min_max(
                pos2(left + MARKER_WIDTH, top),
                pos2(ui.max_rect().right(), bottom),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    blocks(&mut content, events, inline, ids, first);

    let used = marker.min_rect().union(content.min_rect());
    ui.allocate_rect(used, Sense::hover());
}

fn quote<'a, P: Iterator<Item = Event<'a>>>(
    ui: &mut Ui,
    events: &mut P,
    inline: &mut Inline,
    ids: &mut Ids,
) {
    let top = ui.cursor().top();
    let left = ui.max_rect().left() + 14.0;
    let quote_id = ids.next();
    let mut inner = ui.new_child(
        UiBuilder::new()
            .id_salt(("citacao", quote_id))
            .max_rect(Rect::from_min_max(
                pos2(left, top),
                ui.max_rect().right_bottom(),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    blocks(&mut inner, events, inline, ids, None);
    let used = inner.min_rect();
    let bar = Rect::from_min_max(
        pos2(left - 10.0, used.top() + 3.0),
        pos2(left - 7.0, used.bottom() - 4.0),
    );
    ui.painter().rect_filled(bar, 2.0, theme::BORDER_DARK);
    ui.allocate_rect(used, Sense::hover());
    ui.add_space(8.0);
}

fn collect_code<'a, P: Iterator<Item = Event<'a>>>(events: &mut P) -> String {
    let mut code = String::new();
    for event in events.by_ref() {
        match event {
            Event::Text(text) => code.push_str(&text),
            Event::End(TagEnd::CodeBlock) => break,
            _ => {}
        }
    }
    code
}

/// Linguagem declarada depois dos três acentos graves do bloco de código.
fn language_of(kind: &CodeBlockKind) -> String {
    match kind {
        CodeBlockKind::Fenced(info) => info.split(',').next().unwrap_or("").trim().to_string(),
        CodeBlockKind::Indented => String::new(),
    }
}

fn skip_block<'a, P: Iterator<Item = Event<'a>>>(events: &mut P) {
    for event in events.by_ref() {
        if matches!(
            event,
            Event::End(TagEnd::HtmlBlock) | Event::End(TagEnd::MetadataBlock(_))
        ) {
            break;
        }
    }
}

fn code_block(ui: &mut Ui, code: &str, language: &str, ids: &mut Ids) {
    let style = ui.style().clone();
    let theme = CodeTheme::from_style(&style);
    let job = syntax_highlighting::highlight(ui.ctx(), &style, &theme, code, language);
    let inner_width = (ui.available_width() - 26.0).max(80.0);
    let code_id = ids.next();

    egui::Frame::new()
        .fill(theme::CODE_BG)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width(inner_width + 2.0);
            egui::ScrollArea::horizontal()
                .id_salt(("codigo", code_id))
                .max_width(inner_width + 2.0)
                .show(ui, |ui| {
                    ui.set_min_width(inner_width);
                    ui.add(egui::Label::new(WidgetText::from(job)).wrap_mode(TextWrapMode::Extend));
                });
        });
    ui.add_space(12.0);
}

fn table<'a, P: Iterator<Item = Event<'a>>>(
    ui: &mut Ui,
    events: &mut P,
    inline: &mut Inline,
    aligns: Vec<Alignment>,
    ids: &mut Ids,
) {
    let mut rows: Vec<Vec<LayoutJob>> = Vec::new();
    let mut cell: Option<LayoutJob> = None;
    let mut head_rows = 0usize;
    let mut in_head = false;

    loop {
        let Some(event) = events.next() else {
            break;
        };
        match event {
            Event::Start(Tag::TableHead) => {
                in_head = true;
                rows.push(Vec::new());
            }
            Event::Start(Tag::TableRow) => rows.push(Vec::new()),
            Event::Start(Tag::TableCell) => cell = Some(LayoutJob::default()),
            Event::End(TagEnd::TableCell) => {
                if let Some(job) = cell.take() {
                    if let Some(row) = rows.last_mut() {
                        row.push(job);
                    }
                }
            }
            Event::End(TagEnd::TableHead) => {
                in_head = false;
                head_rows = rows.len();
            }
            Event::End(TagEnd::Table) => break,
            Event::Start(Tag::Strong) => inline.bold = true,
            Event::Start(Tag::Emphasis) => inline.italic = true,
            Event::Start(Tag::Strikethrough) => inline.strike = true,
            Event::Start(Tag::Link { dest_url, .. }) => inline.link = Some(dest_url.into_string()),
            Event::End(TagEnd::Strong) => inline.bold = false,
            Event::End(TagEnd::Emphasis) => inline.italic = false,
            Event::End(TagEnd::Strikethrough) => inline.strike = false,
            Event::End(TagEnd::Link) => inline.link = None,
            Event::Text(text) => {
                let mut f = format(inline, false);
                if in_head {
                    f.coords = VariationCoords::new([(b"wght", theme::WEIGHT_STRONG)]);
                }
                to_cell(&mut cell, &text, f);
            }
            Event::Code(text) => to_cell(&mut cell, &text, format(inline, true)),
            Event::SoftBreak | Event::HardBreak => to_cell(&mut cell, " ", format(inline, false)),
            _ => {}
        }
    }

    if rows.is_empty() {
        return;
    }
    let columns = aligns
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    if columns == 0 {
        return;
    }
    let available = ui.available_width();
    let pad = 8.0;
    let frame_width = 2.0 * pad * columns as f32;

    // Largura natural de cada coluna; se a tabela não couber, divide o espaço.
    let mut widths = vec![0.0f32; columns];
    for row in &rows {
        for (c, job) in row.iter().enumerate() {
            let galley = ui.painter().layout_job(job.clone());
            widths[c] = widths[c].max(galley.size().x);
        }
    }
    let total: f32 = widths.iter().sum();
    if total + frame_width > available && total > 0.0 {
        let budget = (available - frame_width).max(60.0);
        for width in widths.iter_mut() {
            *width = *width / total * budget;
        }
    }

    let left = ui.max_rect().left();
    let total_width = widths.iter().sum::<f32>() + frame_width;
    let mut y = ui.cursor().top();
    for (r, row) in rows.iter().enumerate() {
        let is_head = r < head_rows;
        if is_head {
            // O fundo do cabeçalho precisa ser pintado antes do texto (é tudo
            // na mesma camada). Por isso o cabeçalho não quebra linha: a altura
            // dá para medir antes.
            let height = row
                .iter()
                .map(|job| ui.painter().layout_job(job.clone()).size().y)
                .fold(0.0f32, f32::max)
                + 2.0 * pad;
            ui.painter().rect_filled(
                Rect::from_min_max(pos2(left, y), pos2(left + total_width, y + height)),
                0.0,
                theme::SIDEBAR,
            );
        }
        let mut x = left;
        let mut row_rect = Rect::NOTHING;
        for (c, job) in row.iter().enumerate() {
            let width = widths[c];
            let cell_id = ids.next();
            let main_align = match aligns.get(c) {
                Some(Alignment::Center) => Align::Center,
                Some(Alignment::Right) => Align::Max,
                _ => Align::Min,
            };
            let mut cell_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt(("celula", cell_id))
                    .max_rect(Rect::from_min_max(
                        pos2(x + pad, y + pad),
                        pos2(x + width + pad, ui.max_rect().bottom()),
                    ))
                    .layout(Layout::left_to_right(Align::Min).with_main_align(main_align)),
            );
            let label = egui::Label::new(WidgetText::from(job.clone()));
            cell_ui.add(if is_head {
                label.wrap_mode(TextWrapMode::Extend)
            } else {
                label.wrap_mode(TextWrapMode::Wrap)
            });
            let used = cell_ui.min_rect();
            row_rect = row_rect.union(Rect::from_min_max(
                pos2(x, used.top()),
                pos2(x + width, used.bottom()),
            ));
            x += width + 2.0 * pad;
        }
        let line = if is_head {
            Stroke::new(1.0, theme::BORDER_DARK)
        } else {
            Stroke::new(1.0, theme::BORDER)
        };
        ui.painter()
            .hline(row_rect.x_range(), row_rect.bottom() + pad * 0.6, line);
        y = row_rect.bottom() + pad * 1.2 + 1.0;
    }
    ui.allocate_rect(
        Rect::from_min_max(pos2(left, ui.cursor().top()), pos2(left + available, y)),
        Sense::hover(),
    );
    ui.add_space(12.0);
}

/// Acrescenta texto na célula que está sendo montada.
fn to_cell(cell: &mut Option<LayoutJob>, text: &str, f: TextFormat) {
    if let Some(job) = cell.as_mut() {
        append(job, text, f);
    }
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for ch in html.chars() {
        match ch {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(ch),
            _ => {}
        }
    }
    out
}
