//! Indicador de uso do plano, no canto inferior direito, e o cartão que abre ao
//! clicar nele: limites em vigor e consumo de tokens.

use super::{theme, usage, App};
use egui::{pos2, vec2, Align2, CursorIcon, Layout, Sense, Stroke, Ui};
use usage::{Consumption, QuotaLimit, UsageReport};

impl App {
    pub(super) fn usage_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_usage;
        let mut retry = false;
        let fetching = self
            .usage_in_flight
            .load(std::sync::atomic::Ordering::Relaxed);

        egui::Window::new(theme::strong("Limites de uso do plano", 15.0, theme::TEXT))
            .id(egui::Id::unique("janela-uso"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::RIGHT_BOTTOM, [-16.0, -84.0])
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(egui::CornerRadius::same(16))
                    .inner_margin(18)
                    .shadow(theme::soft_shadow()),
            )
            .show(ctx, |ui| {
                ui.set_width(392.0);
                match (&self.usage, &self.usage_error) {
                    (None, Some(error)) => {
                        ui.label(theme::label(
                            "Não consegui ler o uso do plano.",
                            14.0,
                            theme::ERROR,
                        ));
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(theme::label(error.clone(), 13.0, theme::MUTED))
                                .wrap_mode(egui::TextWrapMode::Wrap),
                        );
                        ui.add_space(10.0);
                        retry = theme::add_button(
                            ui,
                            theme::ButtonStyle::Secondary,
                            theme::secondary_button(theme::label(
                                "Tentar de novo",
                                13.5,
                                theme::TEXT,
                            )),
                            true,
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked();
                    }
                    (None, None) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(theme::label("Lendo o uso do plano…", 14.0, theme::MUTED));
                        });
                    }
                    (Some(report), error) => {
                        let plan = match report.plan.as_str() {
                            "lite" => "Lite",
                            "pro" => "Pro",
                            "max" => "Max",
                            "" => "",
                            other => other,
                        };
                        ui.horizontal(|ui| {
                            ui.label(theme::label(
                                format!("Plano {plan} · créditos da Z.ai"),
                                13.0,
                                theme::MUTED,
                            ));
                            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                                if fetching {
                                    ui.spinner();
                                } else if ui
                                    .add(
                                        egui::Button::new(theme::label(
                                            "Atualizar",
                                            13.0,
                                            theme::LINK,
                                        ))
                                        .frame(false),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    retry = true;
                                }
                            });
                        });
                        ui.add_space(12.0);
                        for limit in [&report.window, &report.weekly].into_iter().flatten() {
                            limit_row(ui, limit);
                            ui.add_space(10.0);
                        }

                        ui.painter().hline(
                            ui.max_rect().x_range(),
                            ui.cursor().center().y,
                            Stroke::new(1.0, theme::BORDER),
                        );
                        ui.add_space(12.0);
                        ui.label(theme::strong("Consumo de tokens", 13.5, theme::TEXT));
                        ui.add_space(6.0);
                        consumption_row(ui, "Hoje", report.today.as_ref());
                        consumption_row(ui, "Últimos 7 dias", report.week.as_ref());
                        if let Some(week) = &report.week {
                            for (model, tokens) in &week.by_model {
                                ui.horizontal(|ui| {
                                    ui.add_space(132.0);
                                    ui.label(theme::label(model.clone(), 12.5, theme::MUTED));
                                    ui.label(theme::label(
                                        format!("{} tokens", usage::tokens(*tokens)),
                                        12.5,
                                        theme::FAINT,
                                    ));
                                });
                            }
                        }
                        if let Some(error) = error {
                            ui.add_space(6.0);
                            ui.add(
                                egui::Label::new(theme::label(error.clone(), 12.5, theme::ERROR))
                                    .wrap_mode(egui::TextWrapMode::Wrap),
                            );
                        }
                        ui.add_space(8.0);
                        ui.label(theme::label(
                            format!("Atualizado às {}", usage::clock(report.fetched_at)),
                            12.0,
                            theme::FAINT,
                        ));
                    }
                }
            });

        self.show_usage = open;
        if retry {
            self.usage_error = None;
            self.refresh_usage(ctx);
        }
    }
}

/// Anel pequeno com o maior percentual usado. Clicar abre o cartão dos limites.
pub fn usage_button(
    ui: &mut Ui,
    report: Option<&UsageReport>,
    failed: bool,
    fetching: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(62.0, 26.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 13.0, theme::HOVER);
    }
    let center = pos2(rect.left() + 12.0, rect.center().y);
    let percent = report.map(UsageReport::highest_percent).unwrap_or(0);
    let color = match report {
        Some(report) if report.highest_percent() >= 85 => theme::ERROR,
        Some(_) => theme::ACCENT,
        None if failed => theme::ERROR,
        None => theme::FAINT,
    };
    let dots = (12 * percent + 50) / 100;
    for index in 0..12u64 {
        let angle = -std::f32::consts::FRAC_PI_2 + index as f32 * std::f32::consts::TAU / 12.0;
        let dot = pos2(center.x + 7.5 * angle.cos(), center.y + 7.5 * angle.sin());
        if index < dots {
            ui.painter().circle_filled(dot, 2.0, color);
        } else {
            ui.painter().circle_filled(dot, 1.5, theme::BORDER_DARK);
        }
    }
    let text = match (report, failed) {
        (Some(_), _) => format!("{percent}%"),
        (None, true) => "—".to_string(),
        (None, false) if fetching => "…".to_string(),
        (None, false) => "—".to_string(),
    };
    let color = if report.is_some() {
        theme::TEXT_2
    } else {
        theme::FAINT
    };
    ui.painter().text(
        pos2(rect.left() + 27.0, center.y),
        Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(13.0),
        color,
    );

    let tip = match (report, failed) {
        (Some(report), _) => {
            let parts: Vec<String> = [&report.window, &report.weekly]
                .into_iter()
                .flatten()
                .map(|limit| format!("{}: {}% usado", limit.label.to_lowercase(), limit.percent))
                .collect();
            format!(
                "Uso do plano · {}\nClique para ver os limites e o consumo.",
                parts.join(" · ")
            )
        }
        (None, true) => "Não consegui ler o uso do plano. Clique para ver o motivo.".to_string(),
        (None, false) => "Lendo o uso do plano…".to_string(),
    };
    response
        .on_hover_text(tip)
        .on_hover_cursor(CursorIcon::PointingHand)
}

fn limit_row(ui: &mut Ui, limit: &QuotaLimit) {
    ui.horizontal(|ui| {
        ui.label(theme::strong(limit.label.clone(), 14.0, theme::TEXT));
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(theme::label(
                format!("Reinicia {}", usage::when(limit.resets_at)),
                12.5,
                theme::MUTED,
            ));
        });
    });
    ui.add_space(5.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
    let color = if limit.percent >= 85 {
        theme::ERROR
    } else {
        theme::ACCENT
    };
    ui.painter().rect_filled(rect, 3.5, theme::BORDER);
    let used_width = rect.width() * (limit.percent.min(100) as f32 / 100.0);
    ui.painter().rect_filled(
        egui::Rect::from_min_size(rect.min, vec2(used_width, rect.height())),
        3.5,
        color,
    );
    ui.horizontal(|ui| {
        ui.label(theme::label(
            format!(
                "{} de {} créditos",
                usage::thousands(limit.used),
                usage::thousands(limit.total)
            ),
            12.5,
            theme::TEXT_2,
        ));
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(theme::label(
                format!(
                    "{}% usado · resta {}",
                    limit.percent,
                    usage::thousands(limit.remaining)
                ),
                12.5,
                theme::TEXT_2,
            ));
        });
    });
}

fn consumption_row(ui: &mut Ui, name: &str, consumption: Option<&Consumption>) {
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(theme::label(name, 13.5, theme::TEXT_2)));
        ui.label(theme::label(
            match consumption {
                Some(value) => format!(
                    "{} tokens · {} chamadas",
                    usage::tokens(value.tokens),
                    usage::thousands(value.calls)
                ),
                None => "não disponível".to_string(),
            },
            13.5,
            theme::TEXT_2,
        ));
    });
}
