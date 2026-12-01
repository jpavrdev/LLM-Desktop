//! Artefatos na interface: a lista da conversa aberta e a barra da
//! pré-visualização, que fica no painel da direita.
//!
//! Página HTML e desenho em SVG aparecem num WebView2 (ver `preview`). Documento
//! em Markdown o aplicativo mesmo desenha, com o renderizador da conversa: fica
//! com a cara do programa e não gasta um navegador a mais.

#[cfg(windows)]
use super::browser::nav_button;
use super::{icons, theme, App};
use crate::artifacts::{self, Kind, Version};
use egui::{Align, Layout, Ui};

/// Largura dos controles de versão e das ações na barra, para o título ficar
/// com o que sobra. Medidas na tela: "‹ 2 de 2 ›" ocupa uns 98 pixels e
/// "Copiar  Salvar  X" uns 154. No painel mais estreito (380 pixels) sobram
/// cerca de 80 para o título.
const VERSIONS_WIDTH: f32 = 104.0;
const ACTIONS_WIDTH: f32 = 162.0;

/// Onde começam os identificadores dos documentos em Markdown do painel:
/// longe dos das mensagens da conversa.
const DOCUMENT_BASE: usize = 3_000_000;

impl App {
    /// Mantém a lista de artefatos de acordo com o histórico da conversa
    /// aberta. Refazer o cálculo exige percorrer as chamadas todas, então só
    /// acontece quando a conversa muda.
    pub(super) fn refresh_artifacts(&mut self) {
        let Some(current) = &self.current else {
            self.artifacts.clear();
            self.artifacts_from = (String::new(), usize::MAX);
            return;
        };
        let now = (current.id.clone(), current.messages.len());
        if self.artifacts_from != now {
            self.artifacts = artifacts::from_history(&current.messages);
            self.artifacts_from = now;
        }
    }

    /// Mostra um artefato da conversa aberta na pré-visualização.
    pub(super) fn show_artifact(&mut self, id: &str) {
        self.refresh_artifacts();
        if self.artifacts.iter().any(|artifact| artifact.id == id) {
            self.artifact_open = Some(id.to_string());
            // A última versão, até o usuário pedir outra.
            self.artifact_version.remove(id);
            self.browser_open = true;
        }
    }

    /// O artefato aberto no painel, na versão escolhida, com a marca que
    /// identifica o conteúdo dela.
    pub(super) fn open_version(&self) -> Option<(&Version, u64)> {
        let id = self.artifact_open.as_ref()?;
        let artifact = self.artifacts.iter().find(|artifact| &artifact.id == id)?;
        let last = artifact.versions.len() - 1;
        let version = self
            .artifact_version
            .get(id)
            .copied()
            .unwrap_or(last)
            .min(last);
        // A última é a que a pré-visualização mostra por padrão.
        let current = if version == last {
            artifact.latest()
        } else {
            &artifact.versions[version]
        };
        Some((
            current,
            artifacts::fingerprint(id, version, &current.content),
        ))
    }

    /// Garante que a página da pré-visualização corresponde ao artefato aberto
    /// e devolve a marca dela. `None` sem artefato aberto, ou com um documento
    /// em Markdown, que o aplicativo desenha.
    ///
    /// Montar a página custa (é o conteúdo inteiro), e isto roda a cada ciclo:
    /// só refaz quando muda o artefato, a versão ou a conversa.
    #[cfg(windows)]
    pub(super) fn preview_mark(&mut self) -> Option<u64> {
        let id = self.artifact_open.as_ref()?;
        let version = self.artifact_version.get(id).copied();
        let key = (id.clone(), version, self.artifacts_from.clone());
        if self.preview_key.as_ref() != Some(&key) {
            self.preview_page = self.open_version().and_then(|(current, mark)| {
                artifacts::document(current.kind, &current.content).map(|page| (page, mark))
            });
            self.preview_key = Some(key);
        }
        self.preview_page.as_ref().map(|(_, mark)| *mark)
    }

    /// A barra da pré-visualização: o título, as versões e o que fazer com o
    /// conteúdo.
    #[cfg(windows)]
    pub(super) fn artifact_toolbar(&mut self, ui: &mut Ui) {
        self.refresh_artifacts();
        let Some(id) = self.artifact_open.clone() else {
            return;
        };
        let Some(artifact) = self.artifacts.iter().find(|a| a.id == id).cloned() else {
            return;
        };
        let last = artifact.versions.len() - 1;
        let version = self
            .artifact_version
            .get(&id)
            .copied()
            .unwrap_or(last)
            .min(last);
        let current = artifact.versions[version].clone();
        let total = artifact.versions.len();

        let mut older = false;
        let mut newer = false;
        let mut close = false;
        let mut copy = false;
        let mut save = false;
        ui.horizontal(|ui| {
            let title_width = (ui.available_width()
                - if total > 1 { VERSIONS_WIDTH } else { 0.0 }
                - ACTIONS_WIDTH)
                .max(80.0);
            ui.add_space(6.0);
            let title = theme::strong(&current.title, 14.0, theme::TEXT);
            ui.add_sized(
                [title_width, 30.0],
                egui::Label::new(title).truncate().selectable(false),
            )
            .on_hover_text(&current.title);
            if total > 1 {
                if nav_button(
                    ui,
                    version > 0,
                    |p, c, color| icons::arrow_left(p, c, color),
                    "Versão anterior",
                )
                .clicked()
                {
                    older = true;
                }
                ui.add(
                    egui::Label::new(theme::label(
                        format!("{} de {total}", version + 1),
                        13.0,
                        theme::MUTED,
                    ))
                    .selectable(false),
                );
                if nav_button(
                    ui,
                    version + 1 < total,
                    |p, c, color| icons::arrow_right(p, c, color),
                    "Próxima versão",
                )
                .clicked()
                {
                    newer = true;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if nav_button(
                    ui,
                    true,
                    |p, c, color| icons::cross(p, c, color),
                    "Fechar o painel",
                )
                .clicked()
                {
                    close = true;
                }
                ui.add_space(6.0);
                if theme::text_button(ui, "Salvar", 13.0, theme::TEXT_2)
                    .on_hover_text("Grava o conteúdo num arquivo, no lugar que você escolher")
                    .clicked()
                {
                    save = true;
                }
                if theme::text_button(ui, "Copiar", 13.0, theme::TEXT_2)
                    .on_hover_text("Copia o código do artefato")
                    .clicked()
                {
                    copy = true;
                }
            });
        });
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(theme::label(
                    format!(
                        "{} criado pela IA. Não digite senhas nem dados pessoais aqui.",
                        current.kind.description()
                    ),
                    12.0,
                    theme::MUTED,
                ))
                .selectable(false),
            );
        });

        if older {
            self.artifact_version
                .insert(id.clone(), version.saturating_sub(1));
        }
        if newer {
            self.artifact_version
                .insert(id.clone(), (version + 1).min(last));
        }
        if copy {
            ui.ctx().copy_text(current.content.clone());
            self.banner = Some((format!("Código de `{}` copiado.", current.title), false));
        }
        if save {
            self.save_artifact(&current);
        }
        if close {
            // O painel inteiro fecha: o globo reabre com o navegador, e cada
            // linha de artefato tem o atalho "Ver".
            self.artifact_open = None;
            self.browser_open = false;
        }
    }

    /// Documento em Markdown no retângulo do painel, com rolagem própria.
    #[cfg(windows)]
    pub(super) fn artifact_document(
        &self,
        ui: &mut Ui,
        rect: egui::Rect,
        version: &Version,
        mark: u64,
    ) {
        // Identificador estável para o conteúdo, longe dos das mensagens.
        let id = DOCUMENT_BASE + (mark as usize % 1_000_000);
        let mut column = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("artefato-documento")
                .max_rect(rect.shrink(20.0))
                .layout(Layout::top_down(Align::Min)),
        );
        egui::ScrollArea::vertical()
            .id_salt(("artefato-documento", id))
            .auto_shrink([false; 2])
            .show(&mut column, |ui| {
                super::md::show(ui, &version.content, id);
            });
        ui.allocate_rect(rect, egui::Sense::hover());
    }

    /// Grava o conteúdo num arquivo escolhido pelo usuário.
    fn save_artifact(&mut self, version: &Version) {
        let (what, extension) = match version.kind {
            Kind::Html => ("Página da web", "html"),
            Kind::Svg => ("Desenho SVG", "svg"),
            Kind::Markdown => ("Texto Markdown", "md"),
        };
        let name = artifacts::file_name(&version.title, version.kind);
        let Some(path) = rfd::FileDialog::new()
            .set_title("Salvar o artefato")
            .set_file_name(&name)
            .add_filter(what, &[extension])
            .save_file()
        else {
            return;
        };
        let shown = path.to_string_lossy().into_owned();
        self.banner = Some(match std::fs::write(&path, &version.content) {
            Ok(()) => (format!("Artefato salvo em `{shown}`."), false),
            Err(error) => (
                format!("Não consegui salvar o artefato em `{shown}`: {error}"),
                true,
            ),
        });
    }
}
