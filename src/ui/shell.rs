//! A área principal da janela, no estilo do Claude Desktop: barra do topo, a
//! conversa numa coluna centralizada e a caixa de mensagem arredondada.

use super::{chat_view, icons, sidebar, theme, App};
use crate::ui::chat_view::Pending;
use egui::scroll_area::ScrollBarVisibility;
use egui::{
    pos2, vec2, Align, Color32, CursorIcon, Key, Layout, Margin, Modifiers, Rect, Sense, Stroke,
    TextStyle, TextWrapMode, Ui, UiBuilder,
};

/// Largura máxima da coluna da conversa e da caixa de mensagem.
const COLUMN: f32 = 744.0;
const INPUT: f32 = 776.0;

impl App {
    pub fn draw(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Modo de teste: envia uma mensagem sozinho já na primeira tela.
        if let Some(text) = self.auto_submit.take() {
            if self.current.is_none() {
                self.new_conversation();
            }
            self.input = text;
            self.submit(&ctx);
        }
        #[cfg(windows)]
        self.set_window(frame);
        let action = self.sidebar(ui);
        self.top_bar(ui, &ctx);
        // O painel do navegador, quando aberto, fica à direita e abaixo da barra
        // do topo. O resto da interface é desenhado em volta dele.
        #[cfg(windows)]
        let browser_viewport = if self.browser_open {
            self.browser_pane(ui)
        } else {
            None
        };
        #[cfg(not(windows))]
        let browser_viewport: Option<Rect> = None;
        self.input_panel(ui, &ctx);
        self.chat_panel(ui);
        if let Some(action) = action {
            self.apply(action, &ctx);
        }
        if self.show_settings {
            self.settings_window(&ctx);
        }
        if self.show_local {
            self.local_window(&ctx);
        }
        if self.show_other {
            self.other_window(&ctx);
        }
        if self.show_usage && !self.show_settings {
            self.usage_window(&ctx);
        }
        if self.confirm_bypass {
            self.bypass_confirmation(&ctx);
        }
        // Por cima de tudo: a confirmação de apagar uma conversa.
        if self.confirm_delete.is_some() {
            self.delete_confirmation(&ctx);
        }
        // Por último, para já saber o retângulo que a interface deixou livre.
        #[cfg(windows)]
        self.place_browser(browser_viewport, ui.ctx().pixels_per_point());
        #[cfg(windows)]
        self.place_preview(browser_viewport, ui.ctx().pixels_per_point());
        let _ = browser_viewport;
    }

    fn apply(&mut self, action: sidebar::Action, _ctx: &egui::Context) {
        match action {
            sidebar::Action::New => self.new_conversation(),
            sidebar::Action::Open(id) => self.open_conversation(&id),
            sidebar::Action::TogglePin(id) => self.toggle_pin(&id),
            // Apagar só depois da janela de confirmação.
            sidebar::Action::AskDelete(id) => self.confirm_delete = Some(id),
            sidebar::Action::PickFolder => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Escolha a pasta de trabalho")
                    .pick_folder()
                {
                    self.cfg.workspace = Some(path);
                    let _ = self.cfg.save();
                }
            }
            sidebar::Action::Settings => self.open_settings(),
        }
    }

    /// Barra fina acima da conversa: título à esquerda, ações à direita.
    fn top_bar(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let title = self
            .current
            .as_ref()
            .map(|c| c.title.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "Nova conversa".to_string());

        let clicked = egui::Panel::top("topo")
            .exact_size(48.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(14, 0)),
            )
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let mut left = ui.new_child(
                    UiBuilder::new()
                        .id_salt("topo-esq")
                        .max_rect(Rect::from_min_max(
                            rect.min,
                            pos2(rect.right() - 140.0, rect.bottom()),
                        ))
                        .layout(Layout::left_to_right(Align::Center)),
                );
                left.add_space(8.0);
                left.add(egui::Label::new(theme::strong(title, 14.5, theme::TEXT)).truncate());

                let mut right = ui.new_child(
                    UiBuilder::new()
                        .id_salt("topo-dir")
                        .max_rect(rect)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                right.add_space(8.0);
                let (new_rect, new_response) =
                    right.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                if new_response.hovered() {
                    right.painter().rect_filled(new_rect, 8.0, theme::HOVER);
                }
                icons::plus(right.painter(), new_rect.center(), theme::TEXT_2);
                let new_response = new_response
                    .on_hover_text("Nova conversa")
                    .on_hover_cursor(CursorIcon::PointingHand);

                // Globo: abre e fecha o navegador embutido.
                right.add_space(4.0);
                let (globe_rect, globe_response) =
                    right.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                if self.browser_open || globe_response.hovered() {
                    right.painter().rect_filled(
                        globe_rect,
                        8.0,
                        if self.browser_open {
                            theme::ACTIVE
                        } else {
                            theme::HOVER
                        },
                    );
                }
                icons::globe(right.painter(), globe_rect.center(), theme::TEXT_2);
                // Com um artefato no painel, o globo não fecha: troca pelo navegador.
                let showing_artifact = self.artifact_open.is_some();
                let globe_response = globe_response
                    .on_hover_text(if showing_artifact {
                        "Voltar ao navegador"
                    } else if self.browser_open {
                        "Fechar o navegador"
                    } else {
                        "Abrir o navegador"
                    })
                    .on_hover_cursor(CursorIcon::PointingHand);

                right.add_space(4.0);
                let (set_rect, set_response) =
                    right.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                if set_response.hovered() {
                    right.painter().rect_filled(set_rect, 8.0, theme::HOVER);
                }
                icons::settings(right.painter(), set_rect.center(), theme::TEXT_2, theme::BG);
                let set_response = set_response
                    .on_hover_text("Configurações")
                    .on_hover_cursor(CursorIcon::PointingHand);

                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    Stroke::new(1.0, theme::BORDER),
                );
                ui.allocate_rect(rect, Sense::hover());
                (
                    new_response.clicked(),
                    globe_response.clicked(),
                    set_response.clicked(),
                )
            })
            .inner;

        if clicked.0 {
            self.new_conversation();
        }
        #[cfg(windows)]
        if clicked.1 {
            self.toggle_browser(ctx);
        }
        #[cfg(not(windows))]
        let _ = (clicked.1, ctx);
        if clicked.2 {
            self.open_settings();
        }
    }

    fn input_panel(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        // Enter envia e Shift+Enter quebra linha (por isso só Enter sem modificadores).
        // Só quando ninguém mais está digitando: com o foco na barra de endereço
        // do navegador, por exemplo, o Enter é dela.
        // Enquanto o assistente trabalha, o Enter só responde a uma pergunta; para
        // mandar a próxima mensagem é Ctrl+Enter, que a coloca na fila. Com o campo
        // vazio e uma ação pendente, Ctrl+Enter aprova a ação.
        let someone_typing = ui.ctx().memory(|memory| memory.focused().is_some());
        let answering = self
            .pending
            .iter()
            .any(|p| matches!(p, Pending::Question { .. }));
        let enter = (!self.busy || answering)
            && (self.message_focused || !someone_typing)
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let ctrl_enter = ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter));

        let mut send_clicked = false;
        let mut stop_clicked = false;
        let mut attach_clicked = false;
        let mut remove_attachment: Option<usize> = None;

        egui::Panel::bottom("entrada")
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(0, 8)),
            )
            .show(ui, |ui| {
                let top = ui.cursor().top();
                let area = ui.max_rect();
                let width = (area.width() - 24.0).min(INPUT);
                let left = area.left() + (area.width() - width) * 0.5;
                let mut col = ui.new_child(
                    UiBuilder::new()
                        .id_salt("caixa-de-mensagem")
                        .max_rect(Rect::from_min_size(pos2(left, top), vec2(width, 600.0)))
                        .layout(Layout::top_down(Align::Min)),
                );
                col.set_width(width);

                if let Some((attempt, of)) = self.retrying {
                    // A resposta não chegou e o assistente vai pedir de novo.
                    col.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.label(theme::label(
                            format!("A resposta travou. Pedindo de novo ({attempt} de {of})…"),
                            13.0,
                            theme::MUTED,
                        ));
                    });
                    col.add_space(6.0);
                } else if let Some((text, is_error)) = self.banner.clone() {
                    col.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.label(theme::label(
                            text,
                            13.0,
                            if is_error { theme::ERROR } else { theme::MUTED },
                        ));
                    });
                    col.add_space(6.0);
                }

                // Aviso de contexto: a conversa aberta está perto do limite do
                // modelo. Fica enquanto for assim.
                let mut start_new = false;
                if let Some(warning) = self.context_warning() {
                    let color = if warning.urgent() {
                        theme::ERROR
                    } else {
                        theme::ACCENT
                    };
                    let text = warning.text();
                    let tip = warning.explanation();
                    col.horizontal_wrapped(|ui| {
                        ui.add_space(14.0);
                        let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                        icons::warning(ui.painter(), rect.center(), color);
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(theme::label(text, 13.0, theme::TEXT_2))
                                .wrap_mode(TextWrapMode::Wrap),
                        )
                        .on_hover_text(tip);
                        if theme::text_button(ui, "Nova conversa", 13.0, theme::LINK)
                            .on_hover_text("Começa do zero. Esta fica salva na lista ao lado.")
                            .clicked()
                        {
                            start_new = true;
                        }
                    });
                    col.add_space(6.0);
                }
                if start_new {
                    self.new_conversation();
                }

                // Mensagens escritas enquanto o assistente trabalhava, na ordem em
                // que vão ser enviadas. Um clique remove da fila.
                if !self.queued.is_empty() {
                    let mut unqueue: Option<usize> = None;
                    col.horizontal_wrapped(|ui| {
                        ui.add_space(14.0);
                        for (position, queued) in self.queued.iter().enumerate() {
                            let text: String = queued.text.chars().take(60).collect();
                            let chip = egui::Button::new(theme::label(
                                format!("Enfileirado: {text}  ×"),
                                13.0,
                                theme::TEXT_2,
                            ))
                            .corner_radius(egui::CornerRadius::same(8))
                            .min_size(vec2(0.0, 26.0));
                            if theme::add_button(ui, theme::ButtonStyle::Secondary, chip, true)
                                .on_hover_text("Clique para tirar da fila")
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                unqueue = Some(position);
                            }
                        }
                    });
                    if let Some(position) = unqueue {
                        self.queued.remove(position);
                    }
                    col.add_space(6.0);
                }

                let asking = self
                    .pending
                    .iter()
                    .any(|p| matches!(p, Pending::Question { .. }));
                let has_text = !self.input.trim().is_empty();
                let can_send = if asking {
                    has_text
                } else {
                    has_text || !self.attachments.is_empty()
                };
                // A caixa cresce com a mensagem, até 8 linhas.
                let rows = self.input.lines().count().clamp(1, 8) as f32;

                // Miniatura dos anexos que são imagem, carregada uma só vez.
                let thumbs: Vec<Option<egui::TextureHandle>> = (0..self.attachments.len())
                    .map(|index| {
                        let path = self.attachments[index].clone();
                        self.thumbnail(ctx, &path)
                    })
                    .collect();

                egui::Frame::new()
                    .fill(theme::BG)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(22)
                    .inner_margin(Margin::symmetric(8, 6))
                    .shadow(theme::soft_shadow())
                    .show(&mut col, |ui| {
                        ui.set_width(width - 16.0);

                        if !self.attachments.is_empty() {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.add_space(4.0);
                                for (index, path) in self.attachments.iter().enumerate() {
                                    let name = path
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    let clicked = match &thumbs[index] {
                                        // Imagem: a miniatura com o nome por baixo.
                                        Some(thumb) => image_chip(ui, thumb, &name),
                                        None => {
                                            let chip = egui::Button::new(theme::label(
                                                format!("{name}  ×"),
                                                13.0,
                                                theme::TEXT_2,
                                            ))
                                            .stroke(Stroke::NONE)
                                            .corner_radius(egui::CornerRadius::same(8))
                                            .min_size(vec2(0.0, 26.0));
                                            theme::add_button(
                                                ui,
                                                theme::ButtonStyle::Secondary,
                                                chip,
                                                true,
                                            )
                                            .on_hover_text("Clique para remover")
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        }
                                    };
                                    if clicked {
                                        remove_attachment = Some(index);
                                    }
                                }
                            });
                        }

                        let hint = if asking {
                            "Digite sua resposta…"
                        } else if self.busy {
                            "Ctrl+Enter para enfileirar"
                        } else {
                            "Digite sua mensagem…"
                        };
                        // Largura do campo de texto: o que sobra da linha depois dos
                        // dois botões, dos espaços e das folgas entre itens. Sem isso o
                        // campo ocuparia a linha inteira e empurraria o "+" para fora.
                        let row_width = ui.available_width();
                        let edit_width = (row_width - 100.0).max(120.0);
                        ui.allocate_ui_with_layout(
                            vec2(row_width, 16.0 + rows * 24.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                let (rect, response) =
                                    ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                                let active = self.busy || can_send;
                                // O botão reage ao mouse: mais claro quando não pode
                                // enviar, mais escuro quando pode, e muda sob o ponteiro.
                                let fill = match (active, response.hovered()) {
                                    (true, false) => theme::TEXT,
                                    (true, true) => Color32::from_rgb(48, 48, 45),
                                    (false, false) => theme::SECONDARY,
                                    (false, true) => theme::BORDER,
                                };
                                let ink = if active { Color32::WHITE } else { theme::FAINT };
                                ui.painter().circle_filled(rect.center(), 16.0, fill);
                                if self.busy {
                                    icons::stop(ui.painter(), rect.center(), ink);
                                } else {
                                    icons::arrow_up(ui.painter(), rect.center(), ink);
                                }
                                let text = if self.busy {
                                    "Parar"
                                } else if can_send {
                                    "Enviar"
                                } else {
                                    "Escreva uma mensagem"
                                };
                                let response = response
                                    .on_hover_text(text)
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                if response.clicked() {
                                    if self.busy {
                                        stop_clicked = true;
                                    } else {
                                        send_clicked = true;
                                    }
                                }

                                ui.add_space(6.0);
                                let response = ui.add(
                                    egui::TextEdit::multiline(&mut self.input)
                                        .desired_rows(1)
                                        .desired_width(edit_width)
                                        .font(TextStyle::Body)
                                        .frame(egui::Frame::NONE)
                                        .margin(Margin::symmetric(4, 8))
                                        .hint_text(theme::label(hint, theme::BODY, theme::FAINT)),
                                );
                                if self.want_focus {
                                    response.request_focus();
                                    self.want_focus = false;
                                }
                                self.message_focused = response.has_focus();

                                ui.add_space(4.0);
                                let (rect, response) =
                                    ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                                ui.painter().circle_filled(
                                    rect.center(),
                                    16.0,
                                    if response.is_pointer_button_down_on() {
                                        theme::BORDER_DARK
                                    } else if response.hovered() {
                                        theme::BORDER
                                    } else {
                                        theme::SECONDARY
                                    },
                                );
                                icons::plus(ui.painter(), rect.center(), theme::TEXT_2);
                                if response
                                    .on_hover_text("Anexar arquivo")
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    attach_clicked = true;
                                }
                            },
                        );
                    });

                col.add_space(6.0);
                // Linha de rodapé: a dica fica à esquerda; à direita vêm o modelo,
                // o nível do raciocínio, o modo de permissão e o uso do plano.
                let foot = Rect::from_min_size(
                    pos2(col.max_rect().left(), col.cursor().top()),
                    vec2(width, 26.0),
                );
                self.status_bar(&mut col, foot);

                ui.allocate_rect(col.min_rect(), Sense::hover());
            });

        if let Some(index) = remove_attachment {
            let path = self.attachments.remove(index);
            self.thumbs.remove(&path);
            // Print colado que não foi enviado: o arquivo temporário sai.
            if crate::images::is_pasted(&path) {
                let _ = std::fs::remove_file(&path);
            }
        }
        if attach_clicked {
            let picked = rfd::FileDialog::new()
                .set_title("Escolha arquivos para anexar")
                .add_filter(
                    "Documentos e texto",
                    &["pdf", "docx", "pptx", "xlsx", "txt", "md", "csv", "json"],
                )
                .add_filter("Imagens", &["png", "jpg", "jpeg", "gif", "webp"])
                .add_filter("Todos os arquivos", &["*"])
                .pick_files();
            if let Some(paths) = picked {
                for path in paths {
                    self.attach_file(path);
                }
            }
        }
        if enter || send_clicked {
            self.submit(ctx);
        }
        if ctrl_enter {
            let approval = self
                .pending
                .iter()
                .find(|p| matches!(p, Pending::Approval { .. }))
                .map(|p| match p {
                    Pending::Approval { id, .. } => id.clone(),
                    _ => String::new(),
                });
            match approval {
                Some(id) if self.input.trim().is_empty() => {
                    self.engine.respond(&id, "allow");
                    self.pending.retain(
                        |p| !matches!(p, Pending::Approval { id: other, .. } if *other == id),
                    );
                }
                _ => self.submit(ctx),
            }
        }
        if stop_clicked {
            self.cancel_run();
            self.banner = Some(("Parando…".to_string(), false));
        }
    }

    fn chat_panel(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG))
            .show(ui, |ui| {
                if self.current.is_none() {
                    self.empty_state(ui);
                    return;
                }
                let items = self.conversation_items();
                let pending = self.pending.clone();
                let busy = self.busy;
                let waiting = busy
                    && !self.live.iter().any(|item| {
                        matches!(item, chat_view::Item::Assistant { text, .. } if !text.trim().is_empty())
                    })
                    && pending.is_empty();
                let elapsed = self
                    .turn_started
                    .map(|started| started.elapsed())
                    .unwrap_or_default();
                let jump = self.scroll_to_bottom;

                let mut actions = Vec::new();
                // O que o usuário pediu dentro da conversa (desfazer alterações).
                let mut undo = Vec::new();
                {
                    let mut view = chat_view::View {
                        diffs: &mut self.diffs,
                        blocked: &self.blocked_changes,
                        busy,
                    };
                    egui::ScrollArea::vertical()
                        .id_salt("conversa")
                        .auto_shrink([false; 2])
                        .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                        .show(ui, |ui| {
                            let area = ui.max_rect();
                            let width = (area.width() - 32.0).min(COLUMN);
                            let left = area.left() + (area.width() - width) * 0.5;
                            let mut col = ui.new_child(
                                UiBuilder::new()
                                    .id_salt("coluna")
                                    .max_rect(Rect::from_min_max(
                                        pos2(left, ui.cursor().top()),
                                        pos2(left + width, area.bottom()),
                                    ))
                                    .layout(Layout::top_down(Align::Min)),
                            );
                            col.add_space(20.0);
                            if items.is_empty() && self.live.is_empty() && pending.is_empty() {
                                ui_placeholder(&mut col);
                            }
                            undo = chat_view::render(&mut col, &items, &mut view);
                            if waiting {
                                chat_view::thinking_row(&mut col, elapsed);
                            }
                            actions = chat_view::render_pending(&mut col, &pending);
                            col.add_space(12.0);
                            ui.allocate_rect(col.min_rect(), Sense::hover());
                            if jump {
                                ui.scroll_to_cursor(Some(Align::Max));
                            }
                        });
                }

                // Enquanto mostra "Pensando", o cronômetro precisa ser redesenhado.
                if waiting {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(250));
                }

                for action in undo {
                    match action {
                        chat_view::Action::Undo(id) => self.undo_change(&id, false),
                        chat_view::Action::Restore(id) => self.undo_change(&id, true),
                        chat_view::Action::ShowArtifact(id) => self.show_artifact(&id),
                    }
                }
                for action in actions {
                    let (id, answer) = match action {
                        chat_view::PendingAction::Allow(id) => (id, "allow"),
                        chat_view::PendingAction::Always(id) => (id, "always"),
                        chat_view::PendingAction::Deny(id) => (id, "deny"),
                    };
                    self.engine.respond(&id, answer);
                    self.pending.retain(
                        |p| !matches!(p, Pending::Approval { id: other, .. } if *other == id),
                    );
                }
            });
        self.scroll_to_bottom = false;
    }

    /// Itens já salvos da conversa atual seguidos dos itens em andamento.
    fn conversation_items(&mut self) -> Vec<chat_view::Item> {
        let Some(current) = &self.current else {
            // Sem conversa aberta, não há cópias a ler.
            self.diffs.watch(None);
            return Vec::new();
        };
        // As cópias são as da conversa aberta: trocando de conversa, as
        // diferenças já calculadas não servem.
        let folder = self.changes_dir(&current.id);
        self.diffs.watch(folder);
        let mut items = chat_view::items_from_history(&current.messages);
        items.extend(self.live.iter().cloned());
        items
    }

    /// Tela inicial, sem conversa aberta.
    fn empty_state(&mut self, ui: &mut Ui) {
        let mut create = false;
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.30);
            ui.add(egui::Label::new(theme::strong(
                "Como posso ajudar?",
                28.0,
                theme::TEXT,
            )));
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(theme::label(
                    "Converse com o GLM, anexe documentos e trabalhe nos seus arquivos.",
                    15.0,
                    theme::MUTED,
                ))
                .wrap_mode(TextWrapMode::Wrap),
            );
            ui.add_space(22.0);
            create = theme::add_button(
                ui,
                theme::ButtonStyle::Primary,
                theme::primary_button(theme::label("Começar uma conversa", 14.5, Color32::WHITE))
                    .corner_radius(17.0)
                    .min_size(vec2(204.0, 38.0)),
                true,
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked();
            ui.add_space(18.0);
            ui.add(egui::Label::new(theme::label(
                "Ou escolha uma conversa no painel ao lado.",
                13.0,
                theme::FAINT,
            )));
        });
        if create {
            self.new_conversation();
        }
    }
}

/// Um anexo que é imagem: a miniatura com o nome por baixo, num bloco que
/// reage ao mouse e some da mensagem quando se clica. Tudo é pintado, sem
/// widget por cima, para o bloco inteiro responder ao ponteiro.
fn image_chip(ui: &mut Ui, thumb: &egui::TextureHandle, name: &str) -> bool {
    const WIDTH: f32 = 180.0;
    const HEIGHT: f32 = 96.0;
    const ROOM: f32 = HEIGHT - 30.0;
    let (rect, response) = ui.allocate_exact_size(vec2(WIDTH, HEIGHT), Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        theme::BORDER_DARK
    } else if response.hovered() {
        theme::HOVER
    } else {
        theme::SECONDARY
    };
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(8), fill);
    // A miniatura no tamanho que cabe, sem perder a proporção.
    let size = thumb.size();
    let scale = ((WIDTH - 12.0) / size[0] as f32).min(ROOM / size[1] as f32);
    let shown = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + 6.0 + ROOM * 0.5),
        vec2(size[0] as f32 * scale, size[1] as f32 * scale),
    );
    ui.painter().image(
        thumb.id(),
        shown,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    // O nome em baixo, cortado pelas bordas do bloco.
    let text = format!("{name}  ×");
    let color = if response.hovered() {
        theme::TEXT
    } else {
        theme::TEXT_2
    };
    ui.painter().with_clip_rect(rect.shrink(4.0)).text(
        pos2(rect.left() + 8.0, rect.bottom() - 13.0),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(12.5),
        color,
    );
    response
        .on_hover_text("Clique para remover")
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// Conversa aberta e ainda vazia.
fn ui_placeholder(ui: &mut Ui) {
    ui.add_space(ui.available_height().min(120.0) * 0.2);
    ui.add(egui::Label::new(theme::strong(
        "Como posso ajudar?",
        24.0,
        theme::TEXT,
    )));
    ui.add_space(8.0);
    ui.add(
        egui::Label::new(theme::label(
            "Escreva abaixo para começar. Arraste arquivos para a janela, ou peça para o \
             assistente trabalhar nos arquivos do computador.",
            15.0,
            theme::MUTED,
        ))
        .wrap_mode(TextWrapMode::Wrap),
    );
}
