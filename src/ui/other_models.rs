//! Janela "Outras IAs": para usar a IA de outro serviço, o usuário cola a chave
//! dele, vê os modelos que o serviço oferece e escolhe um. O modelo escolhido
//! passa a aparecer no menu Modelo e a receber as ferramentas do aplicativo.

use super::{config, icons, local_models, providers, theme, App};
use crate::config::{ExtraModel, Source, ToolsMode};
use egui::Key;
use egui::{
    pos2, vec2, Align, Align2, Color32, CursorIcon, Layout, Sense, Stroke, TextStyle, TextWrapMode,
    Ui, UiBuilder,
};

/// Marca no lugar do anel de uso do plano: o modelo em uso é de outro serviço.
pub fn service_chip(ui: &mut Ui, name: &str) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        name.to_string(),
        egui::FontId::proportional(13.0),
        theme::MUTED,
    );
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + egui::vec2(16.0, 26.0), Sense::hover());
    ui.painter().galley(
        pos2(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0),
        galley,
        theme::MUTED,
    );
    response.on_hover_text(format!(
        "Este modelo é do serviço {name}. As mensagens vão para ele, e não usam o plano da Z.ai."
    ))
}

fn wrapped(text: impl Into<String>, size: f32, color: Color32) -> egui::Label {
    egui::Label::new(theme::label(text, size, color)).wrap_mode(TextWrapMode::Wrap)
}

/// Campo de senha com o botão do olho. `shown` diz se a chave aparece aberta.
fn key_field(
    ui: &mut Ui,
    key: &mut String,
    shown: &mut bool,
    salt: &'static str,
    width: f32,
) -> egui::Response {
    let response = ui.add(
        egui::TextEdit::singleline(key)
            .id_salt(salt)
            .password(!*shown)
            .font(TextStyle::Body)
            .desired_width(width),
    );
    let is_shown = *shown;
    let toggle = theme::icon_button(ui, move |painter, center| {
        if is_shown {
            icons::eye_off(painter, center, theme::TEXT_2);
        } else {
            icons::eye(painter, center, theme::TEXT_2);
        }
    })
    .on_hover_text(if *shown {
        "Ocultar a chave"
    } else {
        "Mostrar a chave"
    });
    if toggle.clicked() {
        *shown = !*shown;
    }
    response
}

impl App {
    /// Abre a janela "Outras IAs".
    pub(super) fn open_other_models(&mut self) {
        // As duas janelas ficam no meio da tela; só uma de cada vez.
        self.show_settings = false;
        self.show_local = false;
        self.other_notice = None;
        self.show_other = true;
    }

    /// O serviço escolhido na janela, ou `None` quando é "Outro".
    fn chosen_provider(&self) -> Option<&'static providers::Provider> {
        providers::PROVIDERS.get(self.other_choice)
    }

    /// Endereço e formato de API que valem na janela agora.
    fn chosen_service(&self) -> (String, Source) {
        match self.chosen_provider() {
            Some(provider) => (provider.base.to_string(), provider.source),
            None => (self.other_address.clone(), self.other_protocol),
        }
    }

    /// Lê a lista de modelos do serviço em outra thread; o resultado chega por
    /// `other_rx`.
    fn read_other_models(&mut self, ctx: &egui::Context) {
        let provider = self
            .chosen_provider()
            .map_or("outro", |provider| provider.id);
        let (address, source) = self.chosen_service();
        let key = self.other_key.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.other_rx = Some(rx);
        self.other_listing = true;
        self.other_error = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = providers::list(provider, &address, source, &key);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    /// Guarda um modelo de outro serviço e salva. Se nenhum modelo adicionado
    /// estava em uso, o novo passa a ser o modelo em uso. Devolve se ficou.
    fn add_other_model(
        &mut self,
        address: &str,
        source: Source,
        model: &str,
        label: &str,
        context: u32,
    ) -> bool {
        let activate = self.cfg.other_model().is_none();
        let id = config::new_local_id();
        self.cfg.other_models.push(ExtraModel {
            id: id.clone(),
            label: if label.trim().is_empty() {
                crate::openai::pretty_name(model)
            } else {
                label.trim().to_string()
            },
            base_url: if source == Source::Anthropic {
                // O cliente da API Messages completa com `/v1/messages`.
                crate::providers::trim_v1(address)
            } else {
                crate::openai::normalize_base_url(address)
            },
            model: model.trim().to_string(),
            api_key: self.other_key.trim().to_string(),
            tools: ToolsMode::All,
            context,
            source,
        });
        if activate {
            self.cfg.active_other = Some(id);
        }
        let _ = self.cfg.save();
        activate
    }

    /// Recebe o resultado da leitura dos modelos do serviço.
    pub(super) fn tick_other(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.other_rx.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(models)) => {
                self.other_listing = false;
                self.other_found = models;
                self.other_error = None;
                ctx.request_repaint();
            }
            Ok(Err(message)) => {
                self.other_listing = false;
                self.other_found.clear();
                self.other_error = Some(message);
                ctx.request_repaint();
            }
            Err(_) => self.other_rx = Some(rx),
        }
    }

    pub(super) fn other_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_other;
        // O que os botões pediram neste quadro; é feito depois de desenhar.
        let mut list = false;
        let mut add: Vec<(String, String)> = Vec::new();
        let mut add_manual = false;
        let mut remove: Vec<String> = Vec::new();
        let mut use_model: Vec<String> = Vec::new();
        let mut save_needed = false;
        let service_name = self
            .chosen_provider()
            .map_or("Outro", |provider| provider.name)
            .to_string();

        egui::Window::new(theme::strong("Outras IAs", 16.0, theme::TEXT))
            .id(egui::Id::unique("janela-outras-ias"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(664.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(egui::CornerRadius::same(16))
                    .inner_margin(20)
                    .shadow(egui::Shadow {
                        offset: [0, 8],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(38),
                    }),
            )
            .show(ctx, |ui| {
                ui.set_width(620.0);
                ui.add_space(4.0);
                ui.add(wrapped(
                    "Use a IA de outro serviço: cole a chave dele, escolha um modelo e converse. \
                     As mensagens vão para esse serviço, na conta dele; o plano da Z.ai não entra.",
                    13.5,
                    theme::MUTED,
                ));
                ui.add_space(10.0);

                // ---- Serviço ----
                ui.label(theme::strong("Serviço", 14.0, theme::TEXT));
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    for (index, provider) in providers::PROVIDERS.iter().enumerate() {
                        let selected = self.other_choice == index;
                        let text = theme::label(
                            provider.name,
                            13.0,
                            if selected { theme::TEXT } else { theme::TEXT_2 },
                        );
                        if theme::add_button(
                            ui,
                            theme::ButtonStyle::Secondary,
                            theme::secondary_button(text).min_size(vec2(0.0, 28.0)),
                            true,
                        )
                        .on_hover_text(format!("Usar os modelos do {}", provider.name))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                        {
                            self.other_choice = index;
                            self.other_address = provider.base.to_string();
                            self.other_protocol = provider.source;
                            self.other_found.clear();
                            self.other_error = None;
                        }
                    }
                    let other = providers::PROVIDERS.len();
                    let selected = self.other_choice == other;
                    let text = theme::label(
                        "Outro…",
                        13.0,
                        if selected { theme::TEXT } else { theme::TEXT_2 },
                    );
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Secondary,
                        theme::secondary_button(text).min_size(vec2(0.0, 28.0)),
                        true,
                    )
                    .on_hover_text("Qualquer serviço com a API da OpenAI ou da Anthropic")
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                    {
                        self.other_choice = other;
                        self.other_found.clear();
                        self.other_error = None;
                    }
                });
                ui.add_space(6.0);

                // ---- Chave ----
                ui.label(theme::strong("Chave da API", 14.0, theme::TEXT));
                ui.horizontal(|ui| {
                    let field_width = (ui.available_width() - 48.0).max(200.0);
                    key_field(
                        ui,
                        &mut self.other_key,
                        &mut self.other_show_key,
                        "chave-de-outro-servico",
                        field_width,
                    );
                });
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(2.0);
                    if let Some(provider) = self.chosen_provider() {
                        ui.label(theme::label("Criar uma chave em", 13.0, theme::MUTED));
                        if theme::text_button(ui, provider.site, 13.0, theme::LINK)
                            .on_hover_text("Abre no navegador do computador")
                            .clicked()
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(provider.site));
                        }
                    } else {
                        ui.label(theme::label(
                            "A chave é a do serviço. Ela fica guardada neste computador, \
                             no arquivo de configuração.",
                            13.0,
                            theme::MUTED,
                        ));
                    }
                });

                // ---- "Outro": endereço e formato ----
                if self.chosen_provider().is_none() {
                    ui.add_space(8.0);
                    ui.label(theme::strong("Endereço", 14.0, theme::TEXT));
                    ui.horizontal(|ui| {
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut self.other_address)
                                .id_salt("endereco-de-outro-servico")
                                .font(TextStyle::Body)
                                .hint_text("https://…/v1")
                                .desired_width((ui.available_width() - 150.0).max(200.0)),
                        );
                        if response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
                        {
                            list = true;
                        }
                        if theme::add_button(
                            ui,
                            theme::ButtonStyle::Secondary,
                            theme::secondary_button(theme::label("Ver modelos", 13.0, theme::TEXT))
                                .min_size(vec2(0.0, 30.0)),
                            !self.other_listing,
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                        {
                            list = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(theme::label("Formato da API", 13.0, theme::TEXT_2));
                        let mut changed = false;
                        changed |= ui
                            .radio_value(&mut self.other_protocol, Source::OpenAi, "da OpenAI")
                            .on_hover_text(
                                "OpenAI, Gemini, DeepSeek, Groq, Mistral, OpenRouter e outros",
                            )
                            .changed();
                        changed |= ui
                            .radio_value(
                                &mut self.other_protocol,
                                Source::Anthropic,
                                "da Anthropic (Claude)",
                            )
                            .on_hover_text("Claude e serviços compatíveis com a API Messages")
                            .changed();
                        if changed {
                            self.other_found.clear();
                            self.other_error = None;
                        }
                    });
                }

                // ---- Como está a leitura ----
                if self.other_listing {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(theme::label(
                            format!("Lendo os modelos de {service_name}…"),
                            13.5,
                            theme::MUTED,
                        ));
                    });
                } else if let Some(error) = &self.other_error {
                    ui.add(wrapped(error.clone(), 13.0, theme::ERROR));
                } else if !self.other_found.is_empty() {
                    let n = self.other_found.len();
                    ui.label(theme::label(
                        match n {
                            1 => format!("1 modelo em {service_name}"),
                            n => format!("{n} modelos em {service_name}"),
                        },
                        13.0,
                        theme::MUTED,
                    ));
                }
                if let Some(notice) = &self.other_notice {
                    ui.add(wrapped(notice.clone(), 13.0, theme::OK));
                }
                if self.chosen_provider().is_some() {
                    ui.add_space(6.0);
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Primary,
                        theme::primary_button(theme::label(
                            format!("Ver modelos de {service_name}"),
                            14.0,
                            Color32::WHITE,
                        )),
                        !self.other_key.trim().is_empty() && !self.other_listing,
                    )
                    .on_disabled_hover_text("Cole a chave do serviço")
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                    {
                        list = true;
                    }
                }

                // Altura da parte que rola, estimada pelo que ela tem, para a
                // janela crescer até o conteúdo. (Sozinha, a área de rolagem
                // ficaria do tamanho que a janela tinha no primeiro quadro.)
                let added_count = self
                    .cfg
                    .other_models
                    .iter()
                    .filter(|model| !model.source.is_local())
                    .count();
                let found = if self.other_found.is_empty() {
                    0.0
                } else {
                    36.0 + self.other_found.len() as f32 * 30.0
                };
                let mut needed = found + 42.0;
                if self.other_manual {
                    needed += 36.0;
                }
                needed += 42.0 + added_count.max(1) as f32 * 34.0;
                // A janela inteira tem de caber na tela: o que vem antes da lista ocupa
                // uns 610 pixels.
                let room = (ui.ctx().content_rect().height() - 610.0).max(130.0);
                let list_height = needed.min(room.max(90.0));
                let (area, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), list_height), Sense::hover());
                let mut list = ui.new_child(
                    UiBuilder::new()
                        .id_salt("lista-de-outros-servicos")
                        .max_rect(area)
                        .layout(Layout::top_down(Align::Min)),
                );
                egui::ScrollArea::vertical()
                    .id_salt("modelos-de-outros-servicos")
                    .max_height(list_height)
                    .show(&mut list, |ui| {
                        // ---- Modelos do serviço ----
                        if !self.other_found.is_empty() {
                            ui.add_space(8.0);
                            ui.label(theme::strong("Modelos do serviço", 14.0, theme::TEXT));
                            ui.add_space(2.0);
                            let (address, source) = self.chosen_service();
                            let saved = self.cfg.other_models.clone();
                            for model in &self.other_found {
                                let added = saved.iter().any(|saved| {
                                    saved.model == model.id
                                        && same_service(&saved.base_url, &address, source)
                                });
                                ui.horizontal(|ui| {
                                    ui.add_space(4.0);
                                    ui.label(theme::label(model.label.clone(), 13.5, theme::TEXT));
                                    ui.add(
                                        egui::Label::new(theme::label(
                                            model.id.clone(),
                                            12.5,
                                            theme::MUTED,
                                        ))
                                        .truncate(),
                                    )
                                    .on_hover_text(&model.id);
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if added {
                                            local_models::done_label(
                                                ui,
                                                "adicionado",
                                                "Este modelo já está na sua lista",
                                            );
                                        } else if local_models::row_button(ui, "Adicionar", true)
                                            .clicked()
                                        {
                                            add.push((model.id.clone(), model.label.clone()));
                                        }
                                    });
                                });
                            }
                        }

                        // ---- Adicionar à mão ----
                        ui.add_space(12.0);
                        let (row_left, row_top) = (ui.cursor().left(), ui.cursor().top());
                        let header = ui
                            .horizontal(|ui| {
                                let response =
                                    theme::text_button(ui, "Adicionar à mão", 13.5, theme::TEXT_2)
                                        .on_hover_text("Para serviços que não listam os modelos");
                                icons::chevron(
                                    ui.painter(),
                                    pos2(row_left + 5.0, row_top + 13.0),
                                    theme::MUTED,
                                    self.other_manual,
                                );
                                ui.label(theme::label(
                                    "para serviços que não listam os modelos",
                                    12.5,
                                    theme::FAINT,
                                ));
                                response.clicked()
                            })
                            .inner;
                        if header {
                            self.other_manual = !self.other_manual;
                        }
                        if self.other_manual {
                            ui.horizontal(|ui| {
                                ui.add_space(18.0);
                                ui.label(theme::label("Modelo", 13.0, theme::TEXT_2));
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.other_manual_model)
                                        .id_salt("modelo-de-outro-servico")
                                        .hint_text("como o serviço o chama")
                                        .desired_width(220.0),
                                );
                                let ready = !self.other_manual_model.trim().is_empty()
                                    && !self.other_key.trim().is_empty()
                                    && !self.chosen_service().0.trim().is_empty();
                                if local_models::row_button(ui, "Adicionar", ready)
                                    .on_disabled_hover_text(
                                        "Cole a chave e digite o nome do modelo",
                                    )
                                    .clicked()
                                {
                                    add_manual = true;
                                }
                            });
                        }

                        // ---- Adicionados ----
                        ui.add_space(14.0);
                        ui.label(theme::strong("Adicionados", 14.0, theme::TEXT));
                        ui.add_space(2.0);
                        let mut any = false;
                        let active = self.cfg.active_other.clone();
                        for model in &mut self.cfg.other_models {
                            if model.source.is_local() {
                                continue;
                            }
                            any = true;
                            let id = model.id.clone();
                            let in_use = active.as_deref() == Some(id.as_str());
                            let where_ = format!(
                                "{} · {}",
                                model.model,
                                crate::openai::server_label(&model.base_url)
                            );
                            let _ = ui.push_id(&id, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add_space(4.0);
                                    let (dot, _) =
                                        ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                                    ui.painter().circle_filled(
                                        dot.center(),
                                        4.5,
                                        if in_use {
                                            theme::ACCENT
                                        } else {
                                            theme::BORDER_DARK
                                        },
                                    );
                                    let response = ui.add(
                                        egui::TextEdit::singleline(&mut model.label)
                                            .font(TextStyle::Body)
                                            .desired_width(152.0),
                                    );
                                    save_needed |= response.lost_focus();
                                    ui.add_sized(
                                        [172.0, 22.0],
                                        egui::Label::new(theme::label(where_, 12.5, theme::MUTED))
                                            .truncate(),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if in_use {
                                            ui.label(theme::label("em uso", 13.0, theme::MUTED));
                                        } else if local_models::row_button(ui, "Usar", true)
                                            .on_hover_text("Torna este o modelo da conversa")
                                            .clicked()
                                        {
                                            use_model.push(id.clone());
                                        }
                                        let chosen = egui::ComboBox::from_id_salt("ferramentas")
                                            .selected_text(format!(
                                                "Ferramentas: {}",
                                                model.tools.name()
                                            ))
                                            .show_ui(ui, |ui| {
                                                ToolsMode::ALL.into_iter().find_map(|mode| {
                                                    ui.selectable_value(
                                                        &mut model.tools,
                                                        mode,
                                                        mode.name(),
                                                    )
                                                    .on_hover_text(mode.description())
                                                    .clicked()
                                                    .then_some(mode)
                                                })
                                            })
                                            .inner;
                                        if chosen.is_some() {
                                            save_needed = true;
                                        }
                                        if theme::icon_button(ui, |painter, center| {
                                            icons::cross(painter, center, theme::TEXT_2)
                                        })
                                        .on_hover_text("Remover este modelo")
                                        .clicked()
                                        {
                                            remove.push(id.clone());
                                        }
                                    });
                                });
                            });
                        }
                        if !any {
                            ui.add(wrapped(
                                "Nenhum ainda. Cole a chave do serviço, clique em Ver modelos e \
                                 escolha um.",
                                13.0,
                                theme::MUTED,
                            ));
                        }
                        ui.add_space(6.0);
                    });
            });

        // ---- O que foi pedido ----
        if save_needed {
            let _ = self.cfg.save();
        }
        if list || !add.is_empty() || add_manual || !remove.is_empty() || !use_model.is_empty() {
            self.other_notice = None;
        }
        if list {
            self.read_other_models(ctx);
        }
        let (address, source) = self.chosen_service();
        let context = self
            .chosen_provider()
            .map_or(128_000, |provider| provider.context);
        for (model, label) in add {
            let activated = self.add_other_model(&address, source, &model, &label, context);
            self.other_notice = Some(if activated {
                format!("{label} adicionado e já em uso.")
            } else {
                format!("{label} adicionado. Escolha em Modelo, na barra de status.")
            });
        }
        if add_manual {
            let model = self.other_manual_model.clone();
            let label = crate::openai::pretty_name(&model);
            let activated = self.add_other_model(&address, source, &model, &label, context);
            self.other_manual_model.clear();
            self.other_notice = Some(if activated {
                "Modelo adicionado e já em uso.".to_string()
            } else {
                "Modelo adicionado. Escolha em Modelo, na barra de status.".to_string()
            });
        }
        for id in remove {
            self.remove_added_model(&id);
            self.other_notice = Some("Modelo removido.".to_string());
        }
        for id in use_model {
            self.select_added(Some(&id));
            self.other_notice = Some("Modelo em uso.".to_string());
        }

        self.show_other = open;
        if !open {
            self.other_notice = None;
            if !config::is_ready(&self.cfg) && self.cfg.other_models.is_empty() {
                self.open_settings();
            }
        }
    }
}

/// Se dois endereços levam ao mesmo serviço (o segundo pode ter o `/v1` que o
/// primeiro não tem).
fn same_service(saved: &str, address: &str, source: Source) -> bool {
    let normalize = |text: &str| -> String {
        if source == Source::Anthropic {
            crate::providers::trim_v1(text)
        } else {
            crate::openai::normalize_base_url(text)
        }
    };
    normalize(saved) == normalize(address)
}
