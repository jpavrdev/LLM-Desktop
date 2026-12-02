//! GLM Desktop: aplicativo para conversar e trabalhar com modelos de IA (os
//! GLM da Z.ai, modelos locais e outros serviços) em arquivos locais.
//!
//! - `agent`: o loop que chama o modelo e executa ferramentas
//! - `api`: cliente da API Messages (Z.ai, Claude) com streaming
//! - `openai`: cliente da API de chat da OpenAI (servidores locais e serviços)
//! - `ollama`: API própria do Ollama
//! - `providers`: outros serviços de IA e as listas de modelos deles
//! - `context`: aviso de quando a conversa está perto do limite do modelo
//! - `tools`: ferramentas de arquivos e comandos
//! - `artifacts`: conteúdos que o assistente cria para a pré-visualização
//! - `changes`: cópia dos arquivos alterados, para ver a diferença e desfazer
//! - `helper`: auxiliares a quem o assistente passa tarefas de leitura
//! - `fetch`: leitura de páginas da web sem o navegador embutido
//! - `images`: imagens coladas ou anexadas, que o modelo vê
//! - `skills`: instruções especializadas no formato do Claude (SKILL.md)
//! - `ui`: a janela

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod api;
mod artifacts;
mod browser;
mod changes;
mod config;
mod context;
mod extract;
mod fetch;
mod helper;
mod images;
mod model;
mod ollama;
mod openai;
mod providers;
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
