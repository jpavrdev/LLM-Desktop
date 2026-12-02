//! Janela de configurações: chave, endereço, modelo, limite de tamanho e pasta
//! de trabalho.

use super::{config, icons, theme, App};
use egui::{Color32, Stroke, TextStyle};

impl App {
    pub(super) fn open_settings(&mut self) {
        self.draft = self.cfg.clone();
        // A chave volta a ficar escondida cada vez que a janela abre.
        self.show_api_key = false;
        self.show_settings = true;
    }

    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        let mut save = false;
        let mut cancel = false;
        // "Modelos locais…" fecha esta janela e abre a outra.
        let mut to_local = false;

        egui::Window::new(theme::strong("Configurações", 16.0, theme::TEXT))
            .id(egui::Id::unique("janela-configuracoes"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(560.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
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
                ui.set_width(520.0);
                ui.add_space(4.0);

                ui.label(theme::strong("Chave da API da Z.ai", 14.0, theme::TEXT));
                // A chave fica escondida por padrão. O olho revela ou esconde de
                // novo, e o botão ao lado copia para a área de transferência.
                let mut copied = false;
                ui.horizontal(|ui| {
                    let field_width = (ui.available_width() - 112.0).max(200.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.draft.api_key)
                            .password(!self.show_api_key)
                            .font(TextStyle::Body)
                            .desired_width(field_width),
                    );
                    let shown = self.show_api_key;
                    if theme::icon_button(ui, move |painter, center| {
                        if shown {
                            icons::eye_off(painter, center, theme::TEXT_2);
                        } else {
                            icons::eye(painter, center, theme::TEXT_2);
                        }
                    })
                    .on_hover_text(if self.show_api_key {
                        "Ocultar a chave"
                    } else {
                        "Mostrar a chave"
                    })
                    .clicked()
                    {
                        self.show_api_key = !self.show_api_key;
                    }
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Secondary,
                        theme::secondary_button(theme::label("Copiar", 13.0, theme::TEXT))
                            .min_size(egui::vec2(0.0, 30.0)),
                        true,
                    )
                    .on_hover_text("Copia a chave para a área de transferência")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    {
                        ui.ctx().copy_text(self.draft.api_key.clone());
                        copied = true;
                    }
                });
                if copied {
                    ui.label(theme::label("Chave copiada.", 12.5, theme::MUTED));
                } else {
                    ui.add_space(2.0);
                }
                ui.label(theme::label(
                    "Você encontra suas chaves no painel da Z.ai, em API Keys.",
                    13.0,
                    theme::MUTED,
                ));
                ui.add_space(8.0);

                ui.label(theme::strong("Endereço da API", 14.0, theme::TEXT));
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft.base_url)
                        .font(TextStyle::Body)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(8.0);

                ui.label(theme::strong("Modelo", 14.0, theme::TEXT));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.draft.model)
                            .font(TextStyle::Body)
                            .desired_width(220.0),
                    );
                    for model in ["glm-5.4", "glm-5.1", "glm-4.5-air"] {
                        if theme::add_button(
                            ui,
                            theme::ButtonStyle::Secondary,
                            theme::secondary_button(theme::label(model, 13.0, theme::TEXT_2))
                                .min_size(egui::vec2(0.0, 30.0)),
                            true,
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                        {
                            self.draft.model = model.to_string();
                        }
                    }
                });
                ui.add_space(8.0);

                // Limite de contexto do modelo: é com ele que o aplicativo avisa
                // quando a conversa está acabando.
                ui.label(theme::strong("Contexto do modelo", 14.0, theme::TEXT));
                let known = config::known_context_window(&self.draft.model);
                ui.horizontal(|ui| {
                    let mut value = self
                        .draft
                        .context_window
                        .or(known)
                        .unwrap_or(200_000)
                        .clamp(1_000, 100_000_000) as u32;
                    let response = ui
                        .add(
                            egui::DragValue::new(&mut value)
                                .range(1_000..=100_000_000)
                                .speed(2_000.0)
                                .custom_formatter(|number, _| {
                                    crate::usage::thousands(number as u64)
                                })
                                .custom_parser(|text| {
                                    let digits: String =
                                        text.chars().filter(char::is_ascii_digit).collect();
                                    digits.parse::<f64>().ok()
                                }),
                        )
                        .on_hover_text("Quantos tokens o modelo lê de cada vez");
                    if response.changed() {
                        self.draft.context_window = Some(u64::from(value));
                    }
                    if self.draft.context_window.is_some()
                        && theme::text_button(ui, "Usar o padrão", 13.0, theme::LINK).clicked()
                    {
                        self.draft.context_window = None;
                    }
                });
                ui.label(theme::label(
                    match (self.draft.context_window, known) {
                        (Some(_), Some(known)) => format!(
                            "Você definiu este limite. O padrão deste modelo é {} tokens.",
                            crate::usage::thousands(known)
                        ),
                        (Some(_), None) => "Você definiu este limite.".to_string(),
                        (None, Some(_)) => {
                            "É o quanto o modelo lê de cada vez. Faltando 15%, o aplicativo avisa."
                                .to_string()
                        }
                        (None, None) => {
                            "Não sei o limite deste modelo. Informe, para o aplicativo \
                                         avisar quando o contexto da conversa estiver acabando."
                                .to_string()
                        }
                    },
                    13.0,
                    theme::MUTED,
                ));
                ui.add_space(8.0);

                // Modelos que rodam no próprio computador ficam em janela própria.
                ui.horizontal(|ui| {
                    ui.label(theme::strong("Modelos locais", 14.0, theme::TEXT));
                    let count = self.draft.other_models.len();
                    ui.label(theme::label(
                        match count {
                            0 => "nenhum".to_string(),
                            1 => "1 adicionado".to_string(),
                            n => format!("{n} adicionados"),
                        },
                        13.0,
                        theme::MUTED,
                    ));
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Secondary,
                        theme::secondary_button(theme::label("Gerenciar…", 13.0, theme::TEXT))
                            .min_size(egui::vec2(0.0, 30.0)),
                        true,
                    )
                    .on_hover_text("Abre a janela de modelos locais (Ollama, LM Studio…)")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    {
                        to_local = true;
                    }
                });
                ui.label(theme::label(
                    "Rodam no seu computador, por um servidor como o Ollama, e não usam o plano \
                     da Z.ai.",
                    13.0,
                    theme::MUTED,
                ));
                ui.add_space(8.0);

                ui.label(theme::strong(
                    "Limite de tamanho da resposta",
                    14.0,
                    theme::TEXT,
                ));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.draft.max_tokens)
                            .range(1024..=131_072)
                            .speed(2000.0)
                            .suffix(" tokens"),
                    );
                    ui.add(
                        egui::Label::new(theme::label(
                            "Teto de cada resposta, contando o raciocínio. Se bater nele, o assistente \
                             segue sozinho.",
                            13.0,
                            theme::MUTED,
                        ))
                        .wrap_mode(egui::TextWrapMode::Wrap),
                    );
                });
                ui.add_space(8.0);

                ui.label(theme::strong("Pasta de trabalho", 14.0, theme::TEXT));
                ui.horizontal(|ui| {
                    let label = match &self.draft.workspace {
                        Some(path) => path.to_string_lossy().into_owned(),
                        None => format!(
                            "padrão: {}",
                            crate::tools::display(&crate::tools::default_workspace())
                        ),
                    };
                    ui.label(theme::label(label, 13.5, theme::TEXT_2));
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Secondary,
                        theme::secondary_button(theme::label("Escolher…", 13.0, theme::TEXT))
                            .min_size(egui::vec2(0.0, 30.0)),
                        true,
                    )
                    .on_hover_text("O assistente grava nesta pasta sem pedir")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_title("Escolha a pasta de trabalho")
                            .pick_folder()
                        {
                            self.draft.workspace = Some(path);
                        }
                    }
                    if self.draft.workspace.is_some()
                        && theme::text_button(ui, "Remover", 13.0, theme::TEXT_2)
                            .on_hover_text("Volta para a pasta do usuário")
                            .clicked()
                    {
                        self.draft.workspace = None;
                    }
                });
                ui.add(
                    egui::Label::new(theme::label(
                        "É a pasta em que o assistente cria e altera arquivos sem pedir. Ele lê \
                         qualquer pasta do computador; para gravar fora desta, pede confirmação.",
                        13.0,
                        theme::MUTED,
                    ))
                    .wrap_mode(egui::TextWrapMode::Wrap),
                );

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let ready = config::is_ready(&self.draft);
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Primary,
                        theme::primary_button(theme::label("Salvar", 14.0, Color32::WHITE)),
                        ready,
                    )
                    .on_disabled_hover_text("Preencha a chave, o endereço e o modelo.")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    {
                        save = true;
                    }
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Secondary,
                        theme::secondary_button(theme::label("Cancelar", 14.0, theme::TEXT)),
                        true,
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    {
                        cancel = true;
                    }
                });
            });

        if save {
            self.cfg = self.draft.clone();
            self.show_settings = false;
            self.want_focus = true;
            self.banner = Some(match self.cfg.save() {
                Ok(()) => ("Configurações salvas.".to_string(), false),
                Err(e) => (
                    format!("Usei as configurações, mas não consegui salvar o arquivo: {e}"),
                    true,
                ),
            });
        } else {
            self.show_settings = open && !cancel && !to_local;
        }
        if to_local {
            self.open_local_models(ctx);
        }
    }
}
