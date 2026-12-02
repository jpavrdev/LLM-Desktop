//! A linha de rodapé, abaixo da caixa de mensagem: a dica de atalhos à
//! esquerda e, à direita, modelo, nível do raciocínio, modo de permissão e o uso
//! do plano, como na barra do Claude Desktop.

use super::{config, icons, local_models, openai, other_models, theme, usage_view, App};
use crate::agent::PermissionMode;
use crate::config::{ExtraModel, ToolsMode};
use egui::{
    pos2, vec2, Align, Align2, Color32, CursorIcon, Key, Layout, Rect, Sense, Stroke, TextWrapMode,
    Ui, UiBuilder,
};

/// Botão de texto da barra que abre um menu. Fundo só sob o ponteiro.
fn menu_button(ui: &mut Ui, text: &str, tip: &str) -> egui::Response {
    theme::text_button(ui, text, 13.0, theme::TEXT_2).on_hover_text(tip)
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
    // Arruma o texto antes de reservar o espaço, para a altura acompanhar a
    // descrição. Ele é pintado, e não posto como rótulo: um rótulo é
    // selecionável e, por cima da linha, ficaria com o ponteiro e com o clique.
    let name = ui.painter().layout_no_wrap(
        name.to_string(),
        egui::FontId::proportional(14.0),
        theme::TEXT,
    );
    let description = (!description.is_empty()).then(|| {
        ui.painter().layout(
            description.to_string(),
            egui::FontId::proportional(12.5),
            theme::MUTED,
            text_width,
        )
    });
    let description_height = description.as_ref().map_or(0.0, |text| text.size().y + 4.0);
    let height = (name.size().y + description_height + 12.0).max(32.0);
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
    let text_pos = pos2(rect.left() + 10.0, rect.top() + 6.0);
    ui.painter().galley(text_pos, name.clone(), theme::TEXT);
    if let Some(description) = description {
        ui.painter().galley(
            pos2(text_pos.x, text_pos.y + name.size().y + 4.0),
            description,
            theme::MUTED,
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

/// Nome de um grupo de opções dentro do menu.
fn menu_subtitle(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.add(egui::Label::new(theme::label(text, 12.5, theme::MUTED)));
    });
}

/// Texto em azul, para as últimas opções de um menu.
fn link_button(ui: &mut Ui, text: &str) -> egui::Response {
    theme::text_button(ui, text, 13.5, theme::LINK)
}

/// Uma seção do menu de modelo: os adicionados de uma origem só (deste
/// computador, ou de outro serviço). Quem for escolhido vai para `pick`.
#[allow(clippy::too_many_arguments)]
fn added_section(
    ui: &mut Ui,
    saved: &[ExtraModel],
    local: bool,
    current: &Option<ExtraModel>,
    title: &str,
    empty: &str,
    pick: &mut Option<String>,
) {
    menu_subtitle(ui, title);
    let mut any = false;
    for model in saved
        .iter()
        .filter(|model| model.source.is_local() == local)
    {
        any = true;
        let active = current.as_ref().map(|current| current.id.as_str()) == Some(model.id.as_str());
        let description = format!(
            "{} · {}",
            model.model,
            openai::server_label(&model.base_url)
        );
        let side = match model.tools {
            ToolsMode::None => "sem ferramentas",
            ToolsMode::Files => "arquivos",
            ToolsMode::All => "",
        };
        if menu_item(ui, model.label.trim(), &description, active, side).clicked() {
            *pick = Some(model.id.clone());
        }
    }
    if !any {
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.add(egui::Label::new(theme::label(empty, 13.0, theme::FAINT)));
        });
    }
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
        let current = self.cfg.other_model().cloned();
        let added = current.is_some();
        controls.add_space(8.0);
        match current.as_ref() {
            Some(model) => {
                // Modelo adicionado: no lugar do anel do plano, uma marca de
                // onde ele vem. O anel só diz respeito ao plano da Z.ai.
                controls.add_space(2.0);
                if model.source.is_local() {
                    local_models::local_chip(&mut controls);
                } else {
                    other_models::service_chip(
                        &mut controls,
                        &openai::server_label(&model.base_url),
                    );
                }
            }
            None => {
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
            }
        }
        // Entre os botões de texto não precisa de espaço: cada um já traz 10 de
        // folga de cada lado, onde aparece o fundo sob o ponteiro.
        controls.add_space(10.0);
        self.mode_menu(&mut controls);
        if !added {
            // O nível do raciocínio é um recurso do modelo da Z.ai.
            self.effort_menu(&mut controls);
        }
        self.model_menu(&mut controls);

        ui.allocate_rect(rect, Sense::hover());
    }

    /// Modelo em uso; o menu troca entre os da Z.ai e os adicionados (deste
    /// computador ou de outro serviço), ou abre as janelas de adicionar.
    fn model_menu(&mut self, ui: &mut Ui) {
        let current = self.cfg.other_model().cloned();
        let response = menu_button(ui, &self.cfg.active_label(), "Modelo");
        let mut pick_cloud: Option<String> = None;
        let mut pick_added: Option<String> = None;
        let mut open_local = false;
        let mut open_other = false;
        let mut popup = egui::Popup::menu(&response).width(300.0);
        if self.preview_menu.as_deref() == Some("modelo") {
            popup = popup.open(true);
        }
        popup.show(|ui| {
            menu_title(ui, "Modelo");

            menu_subtitle(ui, "Z.ai");
            let known = ["glm-5.4", "glm-5.1", "glm-4.5-air"];
            let cloud = self.cfg.model.clone();
            let mut list: Vec<&str> = Vec::new();
            if !known.contains(&cloud.as_str()) {
                // Um modelo digitado nas configurações também aparece na lista.
                list.push(cloud.as_str());
            }
            list.extend(known);
            for model in list {
                if menu_item(ui, model, "", current.is_none() && model == cloud, "").clicked() {
                    pick_cloud = Some(model.to_string());
                }
            }

            let saved = self.cfg.other_models.clone();
            added_section(
                ui,
                &saved,
                false,
                &current,
                "Outras IAs",
                "Nenhum serviço adicionado ainda",
                &mut pick_added,
            );
            added_section(
                ui,
                &saved,
                true,
                &current,
                "Neste computador",
                "Nenhum modelo local ainda",
                &mut pick_added,
            );
            ui.add_space(4.0);
            ui.separator();
            if link_button(ui, "Adicionar outra IA…").clicked() {
                open_other = true;
            }
            if link_button(ui, "Adicionar modelo local…").clicked() {
                open_local = true;
            }
            ui.add_space(4.0);
        });
        if let Some(model) = pick_cloud {
            self.select_cloud(&model);
        }
        if let Some(id) = pick_added {
            self.select_added(Some(&id));
        }
        if open_local {
            self.open_local_models(ui.ctx());
        }
        if open_other {
            self.open_other_models();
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
            Some(mode) => self.set_mode(mode),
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
            self.set_mode(PermissionMode::Bypass);
        }
        self.confirm_bypass = open && answer.is_none();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_ui;

    #[test]
    fn a_menu_item_responds_over_its_name_and_its_description() {
        let ctx = egui::Context::default();
        let draw = |ui: &mut Ui| {
            menu_item(
                ui,
                "Qwen 2.5 1.5B",
                "qwen2.5:1.5b · Ollama",
                false,
                "arquivos",
            )
        };
        let row = test_ui::pass(&ctx, Vec::new(), draw);
        // Sobre as letras do nome e sobre as da descrição. (Com rótulos em vez
        // de texto pintado, cada um ficava com o ponteiro e com o clique.)
        let on_name = pos2(row.rect.left() + 14.0, row.rect.top() + 14.0);
        let on_description = pos2(row.rect.left() + 14.0, row.rect.bottom() - 12.0);
        assert!(test_ui::pass(&ctx, test_ui::move_to(on_name), draw).hovered());
        assert!(test_ui::pass(&ctx, test_ui::move_to(on_description), draw).hovered());
        assert!(test_ui::click(&ctx, on_name, draw).clicked());
        assert!(test_ui::click(&ctx, on_description, draw).clicked());
    }

    #[test]
    fn a_menu_link_responds_over_its_text() {
        let ctx = egui::Context::default();
        let draw = |ui: &mut Ui| link_button(ui, "Adicionar modelo local…");
        let link = test_ui::pass(&ctx, Vec::new(), draw);
        let on_text = pos2(link.rect.center().x, link.rect.center().y);
        assert!(test_ui::pass(&ctx, test_ui::move_to(on_text), draw).hovered());
        assert!(test_ui::click(&ctx, on_text, draw).clicked());
    }

    /// Registra o motivo de os itens de menu pintarem o texto em vez de usar
    /// rótulos: um rótulo comum é selecionável e, posto sobre uma área clicável,
    /// fica com o ponteiro e com o clique dela.
    #[test]
    fn a_plain_label_on_top_of_a_row_takes_its_pointer() {
        let ctx = egui::Context::default();
        let draw = |ui: &mut Ui| {
            let (rect, response) = ui.allocate_exact_size(vec2(300.0, 32.0), Sense::click());
            let mut text = ui.new_child(
                UiBuilder::new()
                    .max_rect(rect.shrink(4.0))
                    .layout(Layout::top_down(Align::Min)),
            );
            text.add(egui::Label::new("Nome"));
            response
        };
        test_ui::pass(&ctx, Vec::new(), draw);
        let over_the_text = pos2(20.0, 16.0);
        assert!(!test_ui::pass(&ctx, test_ui::move_to(over_the_text), draw).hovered());
        assert!(!test_ui::click(&ctx, over_the_text, draw).clicked());
        // Fora do rótulo, a linha responde.
        assert!(test_ui::pass(&ctx, test_ui::move_to(pos2(290.0, 16.0)), draw).hovered());
    }
}
