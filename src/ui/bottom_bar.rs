//! A linha de rodapé, abaixo da caixa de mensagem: a dica de atalhos à
//! esquerda e, à direita, modelo, nível do raciocínio, modo de permissão e o uso
//! do plano, como na barra do Claude Desktop.

use super::{config, icons, theme, usage_view, App};
use crate::agent::PermissionMode;
use egui::{
    pos2, vec2, Align, Align2, Color32, CursorIcon, Key, Layout, Rect, Sense, Stroke, TextWrapMode,
    Ui, UiBuilder,
};

/// Botão de texto sem moldura que abre um menu.
fn menu_button(ui: &mut Ui, text: &str, tip: &str) -> egui::Response {
    ui.add(
        egui::Button::new(theme::label(text, 13.0, theme::TEXT_2))
            .frame(false)
            .corner_radius(8),
    )
    .on_hover_text(tip)
    .on_hover_cursor(CursorIcon::PointingHand)
}

/// Uma opção de menu: nome, descrição e, à direita, um visto se é a ativa ou o
/// texto de lado (um número de atalho, por exemplo). A altura acompanha o texto.
fn menu_item(
    ui: &mut Ui,
    name: &str,
    description: &str,
    selected: bool,
    side: &str,
) -> egui::Response {
    let width = ui.available_width();
    let text_width = (width - 44.0).max(60.0);
    // Mede antes de reservar o espaço, para a altura acompanhar a descrição.
    let name_height = ui
        .painter()
        .layout_no_wrap(
            name.to_string(),
            egui::FontId::proportional(14.0),
            theme::TEXT,
        )
        .size()
        .y;
    let description_height = if description.is_empty() {
        0.0
    } else {
        ui.painter()
            .layout(
                description.to_string(),
                egui::FontId::proportional(12.5),
                theme::MUTED,
                text_width,
            )
            .size()
            .y
            + 4.0
    };
    let height = (name_height + description_height + 12.0).max(32.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            8.0,
            if selected {
                theme::SECONDARY
            } else {
                theme::HOVER
            },
        );
    }
    let text = Rect::from_min_max(
        rect.min + vec2(10.0, 6.0),
        pos2(rect.left() + 10.0 + text_width, rect.bottom() - 4.0),
    );
    let mut text = ui.new_child(
        UiBuilder::new()
            .max_rect(text)
            .layout(Layout::top_down(Align::Min)),
    );
    text.add(egui::Label::new(theme::label(name, 14.0, theme::TEXT)));
    if !description.is_empty() {
        text.add(
            egui::Label::new(theme::label(description, 12.5, theme::MUTED))
                .wrap_mode(TextWrapMode::Wrap),
        );
    }
    if selected {
        icons::check(
            ui.painter(),
            pos2(rect.right() - 18.0, rect.center().y),
            theme::TEXT_2,
        );
    } else if !side.is_empty() {
        ui.painter().text(
            pos2(rect.right() - 12.0, rect.center().y),
            Align2::RIGHT_CENTER,
            side,
            egui::FontId::proportional(13.0),
            theme::MUTED,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Título pequeno no topo de um menu.
fn menu_title(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(theme::strong(text, 13.5, theme::TEXT));
    });
    ui.add_space(2.0);
}

impl App {
    pub(super) fn status_bar(&mut self, ui: &mut Ui, rect: Rect) {
        // A dica só aparece se sobrar espaço; com o navegador aberto a área encolhe.
        let controls_width = 400.0;
        if rect.width() > controls_width + 330.0 {
            let hint_width = rect.width() - controls_width - 16.0;
            let mut hint = ui.new_child(
                UiBuilder::new()
                    .id_salt("dica-entrada")
                    .max_rect(Rect::from_min_size(
                        rect.min + vec2(10.0, 0.0),
                        vec2(hint_width, rect.height()),
                    ))
                    .layout(Layout::left_to_right(Align::Center)),
            );
            hint.add(egui::Label::new(theme::label(
                "Enter envia · Shift+Enter quebra linha · arraste arquivos para anexar",
                12.5,
                theme::FAINT,
            )));
        }

        let mut controls = ui.new_child(
            UiBuilder::new()
                .id_salt("barra-de-status")
                .max_rect(rect)
                .layout(Layout::right_to_left(Align::Center)),
        );
        // Da direita para a esquerda: uso do plano, modo, nível, modelo.
        controls.add_space(8.0);
        let fetching = self
            .usage_in_flight
            .load(std::sync::atomic::Ordering::Relaxed);
        if usage_view::usage_button(
            &mut controls,
            self.usage.as_ref(),
            self.usage_error.is_some(),
            fetching,
        )
        .clicked()
        {
            self.show_usage = !self.show_usage;
        }
        controls.add_space(10.0);
        self.mode_menu(&mut controls);
        controls.add_space(10.0);
        self.effort_menu(&mut controls);
        controls.add_space(10.0);
        self.model_menu(&mut controls);

        ui.allocate_rect(rect, Sense::hover());
    }

    /// Modelo em uso; o menu troca entre os conhecidos ou abre as configurações.
    fn model_menu(&mut self, ui: &mut Ui) {
        let current = self.cfg.model.clone();
        let response = menu_button(ui, &current, "Modelo");
        let mut chosen: Option<String> = None;
        let mut open_settings = false;
        let mut popup = egui::Popup::menu(&response).width(250.0);
        if self.preview_menu.as_deref() == Some("modelo") {
            popup = popup.open(true);
        }
        popup.show(|ui| {
            menu_title(ui, "Modelo");
            let known = ["glm-5.4", "glm-5.1", "glm-4.5-air"];
            let mut list: Vec<&str> = Vec::new();
            if !known.contains(&current.as_str()) {
                // Um modelo digitado nas configurações também aparece na lista.
                list.push(current.as_str());
            }
            list.extend(known);
            for model in list {
                if menu_item(ui, model, "", model == current, "").clicked() {
                    chosen = Some(model.to_string());
                }
            }
            ui.add_space(4.0);
            ui.separator();
            if ui
                .add(
                    egui::Button::new(theme::label("Outro modelo…", 13.5, theme::LINK))
                        .frame(false),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                open_settings = true;
            }
            ui.add_space(4.0);
        });
        if let Some(model) = chosen {
            self.cfg.model = model;
            let _ = self.cfg.save();
        }
        if open_settings {
            self.open_settings();
        }
    }

    /// Quanto o modelo pensa antes de responder.
    fn effort_menu(&mut self, ui: &mut Ui) {
        let current = self.cfg.effort.clone();
        let shown = config::EFFORT_LEVELS
            .iter()
            .find(|(value, _)| *value == current.trim())
            .map(|(_, name)| *name)
            .unwrap_or("Alto");
        let response = menu_button(ui, shown, "Nível do raciocínio");
        let mut chosen: Option<String> = None;
        let mut popup = egui::Popup::menu(&response).width(330.0);
        if self.preview_menu.as_deref() == Some("nivel") {
            popup = popup.open(true);
        }
        popup.show(|ui| {
            menu_title(ui, "Nível do raciocínio");
            for (value, name) in config::EFFORT_LEVELS {
                let description = match value {
                    "low" => "Responde rápido, pensando pouco. Bom para perguntas simples.",
                    "medium" => "Equilíbrio entre rapidez e cuidado.",
                    "high" => "Pensa bastante antes de responder. É o padrão.",
                    _ => "Pensa o máximo possível. Mais lento e gasta mais do plano.",
                };
                if menu_item(ui, name, description, value == current.trim(), "").clicked() {
                    chosen = Some(value.to_string());
                }
            }
            ui.add_space(4.0);
        });
        if let Some(value) = chosen {
            self.cfg.effort = value;
            let _ = self.cfg.save();
        }
    }

    /// Modo de permissão: quanto o assistente decide sozinho antes de agir.
    fn mode_menu(&mut self, ui: &mut Ui) {
        let current = self.mode;
        let response = menu_button(ui, current.name(), "Modo");
        let mut chosen: Option<PermissionMode> = None;
        let mut confirm = false;
        let mut popup = egui::Popup::menu(&response).width(340.0);
        // Modo de prévia (variável GLM_DESKTOP_PREVIA=modo): abre o menu sozinho.
        if self.preview_menu.as_deref() == Some("modo") {
            popup = popup.open(true);
        }
        popup.show(|ui| {
            menu_title(ui, "Modo");
            let keys = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5];
            for (index, mode) in PermissionMode::ALL.into_iter().enumerate() {
                // O número do atalho escolhe a opção com o menu aberto.
                if ui.input(|input| input.key_pressed(keys[index])) {
                    chosen = Some(mode);
                }
                let side = if mode == PermissionMode::Bypass {
                    "Ativar"
                } else {
                    ""
                };
                if menu_item(ui, mode.name(), mode.description(), mode == current, side).clicked() {
                    chosen = Some(mode);
                }
            }
            ui.add_space(4.0);
        });
        match chosen {
            Some(PermissionMode::Bypass) if current != PermissionMode::Bypass => confirm = true,
            Some(mode) => self.mode = mode,
            None => {}
        }
        if confirm {
            self.confirm_bypass = true;
        }
    }

    /// Pergunta antes de ligar "Ignorar permissões".
    pub(super) fn bypass_confirmation(&mut self, ctx: &egui::Context) {
        let mut answer: Option<bool> = None;
        // A janela fica aberta até o usuário responder ou fechá-la.
        let mut open = self.confirm_bypass;
        egui::Window::new(theme::strong("Ignorar permissões?", 15.5, theme::TEXT))
            .id(egui::Id::unique("janela-ignorar-permissoes"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(egui::CornerRadius::same(16))
                    .inner_margin(20)
                    .shadow(theme::soft_shadow()),
            )
            .show(ctx, |ui| {
                ui.set_width(430.0);
                ui.add(
                    egui::Label::new(theme::label(
                        "Com isso o assistente altera arquivos, executa comandos e age em sites \
                         sem pedir a sua confirmação. Um texto malicioso numa página da web pode \
                         induzir uma ação indesejada.\n\nA opção vale até você fechar o aplicativo.",
                        14.0,
                        theme::TEXT_2,
                    ))
                    .wrap_mode(TextWrapMode::Wrap),
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Primary,
                        theme::primary_button(theme::label(
                            "Ativar mesmo assim",
                            14.0,
                            Color32::WHITE,
                        )),
                        true,
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                    {
                        answer = Some(true);
                    }
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Secondary,
                        theme::secondary_button(theme::label("Cancelar", 14.0, theme::TEXT)),
                        true,
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                    {
                        answer = Some(false);
                    }
                });
            });
        if answer == Some(true) {
            self.mode = PermissionMode::Bypass;
        }
        self.confirm_bypass = open && answer.is_none();
    }
}
