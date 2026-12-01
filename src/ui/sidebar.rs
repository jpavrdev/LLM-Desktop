//! Painel esquerdo, no estilo do Claude Desktop: criar e procurar, a lista de
//! conversas, a pasta de trabalho, as skills e o modelo em uso.

use super::{icons, theme, App};
use crate::store::ConversationMeta;
use egui::{
    pos2, vec2, Align, Align2, Color32, CursorIcon, Key, Layout, Rect, Sense, Stroke, TextWrapMode,
    Ui, UiBuilder,
};

#[derive(Debug)]
pub enum Action {
    New,
    Open(String),
    /// Fixa a conversa no topo da lista, ou desfaz isso.
    TogglePin(String),
    /// Pede a confirmação antes de apagar.
    AskDelete(String),
    PickFolder,
    Settings,
}

impl App {
    pub(super) fn sidebar(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut action: Option<Action> = None;

        egui::Panel::left("painel")
            .resizable(true)
            .default_size(276.0)
            .size_range(228.0..=400.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::SIDEBAR)
                    .inner_margin(egui::Margin::symmetric(10, 10)),
            )
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                // Cabeçalho: marca e botão de configurações.
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                ui.painter().circle_filled(
                    pos2(rect.left() + 11.0, rect.center().y),
                    6.0,
                    theme::ACCENT,
                );
                let mut title = ui.new_child(
                    UiBuilder::new()
                        .id_salt("titulo")
                        .max_rect(Rect::from_min_max(
                            pos2(rect.left() + 25.0, rect.top()),
                            pos2(rect.right() - 34.0, rect.bottom()),
                        ))
                        .layout(Layout::left_to_right(Align::Center)),
                );
                title.add(egui::Label::new(theme::strong(
                    "GLM Desktop",
                    14.5,
                    theme::TEXT,
                )));
                if icon_button(
                    ui,
                    pos2(rect.right() - 14.0, rect.center().y),
                    "configuracoes",
                    |p, c| icons::settings(p, c, theme::TEXT_2, theme::SIDEBAR),
                )
                .on_hover_text("Configurações")
                .clicked()
                {
                    action = Some(Action::Settings);
                }

                ui.add_space(10.0);
                if nav_row(ui, |p, c| icons::plus(p, c, theme::TEXT_2), "Criar", false)
                    .on_hover_text("Nova conversa")
                    .clicked()
                {
                    action = Some(Action::New);
                }
                if nav_row(
                    ui,
                    |p, c| icons::search(p, c, theme::TEXT_2),
                    "Procurar",
                    self.search_open,
                )
                .clicked()
                {
                    self.search_open = !self.search_open;
                    if !self.search_open {
                        self.search.clear();
                    }
                }

                if self.search_open {
                    ui.add_space(2.0);
                    let frame = egui::Frame::new()
                        .fill(theme::BG)
                        .stroke(egui::Stroke::new(1.0, theme::BORDER))
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(10, 5));
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text(theme::label("Buscar conversa…", 14.0, theme::FAINT))
                            .desired_width(f32::INFINITY)
                            .frame(frame),
                    );
                    if response.lost_focus() && self.search.trim().is_empty() {
                        self.search_open = false;
                    }
                }

                // Conversas
                ui.add_space(16.0);
                ui.add(egui::Label::new(theme::strong(
                    "Conversas",
                    13.0,
                    theme::TEXT,
                )));
                ui.add_space(4.0);
                let needle = self.search.trim().to_lowercase();
                let visible: Vec<ConversationMeta> = self
                    .conversations
                    .iter()
                    .filter(|meta| needle.is_empty() || meta.title.to_lowercase().contains(&needle))
                    .cloned()
                    .collect();
                let current_id = self.current.as_ref().map(|c| c.id.clone());
                let mut row_action: Option<Action> = None;
                let (_, below_action) = list_and_block_below(
                    ui,
                    // De baixo para cima: rodapé, skills e pasta de trabalho.
                    |ui| {
                        let mut action: Option<Action> = None;

                        // Rodapé: modelo em uso (o da Z.ai ou um local).
                        let model = self.cfg.active_label();
                        if theme::add_button(
                            ui,
                            theme::ButtonStyle::Secondary,
                            egui::Button::new(theme::label(model, 13.5, theme::TEXT_2))
                                .corner_radius(egui::CornerRadius::same(10))
                                .min_size(vec2(ui.available_width(), 32.0)),
                            true,
                        )
                        .on_hover_text("Modelo e configurações")
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                        {
                            action = Some(Action::Settings);
                        }

                        // Skills
                        ui.add_space(10.0);
                        let skills: Vec<String> =
                            self.skills.iter().map(|s| s.name.clone()).collect();
                        let names = if skills.is_empty() {
                            "Nenhuma".to_string()
                        } else {
                            skills.join(", ")
                        };
                        let (rect, response) = ui.allocate_exact_size(
                            vec2(ui.available_width(), 30.0),
                            Sense::hover(),
                        );
                        icons::list(
                            ui.painter(),
                            pos2(rect.left() + 15.0, rect.center().y),
                            theme::TEXT_2,
                        );
                        ui.painter().text(
                            pos2(rect.left() + 32.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            if skills.is_empty() {
                                "Nenhuma skill".to_string()
                            } else {
                                format!("{} skills", skills.len())
                            },
                            egui::FontId::proportional(14.0),
                            theme::TEXT_2,
                        );
                        response.on_hover_text(format!(
                            "Cada skill é uma pasta com um SKILL.md dentro de `{}`.\nCarregadas: {names}",
                            self.app_dir.join("skills").display()
                        ));
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(theme::strong("Skills", 13.0, theme::TEXT)));

                        // Pasta de trabalho
                        ui.add_space(10.0);
                        let (name, tip) = match &self.cfg.workspace {
                            Some(path) => (
                                folder_label(path),
                                format!(
                                    "{}\nO assistente grava aqui sem pedir. Ele lê qualquer pasta do \
                                     computador; para gravar fora desta, pede confirmação.",
                                    path.to_string_lossy()
                                ),
                            ),
                            None => (
                                "Pasta do usuário".to_string(),
                                format!(
                                    "Nenhuma pasta escolhida: vale a sua pasta de usuário ({}). O \
                                     assistente grava ali sem pedir e lê qualquer pasta do \
                                     computador. Clique para escolher outra.",
                                    crate::tools::display(&crate::tools::default_workspace())
                                ),
                            ),
                        };
                        if nav_row(
                            ui,
                            |p, c| icons::folder(p, c, theme::TEXT_2),
                            &name,
                            false,
                        )
                        .on_hover_text(tip)
                        .clicked()
                        {
                            action = Some(Action::PickFolder);
                        }
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(theme::strong(
                            "Pasta de trabalho",
                            13.0,
                            theme::TEXT,
                        )));
                        // Um respiro entre a lista de conversas e este bloco.
                        ui.add_space(8.0);

                        action
                    },
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("lista-conversas")
                            .auto_shrink([false; 2])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if visible.is_empty() {
                                    let text = if needle.is_empty() {
                                        "Nenhuma conversa ainda."
                                    } else {
                                        "Nenhuma conversa encontrada."
                                    };
                                    ui.add(egui::Label::new(theme::label(text, 13.0, theme::MUTED)));
                                }
                                for meta in &visible {
                                    let _ = conversation_row(
                                        ui,
                                        meta,
                                        current_id.as_deref() == Some(meta.id.as_str()),
                                        &mut row_action,
                                    );
                                }
                            });
                    },
                );
                // O que a lista pediu tem prioridade; senão vale o que veio
                // dos botões de cima.
                if row_action.is_some() {
                    action = row_action;
                } else if below_action.is_some() {
                    action = below_action;
                }
            });

        action
    }
}

/// Reparte o que sobra de um painel entre uma lista rolável (`list`) e um bloco
/// fixo embaixo dela (`block`). O bloco entra primeiro, de baixo para cima,
/// para a lista saber quanto pode ocupar: do jeito contrário, a lista toma a
/// altura toda e o bloco fica fora da janela.
fn list_and_block_below<L, B>(
    ui: &mut Ui,
    block: impl FnOnce(&mut Ui) -> B,
    list: impl FnOnce(&mut Ui) -> L,
) -> (L, B) {
    let rest = ui.available_rect_before_wrap();
    let mut below = ui.new_child(
        UiBuilder::new()
            .id_salt("bloco-de-baixo")
            .max_rect(rest)
            .layout(Layout::bottom_up(Align::Min)),
    );
    let block = block(&mut below);
    let gap = ui.spacing().item_spacing.y;
    // Janela baixa demais para tudo: a lista some antes do bloco.
    let top = (below.min_rect().top() - gap).max(rest.top());
    let mut above = ui.new_child(
        UiBuilder::new()
            .id_salt("lista")
            .max_rect(Rect::from_min_max(rest.min, pos2(rest.right(), top)))
            .layout(Layout::top_down(Align::Min)),
    );
    (list(&mut above), block)
}

/// Botão redondo sem texto, só com um ícone, centrado em `center`. `salt`
/// distingue botões que estão na mesma área.
fn icon_button(
    ui: &mut Ui,
    center: egui::Pos2,
    salt: &'static str,
    icon: impl Fn(&egui::Painter, egui::Pos2),
) -> egui::Response {
    let rect = Rect::from_center_size(center, vec2(28.0, 28.0));
    let response = ui.interact(rect, ui.scope_id().with(salt), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 7.0, theme::HOVER);
    }
    icon(ui.painter(), center);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Linha de menu com ícone e texto, como "Criar" e "Procurar".
fn nav_row(
    ui: &mut Ui,
    icon: impl Fn(&egui::Painter, egui::Pos2),
    text: &str,
    active: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    if active || response.hovered() {
        ui.painter()
            .rect_filled(rect, 8.0, if active { theme::ACTIVE } else { theme::HOVER });
    }
    icon(ui.painter(), pos2(rect.left() + 15.0, rect.center().y));
    ui.painter().text(
        pos2(rect.left() + 32.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(14.0),
        theme::TEXT,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Uma conversa da lista. O "…" abre um menu com Fixar e Apagar; apagar pede
/// confirmação antes (ver [`App::delete_confirmation`]). Devolve, quando o
/// menu está aberto no quadro, as respostas das duas opções dele.
fn conversation_row(
    ui: &mut Ui,
    meta: &ConversationMeta,
    selected: bool,
    action: &mut Option<Action>,
) -> Option<(egui::Response, egui::Response)> {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            8.0,
            if selected {
                theme::ACTIVE
            } else {
                theme::HOVER
            },
        );
    }

    // O "…" aparece quando o mouse está por perto, e fica aceso com o menu
    // dele aberto.
    let dots_center = pos2(rect.right() - 14.0, rect.center().y);
    let dots_rect = Rect::from_center_size(dots_center, vec2(24.0, 24.0));
    let dots_response = ui
        .interact(dots_rect, response.id.with("menu"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let menu = egui::Popup::menu(&dots_response).width(172.0);
    // Modo de teste (GLM_DESKTOP_PREVIA=conversas): o menu da linha marcada
    // fica aberto, para dar para conferir o visual.
    let menu = if forced_open(&meta.id) {
        menu.open(true)
    } else {
        menu
    };
    let menu_open = menu.is_open();
    if menu_open {
        ui.painter().rect_filled(dots_rect, 6.0, theme::BORDER);
    }
    if selected || response.hovered() || menu_open {
        icons::dots(
            ui.painter(),
            dots_center,
            if menu_open || dots_response.hovered() {
                theme::TEXT
            } else {
                theme::MUTED
            },
        );
    }
    // Conversa fixada: um alfinete antes do "…".
    let pin_width = if meta.pinned {
        icons::pin(
            ui.painter(),
            pos2(dots_rect.left() - 11.0, rect.center().y),
            theme::MUTED,
        );
        18.0
    } else {
        0.0
    };

    let title = meta.title.trim();
    let title = if title.is_empty() {
        "Conversa sem título"
    } else {
        title
    };
    let right = (dots_rect.left() - 2.0 - pin_width).max(rect.left() + 20.0);
    let mut label_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("titulo", response.id))
            .max_rect(Rect::from_min_max(
                pos2(rect.left() + 12.0, rect.top()),
                pos2(right, rect.bottom()),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    // O título não é um rótulo selecionável: um rótulo assim fica com o ponteiro
    // e com o clique, e a linha deixaria de acender e de abrir a conversa.
    label_ui.add(
        egui::Label::new(theme::label(
            title,
            14.0,
            if selected { theme::TEXT } else { theme::TEXT_2 },
        ))
        .selectable(false)
        .truncate(),
    );

    let id = meta.id.clone();
    let pinned = meta.pinned;
    let entries = menu.show(|ui| {
        // Os atalhos valem só quando ninguém está digitando.
        let shortcut = |ui: &mut Ui, key: Key| {
            ui.ctx().memory(|memory| memory.focused().is_none())
                && ui.input(|input| input.key_pressed(key))
        };
        let fix = theme::menu_entry(
            ui,
            if pinned { "Desafixar" } else { "Fixar" },
            theme::TEXT,
            "P",
        );
        let remove = theme::menu_entry(ui, "Apagar", theme::ERROR, "D");
        if fix.clicked() || shortcut(ui, Key::P) {
            *action = Some(Action::TogglePin(id.clone()));
            ui.close();
        }
        if remove.clicked() || shortcut(ui, Key::D) {
            *action = Some(Action::AskDelete(id.clone()));
            ui.close();
        }
        (fix, remove)
    });
    let entries = entries.map(|shown| shown.inner);

    if response.clicked() {
        *action = Some(Action::Open(meta.id.clone()));
    }
    entries
}

/// Se o menu desta linha fica aberto sozinho (só existe no modo de teste).
#[cfg(debug_assertions)]
fn forced_open(id: &str) -> bool {
    id == "previa-menu" && std::env::var("GLM_DESKTOP_PREVIA").as_deref() == Ok("conversas")
}

#[cfg(not(debug_assertions))]
fn forced_open(_id: &str) -> bool {
    false
}

fn folder_label(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

impl App {
    /// Pergunta antes de apagar uma conversa. Enquanto está aberta, bloqueia o
    /// resto da janela.
    pub(super) fn delete_confirmation(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_delete.clone() else {
            return;
        };
        let title = self
            .conversations
            .iter()
            .find(|meta| meta.id == id)
            .map(|meta| meta.title.trim().to_string())
            .or_else(|| {
                self.current
                    .as_ref()
                    .filter(|current| current.id == id)
                    .map(|current| current.title.trim().to_string())
            })
            .unwrap_or_default();
        let title = if title.is_empty() {
            "Conversa sem título".to_string()
        } else {
            title
        };

        let mut answer: Option<bool> = None;
        let modal = egui::Modal::new(egui::Id::unique("excluir-conversa"))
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
                ui.set_width(430.0);
                ui.label(theme::strong("Excluir conversa?", 15.5, theme::TEXT));
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(theme::label(
                        format!("“{title}” será removida deste computador."),
                        14.5,
                        theme::TEXT_2,
                    ))
                    .wrap_mode(TextWrapMode::Wrap),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(theme::label(
                        "Apagar aqui não apaga o que já foi enviado ao modelo: isso segue a \
                         política de uso de dados do provedor.",
                        13.0,
                        theme::MUTED,
                    ))
                    .wrap_mode(TextWrapMode::Wrap),
                );
                ui.add_space(16.0);
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if theme::add_button(
                        ui,
                        theme::ButtonStyle::Danger,
                        theme::danger_button(theme::label("Apagar", 14.0, Color32::WHITE)),
                        true,
                    )
                    .on_hover_text("Apaga a conversa deste computador")
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                    {
                        answer = Some(true);
                    }
                    ui.add_space(4.0);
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
        // Clicar fora ou apertar Esc equivale a cancelar.
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        match answer {
            Some(true) => {
                self.confirm_delete = None;
                self.delete_conversation(&id);
            }
            Some(false) => self.confirm_delete = None,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_ui;

    /// Desenha a linha e devolve o retângulo dela, a ação pedida e, quando o
    /// menu da linha está aberto naquele quadro, as duas opções dele.
    fn row(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        pinned: bool,
    ) -> (
        Rect,
        Option<Action>,
        Option<(egui::Response, egui::Response)>,
    ) {
        let meta = ConversationMeta {
            id: "c1".to_string(),
            title: "Abra o youtube".to_string(),
            updated_at: 0,
            pinned,
        };
        let mut action = None;
        let (rect, menu) = test_ui::pass(ctx, events, |ui| {
            let menu = conversation_row(ui, &meta, false, &mut action);
            (ui.min_rect(), menu)
        });
        (rect, action, menu)
    }

    #[test]
    fn clicking_the_title_opens_the_conversation() {
        let ctx = egui::Context::default();
        let (rect, action, _) = row(&ctx, Vec::new(), false);
        assert!(action.is_none());
        // Sobre as letras do título. Com um rótulo selecionável ali, o clique
        // era do rótulo e a conversa não abria.
        let on_title = pos2(rect.left() + 30.0, rect.center().y);
        let (_, action, _) = row(&ctx, test_ui::move_to(on_title), false);
        assert!(action.is_none(), "só mover o ponteiro não abre: {action:?}");
        let (_, action, _) = row(&ctx, test_ui::press(on_title), false);
        assert!(action.is_none(), "pressionar ainda não abre: {action:?}");
        let (_, action, _) = row(&ctx, test_ui::release(on_title), false);
        assert!(
            matches!(action, Some(Action::Open(ref id)) if id == "c1"),
            "clicar no título abre a conversa: {action:?}"
        );
    }

    #[test]
    fn the_dots_button_opens_a_menu_instead_of_the_conversation() {
        let ctx = egui::Context::default();
        let (rect, action, menu) = row(&ctx, Vec::new(), false);
        assert!(action.is_none());
        assert!(menu.is_none(), "o menu começa fechado");
        let on_dots = pos2(rect.right() - 14.0, rect.center().y);
        let (_, action, _) = row(&ctx, test_ui::tap(on_dots), false);
        assert!(action.is_none(), "o '…' não abre a conversa: {action:?}");
        // O menu aparece no quadro seguinte...
        let (_, action, menu) = row(&ctx, Vec::new(), false);
        assert!(action.is_none());
        let (_, remove) = menu.expect("o menu abre");
        // ...e "Apagar" só pede a confirmação; quem apaga é a janela dela.
        let (_, action, _) = row(&ctx, test_ui::tap(remove.rect.center()), false);
        assert!(
            matches!(action, Some(Action::AskDelete(ref id)) if id == "c1"),
            "Ao escolher Apagar: {action:?}"
        );
        let (_, _, menu) = row(&ctx, Vec::new(), false);
        assert!(menu.is_none(), "o menu fecha depois da escolha");
    }

    #[test]
    fn the_menu_pins() {
        let ctx = egui::Context::default();
        let (rect, _, _) = row(&ctx, Vec::new(), true);
        let on_dots = pos2(rect.right() - 14.0, rect.center().y);
        let _ = row(&ctx, test_ui::tap(on_dots), true);
        let (_, _, menu) = row(&ctx, Vec::new(), true);
        let (fix, _) = menu.expect("o menu abre");
        let (_, action, _) = row(&ctx, test_ui::tap(fix.rect.center()), true);
        assert!(
            matches!(action, Some(Action::TogglePin(ref id)) if id == "c1"),
            "Ao escolher Desafixar: {action:?}"
        );
    }

    /// Desenha um painel com uma lista de `rows` linhas e um bloco embaixo
    /// (um rótulo e um botão), e devolve o retângulo da lista, o espaço que
    /// havia para os dois, o do bloco e o botão.
    fn panel(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        rows: usize,
    ) -> (Rect, Rect, Rect, egui::Response) {
        let screen = vec2(276.0, 600.0);
        test_ui::pass_sized(ctx, screen, events, |ui| {
            ui.add_space(120.0);
            let rest = ui.available_rect_before_wrap();
            let (list, (block, button)) = list_and_block_below(
                ui,
                |ui| {
                    let button = ui.add(
                        egui::Button::new("rodapé").min_size(vec2(ui.available_width(), 32.0)),
                    );
                    ui.add_space(4.0);
                    ui.add(egui::Label::new("Pasta de trabalho"));
                    (ui.min_rect(), button)
                },
                |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false; 2])
                        .show(ui, |ui| {
                            for index in 0..rows {
                                ui.label(format!("linha {index}"));
                            }
                        })
                        .inner_rect
                },
            );
            (list, rest, block, button)
        })
    }

    /// A lista de conversas não pode tomar a altura toda: a pasta de trabalho,
    /// as skills e o rodapé ficavam fora da janela, sem dar para ver nem
    /// clicar.
    #[test]
    fn the_list_leaves_room_for_the_block_below() {
        let ctx = egui::Context::default();
        let mut first: Option<(Rect, Rect)> = None;
        for rows in [0, 3, 60] {
            let (list, rest, block, _) = panel(&ctx, Vec::new(), rows);
            assert!(list.height() > 100.0, "{rows} linhas: lista {list:?}");
            // O bloco fica embaixo, dentro do painel.
            assert!(
                block.bottom() <= rest.bottom() && block.top() > list.bottom(),
                "{rows} linhas: bloco {block:?}, lista {list:?}, espaço {rest:?}"
            );
            // A lista começa no topo do espaço e termina logo acima do bloco...
            assert_eq!(list.top(), rest.top(), "{rows} linhas: {list:?}");
            let gap = block.top() - list.bottom();
            assert!(gap > 0.0 && gap < 12.0, "{rows} linhas: {list:?} {block:?}");
            // ...com a mesma altura para poucas ou muitas conversas.
            if let Some((other_list, other_block)) = first {
                assert_eq!((list, block), (other_list, other_block), "{rows} linhas");
            }
            first = Some((list, block));
        }

        let (_, _, block, button) = panel(&ctx, Vec::new(), 60);
        let on_button = button.rect.center();
        let (list, _, block2, button) = panel(&ctx, test_ui::move_to(on_button), 60);
        assert_eq!(block, block2);
        assert!(button.hovered(), "o botão do bloco recebe o ponteiro");
        // A lista termina antes do bloco, então o clique do bloco é do bloco.
        assert!(list.bottom() < block.top(), "{list:?} {block:?}");
        let (_, _, _, button) = panel(&ctx, test_ui::tap(on_button), 60);
        assert!(button.clicked(), "o botão do bloco recebe o clique");
    }
}
