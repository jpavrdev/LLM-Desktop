//! Janela "Modelos locais": acha o servidor que roda modelos no computador,
//! mostra o que ele tem instalado e guarda os modelos escolhidos. Com o
//! Ollama, também baixa modelos pequenos.

use super::{config, icons, openai, theme, App};
use crate::config::{ExtraModel, Source, ToolsMode};
use egui::{
    pos2, vec2, Align, Align2, Color32, CursorIcon, FontId, Key, Layout, Sense, Stroke, TextStyle,
    TextWrapMode, Ui, UiBuilder,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Andamento de um download de modelo. A thread do download escreve e a
/// interface lê.
#[derive(Debug, Default)]
pub struct PullState {
    pub percent: Option<u8>,
    pub status: String,
    /// `None` enquanto baixa; o resultado quando termina.
    pub result: Option<Result<(), String>>,
}

/// Um download em andamento, ou que terminou e ainda não foi conferido.
pub struct Download {
    pub tag: String,
    pub shared: Arc<Mutex<PullState>>,
    pub cancel: Arc<AtomicBool>,
}

/// Guarda de `GLM_DESKTOP_ADICIONAR_LOCAIS`, para o modo de teste rodar uma vez.
#[cfg(debug_assertions)]
static TEST_ADDED: AtomicBool = AtomicBool::new(false);

fn wrapped(text: impl Into<String>, size: f32, color: Color32) -> egui::Label {
    egui::Label::new(theme::label(text, size, color)).wrap_mode(TextWrapMode::Wrap)
}

/// Botão claro e mais baixo, para as linhas das listas.
pub(super) fn row_button(ui: &mut Ui, text: &str, enabled: bool) -> egui::Response {
    theme::add_button(
        ui,
        theme::ButtonStyle::Secondary,
        theme::secondary_button(theme::label(text, 13.0, theme::TEXT)).min_size(vec2(0.0, 26.0)),
        enabled,
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}

/// Texto apagado com um visto, do tamanho de um botão, no lugar dele.
pub(super) fn done_label(ui: &mut Ui, text: &str, tip: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(96.0, 26.0), Sense::hover());
    let y = rect.center().y;
    let width = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(12.5), theme::FAINT)
        .size()
        .x;
    icons::check(
        ui.painter(),
        pos2(rect.right() - width - 18.0, y),
        theme::FAINT,
    );
    ui.painter().text(
        pos2(rect.right() - width - 6.0, y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(12.5),
        theme::FAINT,
    );
    response.on_hover_text(tip);
}

/// Barra de download (ou de "pensando", quando o tamanho ainda é desconhecido)
/// com o botão de cancelar.
fn download_controls(ui: &mut Ui, percent: Option<u8>, status: &str) -> bool {
    let bar = match percent {
        Some(percent) => egui::ProgressBar::new(percent as f32 / 100.0)
            .desired_width(96.0)
            .show_percentage(),
        None => egui::ProgressBar::new(0.0)
            .desired_width(96.0)
            .animate(true),
    };
    ui.add(bar).on_hover_text(status.to_string());
    theme::icon_button(ui, |painter, center| {
        icons::cross(painter, center, theme::TEXT_2)
    })
    .on_hover_text("Cancelar o download")
    .clicked()
}

/// Marca no lugar do anel de uso do plano: o modelo em uso roda no próprio
/// computador e não consome o plano da Z.ai.
pub fn local_chip(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(70.0, 26.0), Sense::hover());
    let y = rect.center().y;
    icons::laptop(ui.painter(), pos2(rect.left() + 12.0, y), theme::MUTED);
    ui.painter().text(
        pos2(rect.left() + 28.0, y),
        Align2::LEFT_CENTER,
        "Local",
        FontId::proportional(13.0),
        theme::TEXT_2,
    );
    response.on_hover_text(
        "Este modelo roda no seu computador, por um servidor local. Não usa o plano da Z.ai.",
    )
}

impl App {
    /// Abre a janela de modelos locais e lê o que o servidor tem.
    pub(super) fn open_local_models(&mut self, ctx: &egui::Context) {
        // As duas janelas ficam no meio da tela; só uma de cada vez.
        self.show_settings = false;
        self.show_other = false;
        if self.local_address.is_empty() {
            self.local_address = self
                .cfg
                .other_models
                .last()
                .map(|model| model.base_url.clone())
                .unwrap_or_else(|| openai::KNOWN_SERVERS[0].address.to_string());
        }
        self.local_notice = None;
        self.show_local = true;
        if self.local_probe.is_some() {
            // Já conhece um servidor: atualiza a lista dele.
            let address = self.local_address.clone();
            self.read_local_server(ctx, Some(address));
        } else {
            // Primeira vez: procura um servidor nos endereços conhecidos.
            self.read_local_server(ctx, None);
        }
    }

    /// Põe um modelo local em uso (`Some`), ou nenhum (`None`).
    pub(super) fn select_added(&mut self, id: Option<&str>) {
        self.cfg.active_other = id.map(String::from);
        let _ = self.cfg.save();
    }

    /// Põe um modelo da Z.ai em uso.
    pub(super) fn select_cloud(&mut self, model: &str) {
        self.cfg.active_other = None;
        self.cfg.model = model.to_string();
        let _ = self.cfg.save();
    }

    /// Lê os modelos do servidor de um endereço, em outra thread; o resultado
    /// chega por `local_rx`. Sem endereço, procura um servidor nos endereços
    /// conhecidos e guarda o primeiro que responder.
    fn read_local_server(&mut self, ctx: &egui::Context, address: Option<String>) {
        let key = self.local_key.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.local_rx = Some(rx);
        self.local_probing = true;
        self.local_error = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = match address {
                Some(address) => openai::probe(&address, &key)
                    .map(|probe| (openai::normalize_base_url(&address), probe)),
                None => openai::find_server().ok_or_else(|| {
                    "Não encontrei nenhum servidor de modelos aberto. Instale o Ollama em \
                     ollama.com/download, abra o programa e clique em Procurar de novo. Se usa \
                     outro servidor (LM Studio, llama.cpp), digite o endereço dele acima."
                        .to_string()
                }),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    /// Guarda um modelo local e salva. Se nenhum modelo local estava em uso, o
    /// novo passa a ser o modelo em uso. Devolve se ele ficou em uso.
    fn add_local_model(
        &mut self,
        base_url: &str,
        model: &str,
        label: &str,
        tools: ToolsMode,
    ) -> bool {
        let activate = self.cfg.other_model().is_none();
        let id = config::new_local_id();
        self.cfg.other_models.push(ExtraModel {
            id: id.clone(),
            label: if label.trim().is_empty() {
                openai::pretty_name(model)
            } else {
                label.trim().to_string()
            },
            base_url: openai::normalize_base_url(base_url),
            model: model.trim().to_string(),
            api_key: self.local_key.trim().to_string(),
            tools,
            context: crate::ollama::DEFAULT_CONTEXT,
            source: Source::Local,
        });
        if activate {
            self.cfg.active_other = Some(id);
        }
        let _ = self.cfg.save();
        activate
    }

    /// Tira um modelo adicionado da lista. Se era o que estava em uso, volta
    /// ao modelo da Z.ai.
    pub(super) fn remove_added_model(&mut self, id: &str) {
        self.cfg.other_models.retain(|model| model.id != id);
        if self.cfg.active_other.as_deref() == Some(id) {
            self.cfg.active_other = None;
        }
        let _ = self.cfg.save();
    }

    /// Baixa um modelo do Ollama em outra thread. O andamento fica no
    /// [`Download`] guardado em `local_downloads`.
    fn start_download(&mut self, ctx: &egui::Context, tag: &str) {
        if self
            .local_downloads
            .iter()
            .any(|download| download.tag == tag)
        {
            return;
        }
        let Some(origin) = self
            .local_probe
            .as_ref()
            .map(|(address, _)| openai::origin_of(address))
        else {
            return;
        };
        let shared = Arc::new(Mutex::new(PullState::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (state, flag) = (shared.clone(), cancel.clone());
        let tag = tag.to_string();
        let name = openai::pretty_name(&tag);
        let pulling = tag.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = openai::pull(&origin, &pulling, &flag, &mut |progress| {
                let mut repaint = false;
                if let Ok(mut state) = state.lock() {
                    repaint = state.percent != progress.percent || state.status != progress.status;
                    state.percent = progress.percent;
                    state.status = progress.status;
                }
                if repaint {
                    ctx.request_repaint();
                }
            });
            if let Ok(mut state) = state.lock() {
                state.result = Some(result);
            }
            ctx.request_repaint();
        });
        self.local_downloads.push(Download {
            tag,
            shared,
            cancel,
        });
        self.local_notice = Some(format!(
            "Baixando {name}. O andamento aparece na lista de modelos pequenos."
        ));
    }

    /// Recebe o resultado da leitura do servidor e confere os downloads que
    /// terminaram. Roda a cada quadro.
    pub(super) fn tick_local(&mut self, ctx: &egui::Context) {
        if let Some(rx) = self.local_rx.take() {
            match rx.try_recv() {
                Ok(Ok((address, probe))) => {
                    self.local_probing = false;
                    self.local_address = address.clone();
                    // Modo de teste (GLM_DESKTOP_ADICIONAR_LOCAIS=1): guarda todos os
                    // modelos achados, como se o usuário tivesse clicado em Adicionar em
                    // cada um. O maior fica em uso, porque é o mais capaz.
                    #[cfg(debug_assertions)]
                    if std::env::var_os("GLM_DESKTOP_ADICIONAR_LOCAIS").is_some()
                        && !TEST_ADDED.swap(true, Ordering::Relaxed)
                    {
                        let mut models = probe.models.clone();
                        models.sort_by(|a, b| {
                            b.parameters
                                .partial_cmp(&a.parameters)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        });
                        for model in &models {
                            self.add_local_model(
                                &address,
                                &model.id,
                                &openai::pretty_name(&model.id),
                                openai::recommended_tools(&model.id, model.tools, model.parameters),
                            );
                        }
                    }
                    self.local_probe = Some((address, probe));
                    self.local_error = None;
                    ctx.request_repaint();
                }
                Ok(Err(message)) => {
                    self.local_probing = false;
                    self.local_error = Some(message);
                    ctx.request_repaint();
                }
                Err(_) => self.local_rx = Some(rx),
            }
        }

        let finished: Vec<(String, Result<(), String>)> = self
            .local_downloads
            .iter()
            .filter_map(|download| {
                let state = download.shared.lock().ok()?;
                state
                    .result
                    .clone()
                    .map(|result| (download.tag.clone(), result))
            })
            .collect();
        if finished.is_empty() {
            return;
        }
        self.local_downloads
            .retain(|download| !finished.iter().any(|(tag, _)| *tag == download.tag));
        let Some((address, _)) = self.local_probe.clone() else {
            return;
        };
        for (tag, result) in finished {
            let name = openai::pretty_name(&tag);
            match result {
                Ok(()) => {
                    // Baixou: já guarda o modelo, para o usuário só precisar conversar.
                    let already = self
                        .cfg
                        .other_models
                        .iter()
                        .any(|model| model.base_url == address && model.model == tag);
                    let activated = !already
                        && self.add_local_model(
                            &address,
                            &tag,
                            &name,
                            openai::recommends_tools(&tag),
                        );
                    self.local_notice = Some(if activated {
                        format!("{name} baixado e pronto: já está em uso.")
                    } else {
                        format!("{name} baixado e adicionado a Modelos locais.")
                    });
                    // Relê o servidor, para o modelo novo aparecer entre os instalados.
                    self.read_local_server(ctx, Some(address.clone()));
                }
                Err(message) if message == openai::PULL_CANCELLED => {
                    self.local_notice = Some(format!("Download de {name} cancelado."))
                }
                Err(message) => {
                    self.local_error = Some(format!("O download de {name} falhou: {message}"))
                }
            }
        }
    }

    pub(super) fn local_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_local;
        // O que os botões pediram neste quadro. É feito depois de desenhar,
        // porque mexem em `self`.
        let mut probe_address = false;
        let mut add_from_server: Vec<(String, ToolsMode)> = Vec::new();
        let mut add_manual = false;
        let mut remove: Vec<String> = Vec::new();
        let mut toggled = false;
        let mut use_model: Vec<String> = Vec::new();
        let mut download: Vec<String> = Vec::new();
        let mut stop_download: Vec<String> = Vec::new();
        let mut renamed = false;

        let probed_address = self
            .local_probe
            .as_ref()
            .map(|(address, _)| address.clone());
        let is_ollama = self
            .local_probe
            .as_ref()
            .and_then(|(_, probe)| probe.server.as_ref())
            .is_some_and(|server| server.kind == openai::ServerKind::Ollama);

        egui::Window::new(theme::strong("Modelos locais", 16.0, theme::TEXT))
            .id(egui::Id::unique("janela-modelos-locais"))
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
                    "Rodam neste computador, por um servidor como o Ollama, o LM Studio ou o \
                     llama.cpp. Não usam o plano da Z.ai.",
                    13.5,
                    theme::MUTED,
                ));
                ui.add_space(10.0);

                // ---- Servidor ----
                ui.label(theme::strong("Servidor", 14.0, theme::TEXT));
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    for preset in &openai::KNOWN_SERVERS {
                        let selected = probed_address.as_deref() == Some(preset.address);
                        let text = theme::label(
                            preset.name,
                            13.0,
                            if selected { theme::TEXT } else { theme::TEXT_2 },
                        );
                        if theme::add_button(
                            ui,
                            theme::ButtonStyle::Secondary,
                            theme::secondary_button(text).min_size(vec2(0.0, 28.0)),
                            true,
                        )
                        .on_hover_text(format!("Procurar modelos em {}", preset.address))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                        {
                            self.local_address = preset.address.to_string();
                            probe_address = true;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let field_width = (ui.available_width() - 160.0).max(200.0);
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.local_address)
                            .id_salt("endereco-do-servidor-local")
                            .font(TextStyle::Body)
                            .desired_width(field_width),
                    );
                    if response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                        probe_address = true;
                    }
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Secondary,
                        theme::secondary_button(theme::label(
                            "Procurar modelos",
                            13.0,
                            theme::TEXT,
                        ))
                        .min_size(vec2(0.0, 30.0)),
                        !self.local_probing,
                    )
                    .on_hover_text("Lê a lista de modelos do servidor")
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                    {
                        probe_address = true;
                    }
                });

                // ---- Como está a leitura ----
                if self.local_probing {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(theme::label("Procurando modelos…", 13.5, theme::MUTED));
                    });
                } else if let Some(error) = &self.local_error {
                    ui.add(wrapped(error.clone(), 13.0, theme::ERROR));
                } else if let Some((_, probe)) = &self.local_probe {
                    let mut parts: Vec<String> = Vec::new();
                    if let Some(server) = &probe.server {
                        parts.push(server.kind.name().to_string());
                        if let Some(version) = &server.version {
                            parts.push(version.clone());
                        }
                    }
                    parts.push(match probe.models.len() {
                        0 => "nenhum modelo instalado".to_string(),
                        1 => "1 modelo instalado".to_string(),
                        n => format!("{n} modelos instalados"),
                    });
                    ui.label(theme::label(parts.join(" · "), 13.0, theme::MUTED));
                }
                if let Some(notice) = &self.local_notice {
                    ui.add(wrapped(notice.clone(), 13.0, theme::OK));
                }
                if self
                    .local_error
                    .as_deref()
                    .is_some_and(|error| error.contains("ollama.com"))
                {
                    ui.horizontal(|ui| {
                        ui.hyperlink_to(
                            "Abrir a página de download do Ollama",
                            "https://ollama.com/download",
                        )
                        .on_hover_text("Abre no navegador do computador");
                    });
                }

                // Altura da parte que rola, estimada pelo que ela tem, para a
                // janela crescer até o conteúdo. (Sozinha, a área de rolagem
                // ficaria do tamanho que a janela tinha no primeiro quadro.)
                let found = self
                    .local_probe
                    .as_ref()
                    .map_or(0, |(_, probe)| probe.models.len());
                let added = self.cfg.other_models.len();
                let mut needed = 40.0 + found.max(1) as f32 * 30.0 + 14.0 + 30.0;
                if self.local_manual {
                    needed += 62.0;
                }
                needed += 34.0 + added.max(1) as f32 * 32.0;
                if is_ollama {
                    needed += 74.0 + openai::SMALL_MODELS.len() as f32 * 28.0;
                }
                // A janela inteira tem de caber na tela: o que vem antes da lista ocupa
                // uns 430 pixels.
                let room = (ui.ctx().content_rect().height() - 430.0).max(130.0);
                let scroll_height = needed.min(room.max(90.0));
                // A lista ganha um espaço próprio, do tamanho estimado. (Sem
                // isso, a área de rolagem ficaria do tamanho que a janela tinha
                // no primeiro quadro e nunca cresceria.)
                let (area, _) = ui
                    .allocate_exact_size(vec2(ui.available_width(), scroll_height), Sense::hover());
                let mut list = ui.new_child(
                    UiBuilder::new()
                        .id_salt("lista-de-modelos-locais")
                        .max_rect(area)
                        .layout(Layout::top_down(Align::Min)),
                );

                let scroll = egui::ScrollArea::vertical()
                    .id_salt("modelos-locais")
                    .max_height(scroll_height);
                // Modo de teste: GLM_DESKTOP_ROLAR=<pixels> começa já rolado.
                #[cfg(debug_assertions)]
                let scroll = match std::env::var("GLM_DESKTOP_ROLAR")
                    .ok()
                    .and_then(|value| value.parse::<f32>().ok())
                {
                    Some(offset) => scroll.vertical_scroll_offset(offset),
                    None => scroll,
                };
                scroll.show(&mut list, |ui| {
                    // ---- No servidor ----
                    if let Some((_, probe)) = &self.local_probe {
                        ui.add_space(8.0);
                        ui.label(theme::strong("No servidor", 14.0, theme::TEXT));
                        ui.add_space(2.0);
                        if probe.models.is_empty() {
                            ui.add(wrapped(
                                "Nenhum modelo instalado ainda. Baixe um da lista de modelos \
                                     pequenos (abaixo, com o Ollama) ou pelo programa do servidor, \
                                     e clique em Procurar de novo.",
                                13.0,
                                theme::MUTED,
                            ));
                        }
                        for model in &probe.models {
                            let added = self.cfg.other_models.iter().any(|saved| {
                                saved.base_url == probed_address.as_deref().unwrap_or_default()
                                    && saved.model == model.id
                            });
                            ui.horizontal(|ui| {
                                ui.add_space(4.0);
                                ui.label(theme::label(model.id.clone(), 13.5, theme::TEXT));
                                if let Some(detail) = &model.detail {
                                    ui.label(theme::label(detail.clone(), 12.5, theme::MUTED));
                                }
                                if let Some(bytes) = model.bytes {
                                    ui.label(theme::label(
                                        openai::size_text(bytes),
                                        12.5,
                                        theme::FAINT,
                                    ));
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let progress = self
                                        .local_downloads
                                        .iter()
                                        .find(|download| download.tag == model.id)
                                        .and_then(|download| download.shared.lock().ok())
                                        .map(|state| (state.percent, state.status.clone()));
                                    if let Some((percent, status)) = progress {
                                        if download_controls(ui, percent, &status) {
                                            stop_download.push(model.id.clone());
                                        }
                                    } else if added {
                                        done_label(
                                            ui,
                                            "adicionado",
                                            "Este modelo já está na sua lista",
                                        );
                                    } else if row_button(ui, "Adicionar", true).clicked() {
                                        add_from_server.push((
                                            model.id.clone(),
                                            openai::recommended_tools(
                                                &model.id,
                                                model.tools,
                                                model.parameters,
                                            ),
                                        ));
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
                                    .on_hover_text("Para servidores que não listam os modelos");
                            // A seta vem depois do botão, para o fundo dele não
                            // tapá-la.
                            icons::chevron(
                                ui.painter(),
                                pos2(row_left + 5.0, row_top + 13.0),
                                theme::MUTED,
                                self.local_manual,
                            );
                            ui.label(theme::label(
                                "para servidores que não listam os modelos",
                                12.5,
                                theme::FAINT,
                            ));
                            response.clicked()
                        })
                        .inner;
                    if header {
                        self.local_manual = !self.local_manual;
                    }
                    if self.local_manual {
                        ui.horizontal(|ui| {
                            ui.add_space(18.0);
                            ui.label(theme::label("Nome", 13.0, theme::TEXT_2));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.local_name)
                                    .id_salt("nome-do-modelo-local")
                                    .hint_text("como vai aparecer aqui")
                                    .desired_width(150.0),
                            );
                            ui.label(theme::label("Modelo", 13.0, theme::TEXT_2));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.local_id)
                                    .id_salt("id-do-modelo-local")
                                    .hint_text("como o servidor o chama")
                                    .desired_width(180.0),
                            );
                            let ready = !self.local_id.trim().is_empty()
                                && !self.local_address.trim().is_empty();
                            if row_button(ui, "Adicionar", ready)
                                .on_disabled_hover_text("Digite o modelo e o endereço do servidor")
                                .clicked()
                            {
                                add_manual = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.add_space(18.0);
                            ui.label(theme::label("Chave", 13.0, theme::TEXT_2));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.local_key)
                                    .id_salt("chave-do-servidor-local")
                                    .password(true)
                                    .hint_text("opcional; a maioria dos servidores locais não pede")
                                    .desired_width(300.0),
                            );
                        });
                    }

                    // ---- Adicionados ----
                    ui.add_space(14.0);
                    ui.label(theme::strong("Adicionados", 14.0, theme::TEXT));
                    ui.add_space(2.0);
                    if self.cfg.other_models.is_empty() {
                        ui.add(wrapped(
                            "Nenhum ainda. Clique em Adicionar ao lado de um modelo do servidor, \
                                 ou baixe um da lista de modelos pequenos.",
                            13.0,
                            theme::MUTED,
                        ));
                    }
                    let active = self.cfg.active_other.clone();
                    for model in &mut self.cfg.other_models {
                        let id = model.id.clone();
                        let in_use = active.as_deref() == Some(id.as_str());
                        let where_ = format!(
                            "{} · {}",
                            model.model,
                            openai::server_label(&model.base_url)
                        );
                        let _ = ui.push_id(&id, |ui| {
                            ui.horizontal(|ui| {
                                ui.add_space(4.0);
                                // Ponto laranja para o modelo em uso, cinza para os outros.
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
                                renamed |= response.lost_focus();
                                ui.add_sized(
                                    [172.0, 22.0],
                                    egui::Label::new(theme::label(
                                        where_.clone(),
                                        12.5,
                                        theme::MUTED,
                                    ))
                                    .truncate(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if in_use {
                                        ui.label(theme::label("em uso", 13.0, theme::MUTED));
                                    } else if row_button(ui, "Usar", true)
                                        .on_hover_text("Torna este o modelo da conversa")
                                        .clicked()
                                    {
                                        use_model.push(id.clone());
                                    }
                                    // Quanto das ferramentas o modelo recebe.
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
                                        toggled = true;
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

                    // ---- Modelos pequenos para baixar (Ollama) ----
                    if is_ollama {
                        ui.add_space(14.0);
                        ui.label(theme::strong(
                            "Modelos pequenos para baixar",
                            14.0,
                            theme::TEXT,
                        ));
                        ui.add_space(2.0);
                        ui.add(wrapped(
                            "Baixam pela internet e ficam guardados na pasta do Ollama. Quando \
                                 terminam, já ficam adicionados acima.",
                            12.5,
                            theme::MUTED,
                        ));
                        ui.add_space(2.0);
                        let installed: Vec<String> = self
                            .local_probe
                            .as_ref()
                            .map(|(_, probe)| probe.models.iter().map(|m| m.id.clone()).collect())
                            .unwrap_or_default();
                        for small in &openai::SMALL_MODELS {
                            let progress = self
                                .local_downloads
                                .iter()
                                .find(|download| download.tag == small.tag)
                                .and_then(|download| download.shared.lock().ok())
                                .map(|state| (state.percent, state.status.clone()));
                            ui.horizontal(|ui| {
                                ui.add_space(4.0);
                                ui.label(theme::label(small.name, 13.5, theme::TEXT));
                                ui.label(theme::label(
                                    format!("{} MB", small.mb),
                                    12.5,
                                    theme::MUTED,
                                ));
                                ui.add(
                                    egui::Label::new(theme::label(small.note, 12.5, theme::FAINT))
                                        .truncate(),
                                )
                                .on_hover_text(small.note);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if let Some((percent, status)) = progress {
                                        if download_controls(ui, percent, &status) {
                                            stop_download.push(small.tag.to_string());
                                        }
                                    } else if installed.iter().any(|id| id == small.tag) {
                                        done_label(
                                            ui,
                                            "instalado",
                                            "Este modelo já está no servidor. Para usar, \
                                                 adicione-o em \"No servidor\".",
                                        );
                                    } else if row_button(ui, "Baixar", true)
                                        .on_hover_text(format!(
                                            "Baixa {} (cerca de {} MB)",
                                            small.tag, small.mb
                                        ))
                                        .clicked()
                                    {
                                        download.push(small.tag.to_string());
                                    }
                                });
                            });
                        }
                    }
                    ui.add_space(6.0);
                });
            });

        // ---- O que foi pedido ----
        if renamed {
            let _ = self.cfg.save();
        }
        let acted = probe_address
            || !add_from_server.is_empty()
            || add_manual
            || !remove.is_empty()
            || !use_model.is_empty()
            || !download.is_empty()
            || !stop_download.is_empty();
        // Cada ação substitui o aviso da anterior.
        if acted {
            self.local_notice = None;
        }
        if probe_address {
            let address = self.local_address.clone();
            self.read_local_server(ctx, Some(address));
        }
        for (model, tools) in add_from_server {
            let activated = self.add_local_model(
                &probed_address.clone().unwrap_or_default(),
                &model,
                &openai::pretty_name(&model),
                tools,
            );
            self.local_notice = Some(if activated {
                format!("{} adicionado e já em uso.", openai::pretty_name(&model))
            } else {
                format!(
                    "{} adicionado. Escolha em Modelo, na barra de status.",
                    openai::pretty_name(&model)
                )
            });
        }
        if add_manual {
            let (name, model, address) = (
                self.local_name.clone(),
                self.local_id.clone(),
                self.local_address.clone(),
            );
            let activated =
                self.add_local_model(&address, &model, &name, openai::recommends_tools(&model));
            self.local_name.clear();
            self.local_id.clear();
            self.local_notice = Some(if activated {
                "Modelo adicionado e já em uso.".to_string()
            } else {
                "Modelo adicionado. Escolha em Modelo, na barra de status.".to_string()
            });
        }
        for id in remove {
            self.remove_added_model(&id);
            self.local_notice = Some("Modelo removido.".to_string());
        }
        if toggled {
            let _ = self.cfg.save();
        }
        for id in use_model {
            self.select_added(Some(&id));
            self.local_notice = Some("Modelo em uso.".to_string());
        }
        for tag in download {
            self.start_download(ctx, &tag);
        }
        for tag in stop_download {
            if let Some(download) = self.local_downloads.iter().find(|d| d.tag == tag) {
                download.cancel.store(true, Ordering::Relaxed);
            }
        }

        self.show_local = open;
        if !open {
            self.local_notice = None;
            // Quem chegou aqui pelas configurações, por ainda não ter modelo,
            // volta para lá.
            if !config::is_ready(&self.cfg) && self.cfg.other_models.is_empty() {
                self.open_settings();
            }
        }
    }
}
