//! Visual do aplicativo: tema claro no estilo do Claude Desktop.

use egui::epaint::text::VariationCoords;
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontData, FontDefinitions, FontFamily, Stroke, Ui};

// Cores
pub const BG: Color32 = Color32::from_rgb(255, 255, 255);
pub const SIDEBAR: Color32 = Color32::from_rgb(245, 244, 239);
pub const HOVER: Color32 = Color32::from_rgb(236, 234, 226);
pub const ACTIVE: Color32 = Color32::from_rgb(228, 226, 217);
pub const BORDER: Color32 = Color32::from_rgb(226, 224, 216);
pub const BORDER_DARK: Color32 = Color32::from_rgb(205, 203, 195);
pub const TEXT: Color32 = Color32::from_rgb(20, 20, 19);
pub const TEXT_2: Color32 = Color32::from_rgb(61, 61, 58);
pub const MUTED: Color32 = Color32::from_rgb(115, 114, 108);
pub const FAINT: Color32 = Color32::from_rgb(164, 162, 154);
pub const ACCENT: Color32 = Color32::from_rgb(217, 119, 87);
pub const SECONDARY: Color32 = Color32::from_rgb(240, 238, 230);
pub const USER_BUBBLE: Color32 = Color32::from_rgb(240, 238, 230);
pub const CODE_BG: Color32 = Color32::from_rgb(245, 244, 239);
pub const CODE_INLINE: Color32 = Color32::from_rgb(234, 232, 223);
pub const CODE_TEXT: Color32 = Color32::from_rgb(40, 40, 38);
pub const LINK: Color32 = Color32::from_rgb(55, 103, 210);
pub const ERROR: Color32 = Color32::from_rgb(186, 58, 48);
pub const OK: Color32 = Color32::from_rgb(56, 128, 88);
// Diferença entre duas versões de um arquivo: o que entrou e o que saiu.
pub const DIFF_ADD: Color32 = Color32::from_rgb(224, 242, 229);
pub const DIFF_ADD_TEXT: Color32 = Color32::from_rgb(28, 92, 52);
pub const DIFF_REMOVE: Color32 = Color32::from_rgb(250, 228, 224);
pub const DIFF_REMOVE_TEXT: Color32 = Color32::from_rgb(150, 44, 36);

/// Tamanho do corpo do texto e pesos da fonte variável do Windows.
pub const BODY: f32 = 15.5;
pub const WEIGHT: f32 = 400.0;
pub const WEIGHT_STRONG: f32 = 620.0;

pub fn soft_shadow() -> egui::Shadow {
    egui::Shadow {
        offset: [0, 3],
        blur: 12,
        spread: 0,
        color: Color32::from_black_alpha(16),
    }
}

/// Botão escuro de ação principal. Para ele ter resposta ao mouse, adicione com
/// [`add_button`], não com `ui.add`.
pub fn primary_button(text: impl Into<egui::WidgetText>) -> egui::Button<'static> {
    egui::Button::new(text)
        .stroke(Stroke::NONE)
        .corner_radius(egui::CornerRadius::same(10))
        .min_size(egui::vec2(0.0, 34.0))
}

/// Botão claro de ação secundária. Para ele ter resposta ao mouse, adicione com
/// [`add_button`], não com `ui.add`.
pub fn secondary_button(text: impl Into<egui::WidgetText>) -> egui::Button<'static> {
    egui::Button::new(text)
        .stroke(Stroke::NONE)
        .corner_radius(egui::CornerRadius::same(10))
        .min_size(egui::vec2(0.0, 34.0))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    Primary,
    Secondary,
    /// Vermelho, para a ação que não tem volta.
    Danger,
}

impl ButtonStyle {
    /// Fundo e texto para: parado, com o ponteiro em cima e pressionado.
    fn colors(self) -> [(Color32, Color32); 3] {
        match self {
            ButtonStyle::Primary => [
                (TEXT, Color32::WHITE),
                (Color32::from_rgb(48, 48, 45), Color32::WHITE),
                (Color32::from_rgb(70, 70, 66), Color32::WHITE),
            ],
            ButtonStyle::Secondary => [(SECONDARY, TEXT), (BORDER, TEXT), (BORDER_DARK, TEXT)],
            ButtonStyle::Danger => [
                (ERROR, Color32::WHITE),
                (Color32::from_rgb(160, 46, 38), Color32::WHITE),
                (Color32::from_rgb(138, 40, 33), Color32::WHITE),
            ],
        }
    }
}

/// Botão vermelho de ação que não tem volta. Adicione com [`add_button`].
pub fn danger_button(text: impl Into<egui::WidgetText>) -> egui::Button<'static> {
    egui::Button::new(text)
        .stroke(Stroke::NONE)
        .corner_radius(egui::CornerRadius::same(10))
        .min_size(egui::vec2(0.0, 34.0))
}

/// Uma linha de menu: texto à esquerda, atalho à direita, fundo sob o ponteiro.
pub fn menu_entry(ui: &mut Ui, text: &str, color: Color32, shortcut: &str) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        ACTIVE
    } else if response.hovered() {
        HOVER
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 8.0, fill);
    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(14.0),
        color,
    );
    if !shortcut.is_empty() {
        ui.painter().text(
            egui::pos2(rect.right() - 12.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            shortcut,
            egui::FontId::proportional(13.0),
            FAINT,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Adiciona um botão que responde ao mouse: muda de cor quando o ponteiro passa
/// por cima e quando ele é pressionado. (`Button::fill` pintaria a mesma cor nos
/// três estados, e o botão pareceria morto.)
pub fn add_button(
    ui: &mut Ui,
    style: ButtonStyle,
    button: egui::Button<'_>,
    enabled: bool,
) -> egui::Response {
    let [normal, hovered, pressed] = style.colors();
    let visuals = ui.visuals_mut();
    for (widgets, (background, text)) in [
        (&mut visuals.widgets.inactive, normal),
        (&mut visuals.widgets.hovered, hovered),
        (&mut visuals.widgets.active, pressed),
    ] {
        widgets.weak_bg_fill = background;
        widgets.bg_fill = background;
        widgets.bg_stroke = Stroke::NONE;
        widgets.fg_stroke = Stroke::new(1.5, text);
    }
    if enabled {
        ui.add(button)
    } else {
        ui.add_enabled(false, button)
    }
}

/// Botão quadrado só com um ícone, com a mesma resposta ao mouse dos outros.
pub fn icon_button(ui: &mut Ui, icon: impl Fn(&egui::Painter, egui::Pos2)) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        BORDER_DARK
    } else if response.hovered() {
        BORDER
    } else {
        SECONDARY
    };
    ui.painter().rect_filled(rect, 8.0, fill);
    icon(ui.painter(), rect.center());
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Botão só de texto. Parado não tem fundo; sob o ponteiro ganha fundo claro, e
/// mais escuro quando pressionado. O clique vale na área toda.
///
/// (`Button::frame(false)` não pinta nada em nenhum estado, então um botão
/// assim feito não responde ao mouse.)
pub fn text_button(ui: &mut Ui, text: &str, size: f32, color: Color32) -> egui::Response {
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_string(), egui::FontId::proportional(size), color);
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + egui::vec2(20.0, 8.0), egui::Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        ACTIVE
    } else if response.hovered() {
        HOVER
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 8.0, fill);
    ui.painter().galley(
        egui::pos2(rect.left() + 10.0, rect.top() + 4.0),
        galley,
        color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Texto em peso semibold (a fonte variável permite escolher o peso).
pub fn strong(text: impl Into<String>, size: f32, color: Color32) -> egui::WidgetText {
    let mut job = LayoutJob::default();
    job.append(
        &text.into(),
        0.0,
        TextFormat {
            font_id: egui::FontId::proportional(size),
            color,
            coords: VariationCoords::new([(b"wght", WEIGHT_STRONG)]),
            ..Default::default()
        },
    );
    egui::WidgetText::from(job)
}

pub fn label(text: impl Into<String>, size: f32, color: Color32) -> egui::WidgetText {
    egui::WidgetText::from(egui::RichText::new(text.into()).size(size).color(color))
}

pub fn install(ctx: &egui::Context) {
    // Tema claro explícito: sem isto o egui segue o sistema.
    ctx.set_theme(egui::ThemePreference::Light);
    ctx.set_visuals(visuals());
    ctx.set_fonts(fonts());
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        use egui::TextStyle::*;
        style
            .text_styles
            .insert(Body, egui::FontId::proportional(BODY));
        style
            .text_styles
            .insert(Small, egui::FontId::proportional(13.0));
        style
            .text_styles
            .insert(Monospace, egui::FontId::monospace(13.5));
        style
            .text_styles
            .insert(Button, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(Heading, egui::FontId::proportional(20.0));
    });
}

/// Fontes do Windows: Segoe UI Variable (permite escolher o peso), Consolas
/// para código e, como reserva, as fontes padrão do egui.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".to_string());
    let read = |name: &str| std::fs::read(format!("{windows}/Fonts/{name}")).ok();

    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    if let Some(bytes) = read("SegUIVar.ttf") {
        fonts.font_data.insert(
            "segoe-variable".to_string(),
            FontData::from_owned(bytes).into(),
        );
        proportional.insert(0, "segoe-variable".to_string());
    } else if let Some(bytes) = read("segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe".to_string(), FontData::from_owned(bytes).into());
        proportional.insert(0, "segoe".to_string());
    }
    if let Some(bytes) = read("seguisym.ttf") {
        fonts.font_data.insert(
            "segoe-symbol".to_string(),
            FontData::from_owned(bytes).into(),
        );
        let position = proportional.len().saturating_sub(1).min(1);
        proportional.insert(position, "segoe-symbol".to_string());
    }

    if let Some(bytes) = read("consola.ttf") {
        fonts
            .font_data
            .insert("consolas".to_string(), FontData::from_owned(bytes).into());
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "consolas".to_string());
    }
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_ui;
    use egui::pos2;

    #[test]
    fn a_text_button_hovers_and_clicks_on_its_text() {
        let ctx = egui::Context::default();
        let draw = |ui: &mut Ui| text_button(ui, "Atualizar", 13.0, LINK);
        let button = test_ui::pass(&ctx, Vec::new(), draw);
        // Bem no meio do texto, e um pouco fora do botão.
        let on_text = pos2(button.rect.center().x, button.rect.center().y);
        let outside = pos2(button.rect.right() + 6.0, button.rect.center().y);
        assert!(
            test_ui::pass(&ctx, test_ui::move_to(on_text), draw).hovered(),
            "o texto faz parte do botão"
        );
        assert!(!test_ui::pass(&ctx, test_ui::move_to(outside), draw).hovered());
        assert!(test_ui::click(&ctx, on_text, draw).clicked());
    }
}

fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::light();
    v.override_text_color = Some(TEXT);
    v.panel_fill = BG;
    v.window_fill = BG;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = egui::CornerRadius::same(14);
    v.window_shadow = soft_shadow();
    v.extreme_bg_color = SIDEBAR;
    v.faint_bg_color = SECONDARY;
    v.hyperlink_color = LINK;
    v.text_cursor.stroke = Stroke::new(2.0, TEXT);
    v.selection.bg_fill = Color32::from_rgb(206, 221, 245);
    v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(92, 122, 190));

    // Botões sem moldura (linhas do menu, itens da lista): fundo só no hover.
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_fill = HOVER;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.hovered.bg_fill = ACTIVE;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.weak_bg_fill = ACTIVE;
    v.widgets.active.bg_fill = ACTIVE;
    v.widgets.active.bg_stroke = Stroke::NONE;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    for widgets in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
    ] {
        widgets.fg_stroke = Stroke::new(1.5, TEXT);
        widgets.corner_radius = egui::CornerRadius::same(8);
    }
    v
}
