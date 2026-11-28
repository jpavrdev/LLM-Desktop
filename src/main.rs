//! GLM Desktop: aplicativo para conversar e trabalhar com o GLM (Z.ai) em
//! arquivos locais.
//!
//! - `agent`: o loop que chama o modelo e executa ferramentas
//! - `api`: cliente da API com streaming
//! - `tools`: ferramentas de arquivos e comandos
//! - `skills`: instruções especializadas no formato do Claude (SKILL.md)
//! - `ui`: a janela

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod api;
mod browser;
mod config;
mod extract;
mod model;
mod skills;
mod sse;
mod store;
mod tools;
mod ui;
mod usage;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([820.0, 560.0])
            .with_title("GLM Desktop"),
        ..Default::default()
    };
    // `--open <id>` já abre numa conversa salva.
    let args: Vec<String> = std::env::args().collect();
    let open_id = args
        .iter()
        .position(|a| a == "--open")
        .and_then(|i| args.get(i + 1).cloned());
    eframe::run_native(
        "GLM Desktop",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(cc, open_id.clone())))),
    )
}
