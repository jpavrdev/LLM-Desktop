//! Painel esquerdo, no estilo do Claude Desktop: criar e procurar, a lista de
//! conversas, a pasta de trabalho, as skills e o modelo em uso.

use super::{icons, theme, App};
use crate::store::ConversationMeta;
use egui::{pos2, vec2, Align, Align2, CursorIcon, Layout, Rect, Sense, Ui, UiBuilder};
use std::time::{Duration, Instant};

pub enum Action {
    New,
    Open(String),
    Delete(String),
    PickFolder,
    Settings,
}

/// Tempo durante o qual o segundo clique em "apagar" é aceito.
const CONFIRM_WINDOW: Duration = Duration::from_secs(4);

impl App {
    pub(super) fn sidebar(&mut self, ui: &mut Ui) -> Option<Action> {
        if self
            .confirm_delete
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > CONFIRM_WINDOW)
        {
            self.confirm_delete = None;
        }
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
                let armed_id = self.confirm_delete.as_ref().map(|(id, _)| id.clone());
                let mut row_action: Option<Action> = None;
                let mut arm: Option<String> = None;
                let mut disarm = false;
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
                            conversation_row(
                                ui,
                                meta,
                                current_id.as_deref() == Some(meta.id.as_str()),
                                armed_id.as_deref() == Some(meta.id.as_str()),
                                &mut row_action,
                                &mut arm,
                                &mut disarm,
                            );
                        }
                    });
                if let Some(armed) = arm {
                    self.confirm_delete = Some((armed, Instant::now()));
                } else if disarm {
                    self.confirm_delete = None;
                }
                if row_action.is_some() {
                    self.confirm_delete = None;
                    action = row_action;
                }

                // Pasta de trabalho
                ui.add_space(16.0);
                ui.add(egui::Label::new(theme::strong(
                    "Pasta de trabalho",
                    13.0,
                    theme::TEXT,
                )));
                ui.add_space(4.0);
                let (name, full) = match &self.cfg.workspace {
                    Some(path) => (folder_label(path), path.to_string_lossy().into_owned()),
                    None => ("Escolher pasta…".to_string(), String::new()),
                };
                if nav_row(ui, |p, c| icons::folder(p, c, theme::TEXT_2), &name, false)
                    .on_hover_text(if full.is_empty() {
                        "Pasta em que o assistente pode ler e criar arquivos"
                    } else {
                        &full
                    })
                    .clicked()
                {
                    action = Some(Action::PickFolder);
                }

                // Skills
                ui.add_space(10.0);
                ui.add(egui::Label::new(theme::strong("Skills", 13.0, theme::TEXT)));
                ui.add_space(4.0);
                let skills: Vec<String> = self.skills.iter().map(|s| s.name.clone()).collect();
                let names = if skills.is_empty() {
                    "Nenhuma".to_string()
                } else {
                    skills.join(", ")
                };
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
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

                // Rodapé: modelo em uso.
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let model = self.cfg.model.clone();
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
                });
            });

        action
    }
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

#[allow(clippy::too_many_arguments)]
fn conversation_row(
    ui: &mut Ui,
    meta: &ConversationMeta,
    selected: bool,
    armed: bool,
    action: &mut Option<Action>,
    arm: &mut Option<String>,
    disarm: &mut bool,
) {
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

    // O "…" aparece quando o mouse está por perto; o segundo clique confirma.
    let dots_center = pos2(rect.right() - 14.0, rect.center().y);
    let dots_rect = Rect::from_center_size(dots_center, vec2(24.0, 24.0));
    let dots_response = ui
        .interact(dots_rect, response.id.with("apagar"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if armed {
        ui.painter().text(
            pos2(dots_rect.left() - 4.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "Apagar?",
            egui::FontId::proportional(13.0),
            theme::ERROR,
        );
    }
    if selected || response.hovered() || armed {
        icons::dots(
            ui.painter(),
            dots_center,
            if armed || dots_response.hovered() {
                theme::ERROR
            } else {
                theme::MUTED
            },
        );
    }

    let title = meta.title.trim();
    let title = if title.is_empty() {
        "Conversa sem título"
    } else {
        title
    };
    let right = if armed {
        dots_rect.left() - 56.0
    } else {
        dots_rect.left() - 2.0
    };
    let mut label_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("titulo", response.id))
            .max_rect(Rect::from_min_max(
                pos2(rect.left() + 12.0, rect.top()),
                pos2(right.max(rect.left() + 20.0), rect.bottom()),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    label_ui.add(
        egui::Label::new(theme::label(
            title,
            14.0,
            if selected { theme::TEXT } else { theme::TEXT_2 },
        ))
        .truncate(),
    );

    if dots_response.clicked() {
        if armed {
            *action = Some(Action::Delete(meta.id.clone()));
        } else {
            *arm = Some(meta.id.clone());
        }
    } else if response.clicked() {
        if armed {
            *disarm = true;
        } else {
            *action = Some(Action::Open(meta.id.clone()));
        }
    }
}

fn folder_label(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}
