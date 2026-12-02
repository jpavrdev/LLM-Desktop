//! Estado do aplicativo e a lógica que liga a interface ao agente.

mod artifact_bar;
mod bottom_bar;
#[cfg(windows)]
mod browser;
mod chat_view;
mod icons;
mod local_models;
mod md;
mod other_models;
#[cfg(windows)]
mod preview;
mod settings;
mod shell;
mod sidebar;
pub mod theme;
mod usage_view;

use crate::agent::{self, Event, Request};
use crate::api::Client;
use crate::artifacts;
use crate::changes;
use crate::config::{self, Config, Source, ToolsMode};
use crate::context;
use crate::helper;
use crate::model::{self, Block, Conversation, Role, Turn};
use crate::openai;
use crate::providers;
use crate::skills::{self, Skill};
use crate::store::{ConversationMeta, Store};
use crate::tools::{self, ToolContext};
use crate::usage::{self, UsageReport};
use chat_view::{HelperView, Item, Pending};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Mensagem escrita enquanto o assistente ainda trabalhava; vai em seguida.
pub struct QueuedMessage {
    pub text: String,
    pub attachments: Vec<PathBuf>,
}

pub struct App {
    pub app_dir: PathBuf,
    pub cfg: Config,
    /// Cópia em edição dentro da janela de configurações.
    pub draft: Config,
    pub store: Option<Store>,
    pub skills: Vec<Skill>,

    /// Texto do filtro "Procurar" e se o campo está aberto.
    pub search: String,
    pub search_open: bool,

    pub conversations: Vec<ConversationMeta>,
    pub current: Option<Conversation>,
    /// Conversa para a qual a execução em andamento pertence.
    pub run_on: Option<String>,

    pub input: String,
    /// Mensagem a enviar sozinha na primeira tela (variável GLM_DESKTOP_ENVIAR),
    /// para testar a interface sem precisar de cliques.
    pub auto_submit: Option<String>,
    pub attachments: Vec<PathBuf>,
    /// Miniatura de cada anexo que é imagem, carregada uma vez.
    pub thumbs: HashMap<PathBuf, egui::TextureHandle>,
    pub busy: bool,
    pub engine: agent::Engine,
    pub rx: Option<Receiver<Event>>,
    pub always_allow: Arc<Mutex<HashSet<String>>>,
    /// Itens da execução em andamento, ainda não salvos na conversa.
    pub live: Vec<Item>,
    pub pending: Vec<Pending>,
    /// Mensagem destacada acima da entrada: (texto, é erro).
    pub banner: Option<(String, bool)>,
    pub scroll_to_bottom: bool,
    pub want_focus: bool,

    pub show_settings: bool,
    /// Se a chave da API aparece aberta (em vez de escondida) nas configurações.
    pub show_api_key: bool,
    /// Modo de permissão em vigor (Automático, Manual…). Vale enquanto o
    /// aplicativo estiver aberto; volta ao padrão na próxima vez.
    pub mode: agent::PermissionMode,
    /// O mesmo modo, para a thread do agente ler na hora: uma troca no meio
    /// de uma execução vale para o resto dela.
    pub permission: agent::Mode,
    /// Confirmação pedida antes de ligar "Ignorar permissões".
    pub confirm_bypass: bool,
    /// Menu da barra de rodapé a manter aberto, só para conferir o visual
    /// (GLM_DESKTOP_PREVIA=modelo, nivel ou modo).
    pub preview_menu: Option<String>,
    /// Quando começou a resposta em andamento, para o cronômetro de "Pensando".
    pub turn_started: Option<Instant>,
    /// Enquanto o assistente pede de novo uma resposta que não chegou:
    /// (tentativa, total).
    pub retrying: Option<(usize, usize)>,
    /// Mensagens enfileiradas para depois da resposta atual.
    pub queued: VecDeque<QueuedMessage>,
    /// Marca que a resposta terminou e a fila pode andar.
    pub send_queued: bool,
    /// Conversa cuja exclusão está sendo confirmada na janela "Excluir conversa?".
    pub confirm_delete: Option<String>,

    /// A diferença de cada alteração que o assistente fez nos arquivos da
    /// conversa aberta, calculada quando a linha abre.
    pub diffs: changes::DiffCache,
    /// Alterações cujo arquivo mudou depois delas: nelas só resta restaurar a
    /// versão anterior.
    pub blocked_changes: HashSet<String>,

    /// Artefatos da conversa aberta, com suas versões, e de quando foram
    /// calculados (o id da conversa e o tamanho do histórico).
    pub artifacts: Vec<artifacts::Artifact>,
    pub artifacts_from: (String, usize),
    /// O artefato mostrado no painel da direita, e a versão escolhida de cada
    /// um (por padrão, a última).
    pub artifact_open: Option<String>,
    pub artifact_version: HashMap<String, usize>,
    /// A pré-visualização dos artefatos: um WebView2 no painel da direita.
    #[cfg(windows)]
    pub preview: Option<preview::Preview>,
    /// A página que ela mostra (ou a última que mostrou), a marca dela e de quando
    /// foi calculada: só se refaz quando o artefato, a versão ou a conversa mudam.
    #[cfg(windows)]
    pub preview_page: Option<(String, u64)>,
    #[cfg(windows)]
    pub preview_key: Option<(String, Option<usize>, (String, usize))>,

    /// Se o campo de mensagem estava com o foco no quadro anterior; só então o
    /// Enter envia (senão ele seria do campo que tem o foco, como o endereço).
    pub message_focused: bool,

    /// Navegador embutido: o lado do agente, os comandos que chegam, os que
    /// ainda não foram atendidos e o estado do painel.
    pub browser: crate::browser::Handle,
    pub browser_rx: Receiver<crate::browser::Envelope>,
    pub browser_queue: VecDeque<crate::browser::Envelope>,
    pub browser_open: bool,
    pub browser_address: String,
    pub address_focused: bool,
    #[cfg(windows)]
    pub browser_view: Option<browser::View>,
    /// Alça da janela do Windows, de onde o WebView2 precisa para se ligar.
    #[cfg(windows)]
    pub window: Option<isize>,

    /// Uso do plano na Z.ai (limites e consumo), buscado em outra thread.
    pub usage: Option<UsageReport>,
    pub usage_error: Option<String>,
    pub usage_rx: Option<Receiver<Result<UsageReport, String>>>,
    pub usage_in_flight: Arc<AtomicBool>,
    pub last_usage_fetch: Option<Instant>,
    /// Marca que uma resposta terminou, para buscar o uso de novo.
    pub usage_dirty: bool,
    pub show_usage: bool,

    /// Janela "Modelos locais" e o que ela mostra.
    pub show_local: bool,
    /// Endereço do servidor em edição na janela.
    pub local_address: String,
    /// Chave opcional para o servidor local.
    pub local_key: String,
    /// Nome e modelo digitados à mão, e se esse formulário está aberto.
    pub local_name: String,
    pub local_id: String,
    pub local_manual: bool,
    /// O que a última leitura do servidor achou: (endereço, modelos).
    pub local_probe: Option<(String, openai::Probe)>,
    pub local_rx: Option<Receiver<Result<(String, openai::Probe), String>>>,
    pub local_probing: bool,
    pub local_error: Option<String>,
    /// Aviso curto de ação feita ("modelo adicionado").
    pub local_notice: Option<String>,
    pub local_downloads: Vec<local_models::Download>,

    /// Janela "Outras IAs": serviços de IA usados com a chave do usuário.
    pub show_other: bool,
    /// Serviço escolhido: índice em `providers::PROVIDERS`, ou o tamanho dela
    /// para "Outro".
    pub other_choice: usize,
    /// A chave do serviço, em edição na janela (e usada ao adicionar).
    pub other_key: String,
    pub other_show_key: bool,
    /// Endereço e formato de API quando o serviço é "Outro".
    pub other_address: String,
    pub other_protocol: Source,
    pub other_rx: Option<Receiver<Result<Vec<providers::Offered>, String>>>,
    pub other_listing: bool,
    pub other_found: Vec<providers::Offered>,
    pub other_error: Option<String>,
    pub other_notice: Option<String>,
    pub other_manual: bool,
    pub other_manual_model: String,
}

impl App {
    /// `open_id`: conversa salva para abrir logo no início (opção `--open`).
    pub fn new(cc: &eframe::CreationContext<'_>, open_id: Option<String>) -> Self {
        theme::install(&cc.egui_ctx);
        let app_dir = config::ensure_app_dir().unwrap_or_else(|_| config::app_dir());
        let _ = skills::ensure_builtin(&app_dir);
        let skills = skills::load_all(&app_dir);
        let store = Store::new(&app_dir).ok();
        let conversations = store.as_ref().map(Store::list).unwrap_or_default();
        // As cópias dos arquivos alterados: saem as de conversas que já não
        // existem e, no total, as mais antigas além do limite. Só com a pasta
        // de conversas aberta: sem ela, toda cópia pareceria de conversa que
        // sumiu.
        if store.is_some() {
            let ids: Vec<String> = conversations.iter().map(|meta| meta.id.clone()).collect();
            let _ = changes::tidy(&app_dir.join("changes"), &ids);
        }
        let cfg = Config::load();
        let ready = config::is_ready(&cfg);
        let has_local_models = !cfg.other_models.is_empty();
        // Modo de teste: GLM_DESKTOP_PASTA=<pasta> usa outra pasta de trabalho,
        // só nesta execução.
        #[cfg(debug_assertions)]
        let cfg = match std::env::var_os("GLM_DESKTOP_PASTA") {
            Some(path) => Config {
                workspace: Some(PathBuf::from(path)),
                ..cfg
            },
            None => cfg,
        };
        // Modo de teste: GLM_DESKTOP_MODELO_LOCAL=<nome do modelo> põe um modelo
        // local em uso, só nesta execução.
        #[cfg(debug_assertions)]
        let cfg = match std::env::var("GLM_DESKTOP_MODELO_LOCAL").ok() {
            Some(name) => Config {
                active_other: cfg
                    .other_models
                    .iter()
                    .find(|model| model.model == name)
                    .map(|model| model.id.clone()),
                ..cfg
            },
            None => cfg,
        };
        // Modo de teste: GLM_DESKTOP_OUTRA_IA_ANTHROPIC=1 põe em uso um modelo "de
        // outro serviço" que fala a API Messages pelo endereço e pela chave da
        // Z.ai. É como exercitar o caminho do Claude sem ter a chave dele.
        // Fica só na memória: não vai para o config.json.
        #[cfg(debug_assertions)]
        let cfg = if std::env::var_os("GLM_DESKTOP_OUTRA_IA_ANTHROPIC").is_some() {
            let mut cfg = cfg;
            cfg.other_models.push(crate::config::ExtraModel {
                id: "teste".to_string(),
                label: "Teste (API Messages)".to_string(),
                base_url: cfg.base_url.clone(),
                model: cfg.model.clone(),
                api_key: cfg.api_key.clone(),
                tools: ToolsMode::All,
                context: cfg.context_window().unwrap_or(200_000) as u32,
                source: Source::Anthropic,
            });
            cfg.active_other = Some("teste".to_string());
            cfg
        } else {
            cfg
        };
        // O WebView2 do navegador embutido precisa do COM em modo de apartamento
        // único nesta thread. Se já estiver inicializado, a chamada não faz nada.
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let (browser, browser_rx) = crate::browser::Handle::new();
        let mut app = App {
            draft: cfg.clone(),
            app_dir,
            cfg,
            store,
            skills,
            search: String::new(),
            search_open: false,
            conversations,
            current: None,
            run_on: None,
            input: String::new(),
            auto_submit: std::env::var("GLM_DESKTOP_ENVIAR")
                .ok()
                .filter(|t| !t.trim().is_empty()),
            attachments: Vec::new(),
            thumbs: HashMap::new(),
            busy: false,
            engine: agent::Engine::new(),
            rx: None,
            always_allow: Arc::new(Mutex::new(HashSet::new())),
            diffs: changes::DiffCache::new(),
            blocked_changes: HashSet::new(),
            artifacts: Vec::new(),
            artifacts_from: (String::new(), usize::MAX),
            artifact_open: None,
            artifact_version: HashMap::new(),
            #[cfg(windows)]
            preview: None,
            #[cfg(windows)]
            preview_page: None,
            #[cfg(windows)]
            preview_key: None,
            live: Vec::new(),
            pending: Vec::new(),
            banner: if ready {
                None
            } else if has_local_models {
                // Já há modelos locais guardados; falta escolher um.
                Some((
                    "Antes de conversar, escolha um modelo em Modelo, na barra abaixo da caixa \
                     de mensagem."
                        .to_string(),
                    true,
                ))
            } else {
                Some((
                    "Antes de conversar, informe a chave da API de um serviço: da Z.ai, \
                     aqui nas configurações, ou de outro, em Modelo, na barra de status."
                        .to_string(),
                    true,
                ))
            },
            scroll_to_bottom: false,
            want_focus: true,
            // Sem nenhum modelo guardado, a chave da Z.ai é o caminho; com
            // modelos locais, a escolha está na barra de status.
            show_settings: !ready && !has_local_models,
            show_api_key: false,
            mode: agent::PermissionMode::Automatic,
            permission: agent::Mode::new(agent::PermissionMode::Automatic),
            confirm_bypass: false,
            preview_menu: None,
            turn_started: None,
            retrying: None,
            queued: VecDeque::new(),
            send_queued: false,
            confirm_delete: None,
            message_focused: false,
            browser,
            browser_rx,
            browser_queue: VecDeque::new(),
            browser_open: false,
            browser_address: String::new(),
            address_focused: false,
            #[cfg(windows)]
            browser_view: None,
            #[cfg(windows)]
            window: None,
            usage: None,
            usage_error: None,
            usage_rx: None,
            usage_in_flight: Arc::new(AtomicBool::new(false)),
            last_usage_fetch: None,
            usage_dirty: false,
            show_usage: false,
            show_local: false,
            local_address: String::new(),
            local_key: String::new(),
            local_name: String::new(),
            local_id: String::new(),
            local_manual: false,
            local_probe: None,
            local_rx: None,
            local_probing: false,
            local_error: None,
            local_notice: None,
            local_downloads: Vec::new(),
            show_other: false,
            other_choice: 0,
            other_key: String::new(),
            other_show_key: false,
            other_address: String::new(),
            other_protocol: Source::OpenAi,
            other_rx: None,
            other_listing: false,
            other_found: Vec::new(),
            other_error: None,
            other_notice: None,
            other_manual: false,
            other_manual_model: String::new(),
        };
        if let Some(id) = open_id {
            app.open_conversation(&id);
        }
        // Modo de prévia, só em compilação de teste: mostra os cartões de pedido
        // sem precisar de uma execução de verdade (GLM_DESKTOP_PREVIA=aprovacao|pergunta).
        #[cfg(debug_assertions)]
        match std::env::var("GLM_DESKTOP_PREVIA").as_deref() {
            Ok("aprovacao") => app.pending.push(Pending::Approval {
                id: "previa".to_string(),
                summary: "Gravar o arquivo relatorio.html".to_string(),
            }),
            Ok("pergunta") => app.pending.push(Pending::Question {
                id: "previa".to_string(),
                question: "Pode colar a descrição da vaga?".to_string(),
            }),
            Ok("uso") => app.show_usage = true,
            Ok("navegador") => app.browser_open = true,
            Ok("locais") => app.open_local_models(&cc.egui_ctx),
            // Janela "Outras IAs" com dados de mentira, só para conferir o
            // visual. Nada é salvo enquanto o usuário não mexer.
            Ok("outras") => {
                app.other_found = vec![
                    providers::Offered {
                        id: "gpt-5.4".to_string(),
                        label: "GPT 5.4".to_string(),
                    },
                    providers::Offered {
                        id: "gpt-5.4-mini".to_string(),
                        label: "GPT 5.4 Mini".to_string(),
                    },
                    providers::Offered {
                        id: "o3".to_string(),
                        label: "O3".to_string(),
                    },
                ];
                app.cfg.other_models.push(preview_remote_model());
                app.other_choice = providers::PROVIDERS.len();
                app.other_manual = true;
                app.open_other_models();
            }
            // Lista de mentira, só para conferir o visual do menu da conversa
            // ("conversas") e da confirmação de excluir ("excluir"). Nada é salvo.
            Ok("conversas" | "excluir") => {
                let which = std::env::var("GLM_DESKTOP_PREVIA").unwrap_or_default();
                let mut list = vec![
                    ConversationMeta {
                        id: "previa-fixada".to_string(),
                        title: "Currículo ATS Full Stack Developer".to_string(),
                        updated_at: 300,
                        pinned: true,
                    },
                    ConversationMeta {
                        id: "previa-menu".to_string(),
                        title: "Relatório de vendas do trimestre".to_string(),
                        updated_at: 200,
                        pinned: false,
                    },
                ];
                list.extend(app.conversations.iter().cloned());
                app.conversations = list;
                if which == "excluir" {
                    app.confirm_delete = Some("previa-fixada".to_string());
                }
            }
            // Conversa com raciocínio, já aberto, para conferir o visual dele.
            Ok("raciocinio") => {
                let turn = |role: Role, content: Vec<Block>| Turn {
                    role,
                    content,
                    attachments: Vec::new(),
                    usage: None,
                    thinking_ms: Some(8_400),
                    helper_traces: Vec::new(),
                    file_changes: Vec::new(),
                };
                let mut conversation = Conversation::new();
                conversation.messages.push(turn(
                    Role::User,
                    vec![Block::Text {
                        text: "Preciso de um script que junte vários relatórios em Excel numa \
                               planilha só. Como você faria?"
                            .to_string(),
                    }],
                ));
                conversation.messages.push(turn(
                    Role::Assistant,
                    vec![Block::Thinking {
                        thinking: "O usuário quer combinar vários relatórios em Excel em uma \
                                   planilha única. Vou pensar no caminho mais simples de manter.\n\n\
                                   **O que precisa ficar definido**\n\n- Todas as abas têm o mesmo \
                                   cabeçalho? Se não tiverem, o script precisa descobrir.\n- Onde \
                                   estão os arquivos: numa pasta só, ou em subpastas?\n\n\
                                   1. Listar os arquivos `.xlsx` da pasta.\n\
                                   2. Ler cada um com o `pandas`.\n\
                                   3. Empilhar as tabelas e gravar o resultado.\n\n\
                                   Se os cabeçalhos forem iguais, o script fica em torno de vinte \
                                   linhas. Vale conferir se o Python e o pandas estão instalados \
                                   antes de propor a execução."
                            .to_string(),
                        signature: None,
                    }],
                ));
                conversation.messages.push(turn(
                    Role::Assistant,
                    vec![Block::Text {
                        text: "Dá para resolver com um script curto em Python. Ele lê todos os \
                               `.xlsx` da pasta, empilha as tabelas e grava ` consolidado.xlsx`."
                            .to_string(),
                    }],
                ));
                conversation.refresh_title();
                app.current = Some(conversation);
            }
            // Conversa já perto do limite do modelo, sem gastar tokens de
            // verdade: "contexto" deixa 7% de janela, "contexto-urgente" deixa 3%.
            Ok("contexto" | "contexto-urgente") => {
                let left =
                    if std::env::var("GLM_DESKTOP_PREVIA").as_deref() == Ok("contexto-urgente") {
                        3
                    } else {
                        7
                    };
                let window = app.context_window().unwrap_or(1_000_000);
                let mut conversation = Conversation::new();
                conversation.messages.push(Turn {
                    role: Role::User,
                    content: vec![Block::Text {
                        text: "Vamos continuar de onde paramos?".to_string(),
                    }],
                    attachments: Vec::new(),
                    usage: None,
                    thinking_ms: None,
                    helper_traces: Vec::new(),
                    file_changes: Vec::new(),
                });
                conversation.messages.push(Turn {
                    role: Role::Assistant,
                    content: vec![Block::Text {
                        text: "Claro. Já revisamos os três primeiros capítulos e anotei os \
                               comentários de cada um."
                            .to_string(),
                    }],
                    attachments: Vec::new(),
                    usage: Some(model::Usage {
                        input_tokens: window * (100 - left) / 100 - 40,
                        output_tokens: 40,
                        ..Default::default()
                    }),
                    thinking_ms: None,
                    helper_traces: Vec::new(),
                    file_changes: Vec::new(),
                });
                conversation.refresh_title();
                app.current = Some(conversation);
            }
            // Resposta que não chegou e vai ser pedida de novo: confere o aviso
            // acima da caixa de mensagem, com o servidor calado ("tentando") e
            // com texto já na tela ("tentando-texto").
            Ok("tentando" | "tentando-texto") => {
                let mut conversation = Conversation::new();
                conversation.messages.push(Turn {
                    role: Role::User,
                    content: vec![Block::Text {
                        text: "E aí, como ficou?".to_string(),
                    }],
                    attachments: Vec::new(),
                    usage: None,
                    thinking_ms: None,
                    helper_traces: Vec::new(),
                    file_changes: Vec::new(),
                });
                conversation.refresh_title();
                app.current = Some(conversation);
                app.busy = true;
                app.turn_started = Some(Instant::now());
                app.retrying = Some((2, 3));
                chat_view::start_response(&mut app.live);
                if std::env::var("GLM_DESKTOP_PREVIA").as_deref() == Ok("tentando-texto") {
                    if let Item::Assistant { text, .. } = chat_view::push_text_target(&mut app.live)
                    {
                        text.push_str("Primeiro vou conferir o que já existe na pasta. ");
                    }
                }
            }
            // Imagem colada na caixa de mensagem, sem precisar da área de
            // transferência: um desenho que lembra uma captura da tela.
            Ok("colada") => {
                let mut pixels = Vec::with_capacity(640 * 360);
                for y in 0..360 {
                    for x in 0..640 {
                        let color = match (x, y) {
                            (0..=119, _) => egui::Color32::from_rgb(242, 237, 229),
                            (300..=560, 40..=90) => egui::Color32::from_rgb(238, 232, 222),
                            (150..=520, 130..=134 | 170..=174 | 210..=214 | 250..=254) => {
                                egui::Color32::from_rgb(120, 116, 110)
                            }
                            (150..=600, 290..=330) => egui::Color32::from_rgb(255, 255, 255),
                            _ => egui::Color32::from_rgb(250, 249, 245),
                        };
                        pixels.push(color);
                    }
                }
                assert!(app.attach_pasted(&egui::ColorImage::new([640, 360], pixels)));
            }
            // Delegação a auxiliares, sem gastar tokens: duas terminadas, na
            // conversa, e duas em andamento, para conferir o visual.
            Ok("auxiliares") => {
                let turn = |role, content, helper_traces| Turn {
                    role,
                    content,
                    attachments: Vec::new(),
                    usage: None,
                    thinking_ms: None,
                    helper_traces,
                    file_changes: Vec::new(),
                };
                let task = |id: &str, text: &str| Block::ToolUse {
                    id: id.to_string(),
                    name: helper::TOOL.to_string(),
                    input: serde_json::json!({ "tarefa": text }),
                };
                let result = |id: &str, text: &str| Block::ToolResult {
                    tool_use_id: id.to_string(),
                    content: text.to_string(),
                    is_error: false,
                };
                let trace =
                    |id: &str, steps: Vec<(&str, bool)>, elapsed_ms, tokens| model::HelperTrace {
                        tool_use_id: id.to_string(),
                        steps: steps
                            .into_iter()
                            .map(|(summary, is_error)| model::HelperStep {
                                summary: summary.to_string(),
                                is_error,
                            })
                            .collect(),
                        elapsed_ms,
                        tokens,
                    };
                let mut conversation = Conversation::new();
                conversation.messages.push(turn(
                    Role::User,
                    vec![Block::Text {
                        text: "Compare as vendas das lojas norte e sul no último trimestre e diga \
                               qual cresceu mais."
                            .to_string(),
                    }],
                    Vec::new(),
                ));
                conversation.messages.push(turn(
                    Role::Assistant,
                    vec![
                        task("h1", "Leia os arquivos de vendas da pasta relatorios/norte (outubro, novembro e dezembro), some o valor de cada mês e devolva os totais."),
                        task("h2", "Leia os arquivos de vendas da pasta relatorios/sul (outubro, novembro e dezembro), some o valor de cada mês e devolva os totais."),
                    ],
                    Vec::new(),
                ));
                conversation.messages.push(turn(
                    Role::User,
                    vec![
                        result("h1", "Loja norte, totais por mês:\n- outubro: R$ 182.400\n- novembro: R$ 201.150\n- dezembro: R$ 236.900\nFonte: `relatorios/norte/outubro.csv`, `novembro.csv` e `dezembro.csv`."),
                        result("h2", "Loja sul, totais por mês:\n- outubro: R$ 143.200\n- novembro: R$ 149.800\n- dezembro: R$ 161.300\nFonte: `relatorios/sul/outubro.csv`, `novembro.csv` e `resumo-semanal.csv`. O arquivo `dezembro.csv` não pôde ser lido."),
                    ],
                    vec![
                        trace("h1", vec![("Listar a pasta relatorios/norte", false), ("Ler o arquivo relatorios/norte/outubro.csv", false), ("Ler o arquivo relatorios/norte/novembro.csv", false), ("Ler o arquivo relatorios/norte/dezembro.csv", false)], 38_400, 21_350),
                        trace("h2", vec![("Listar a pasta relatorios/sul", false), ("Ler o arquivo relatorios/sul/outubro.csv", false), ("Ler o arquivo relatorios/sul/novembro.csv", false), ("Ler o arquivo relatorios/sul/dezembro.csv", true)], 41_100, 19_820),
                    ],
                ));
                conversation.messages.push(turn(
                    Role::Assistant,
                    vec![Block::Text {
                        text: "A **loja norte** cresceu mais: 30% de outubro a dezembro (de R$ 182.400 \
                               para R$ 236.900), contra 13% da loja sul (de R$ 143.200 para \
                               R$ 161.300).\n\n| Mês | Norte | Sul |\n|---|---|---|\n| Outubro | \
                               R$ 182.400 | R$ 143.200 |\n| Novembro | R$ 201.150 | R$ 149.800 |\n| \
                               Dezembro | R$ 236.900 | R$ 161.300 |\n\nO dezembro da loja sul veio do \
                               resumo semanal, porque o arquivo do mês não abriu."
                            .to_string(),
                    }],
                    Vec::new(),
                ));
                conversation.messages.push(turn(
                    Role::User,
                    vec![Block::Text {
                        text: "Boa. Agora veja o que os sites dizem sobre a loja oeste abrindo em \
                               fevereiro."
                            .to_string(),
                    }],
                    Vec::new(),
                ));
                conversation.refresh_title();
                app.current = Some(conversation);
                // Em andamento: um auxiliar na segunda página e outro começando.
                let step = |summary: &str, running| chat_view::HelperStepView {
                    summary: summary.to_string(),
                    running,
                    is_error: false,
                };
                let running = |id: &str, task: &str, steps| Item::Tool {
                    id: id.to_string(),
                    name: helper::TOOL.to_string(),
                    summary: tools::summarize(helper::TOOL, &serde_json::json!({ "tarefa": task })),
                    input: serde_json::json!({ "tarefa": task }),
                    output: None,
                    is_error: false,
                    helper: Some(HelperView {
                        steps,
                        elapsed_ms: None,
                        tokens: None,
                    }),
                    change: None,
                };
                app.live = vec![
                    running("h3", "Pesquise na web notícias sobre a abertura da loja oeste em fevereiro e resuma data, endereço e o que os sites dizem.", vec![step("Ler a página noticiasilocal.com.br/economia/loja-oeste", false), step("Ler a página portaldavila.com.br/loja-oeste-abre-em-fevereiro", true)]),
                    running("h4", "Veja no site da empresa a página da loja oeste e traga horário de funcionamento e serviços.", vec![]),
                ];
                app.scroll_to_bottom = true;
            }
            // Desfazer alterações, sem gastar tokens: uma conversa em que o
            // assistente gravou e editou arquivos, com cópias de verdade. Ficam
            // na pasta de cópias desta conversa de mentira, e saem na próxima
            // abertura, porque a conversa nunca é salva.
            Ok("alteracoes") => {
                let mut conversation = Conversation::new();
                let folder = app
                    .changes_dir(&conversation.id)
                    .expect("id de conversa recém-criado");
                // O registro lê do disco a versão de antes: arquivos de mentira
                // numa pasta temporária.
                let scratch =
                    std::env::temp_dir().join(format!("glm-desktop-previa-{}", model::new_id()));
                std::fs::create_dir_all(&scratch).unwrap();
                let fixed =
                    "def soma(a, b):\n    return a + b\n\n\ndef dobro(x):\n    return x * 2\n";
                let notes = |extra: &str| {
                    format!("# Notas\n\n- comprar pão\n- ligar para o banco\n{extra}")
                };
                let saved = |name: &str, before: &str, after: &str| {
                    std::fs::write(scratch.join(name), before).unwrap();
                    changes::record(
                        Some(&folder),
                        &scratch.join(name),
                        after.as_bytes(),
                        Vec::new(),
                    )
                    .unwrap()
                    .unwrap()
                };
                let created = changes::record(
                    Some(&folder),
                    &scratch.join("soma.py"),
                    fixed.as_bytes(),
                    vec![],
                )
                .unwrap()
                .unwrap();
                let edited = saved(
                    "soma-antes.py",
                    "def soma(a, b):\n    return a - b\n",
                    fixed,
                );
                let added = saved(
                    "notas-antes.md",
                    &notes(""),
                    &notes("- pagar a conta de luz\n"),
                );
                // Os arquivos de mentira já cumpriram o papel: as cópias ficaram.
                let _ = std::fs::remove_dir_all(&scratch);
                let at = |mut change: model::FileChange, id: &str, path: &str, undone: bool| {
                    change.tool_use_id = id.to_string();
                    change.path = path.to_string();
                    change.undone = undone;
                    change
                };
                let turn = |role, content, file_changes| Turn {
                    role,
                    content,
                    attachments: Vec::new(),
                    usage: None,
                    thinking_ms: None,
                    helper_traces: Vec::new(),
                    file_changes,
                };
                let call = |id: &str, name: &str, input: serde_json::Value| Block::ToolUse {
                    id: id.to_string(),
                    name: name.to_string(),
                    input,
                };
                let result = |id: &str, content: &str| Block::ToolResult {
                    tool_use_id: id.to_string(),
                    content: content.to_string(),
                    is_error: false,
                };
                conversation.messages.push(turn(
                    Role::User,
                    vec![Block::Text {
                        text: "Corrija o script soma.py: a soma está subtraindo e o dobro está \
                               somando."
                            .to_string(),
                    }],
                    Vec::new(),
                ));
                conversation.messages.push(turn(
                    Role::Assistant,
                    vec![
                        call("u1", "write_file", serde_json::json!({"path": "soma.py", "content": fixed})),
                        call("u2", "edit_file", serde_json::json!({"path": "soma.py", "old_string": "def soma(a, b):\n    return a - b", "new_string": "def soma(a, b):\n    return a + b"})),
                    ],
                    Vec::new(),
                ));
                conversation.messages.push(turn(
                    Role::User,
                    vec![
                        result("u1", "Arquivo criado `soma.py` (62 caracteres)."),
                        result("u2", "Arquivo `soma.py` atualizado."),
                    ],
                    vec![
                        at(
                            created,
                            "u1",
                            r"C:\Users\ana\projetos\calculadora\soma.py",
                            false,
                        ),
                        at(
                            edited,
                            "u2",
                            r"C:\Users\ana\projetos\calculadora\soma.py",
                            false,
                        ),
                    ],
                ));
                conversation.messages.push(turn(
                    Role::Assistant,
                    vec![Block::Text {
                        text: "Corrigi as duas funções em `soma.py`: `soma` agora soma e `dobro` \
                               multiplica por dois. Rodei os testes e passaram."
                            .to_string(),
                    }],
                    Vec::new(),
                ));
                conversation.messages.push(turn(
                    Role::User,
                    vec![Block::Text {
                        text: "Agora acrescente “pagar a conta de luz” nas minhas notas."
                            .to_string(),
                    }],
                    Vec::new(),
                ));
                conversation.messages.push(turn(
                    Role::Assistant,
                    vec![call(
                        "u3",
                        "edit_file",
                        serde_json::json!({"path": "notas.md"}),
                    )],
                    Vec::new(),
                ));
                conversation.messages.push(turn(
                    Role::User,
                    vec![result("u3", "Arquivo `notas.md` atualizado.")],
                    vec![at(added, "u3", r"C:\Users\ana\Documentos\notas.md", false)],
                ));
                conversation.refresh_title();
                app.current = Some(conversation);
                // Na segunda edição, o arquivo mudou depois: só resta restaurar.
                let blocked = app
                    .current
                    .as_ref()
                    .map(|conversation| conversation.messages[2].file_changes[1].id.clone())
                    .unwrap_or_default();
                app.blocked_changes.insert(blocked);
            }
            Ok("modelo" | "nivel" | "modo" | "ignorar") => {
                let which = std::env::var("GLM_DESKTOP_PREVIA").unwrap_or_default();
                if which == "ignorar" {
                    app.confirm_bypass = true;
                } else {
                    if which == "modelo" {
                        // Um modelo de outro serviço, para ver a seção dele.
                        app.cfg.other_models.push(preview_remote_model());
                    }
                    app.preview_menu = Some(which);
                }
            }
            // Artefatos, sem gastar tokens: uma conversa em que o assistente fez
            // um painel em HTML (duas versões) e um desenho em SVG, com o
            // painel aberto na pré-visualização.
            Ok("artefatos" | "artefatos-svg" | "artefatos-md") => {
                let dashboard = |accent: &str, lead: &str| {
                    format!(
                        r#"<!doctype html>
<html lang="pt-BR"><head><meta charset="utf-8"><title>Painel de vendas</title><style>
body {{ margin: 0; padding: 28px; font-family: "Segoe UI", system-ui, sans-serif; color: #1f1f1e; background: {lead}; }}
h1 {{ font-size: 20px; margin: 0 0 4px; }}
p {{ margin: 0 0 20px; color: #6b6a64; font-size: 13.5px; }}
.cards {{ display: grid; grid-template-columns: repeat(3, 1fr); gap: 12px; margin-bottom: 22px; }}
.card {{ background: #fff; border: 1px solid #e6e4dc; border-radius: 12px; padding: 14px 16px; }}
.card span {{ display: block; font-size: 12px; color: #6b6a64; margin-bottom: 6px; }}
.card strong {{ font-size: 22px; }}
.card em {{ font-style: normal; font-size: 12px; margin-left: 6px; color: #2f7d4f; }}
table {{ width: 100%; border-collapse: collapse; background: #fff; border: 1px solid #e6e4dc; border-radius: 12px; font-size: 13.5px; }}
th, td {{ text-align: left; padding: 9px 14px; border-bottom: 1px solid #efede6; }}
th {{ background: #f5f4ef; font-weight: 600; }}
tr:last-child td {{ border-bottom: 0; }}
.bar {{ height: 8px; background: #e6e4dc; border-radius: 4px; overflow: hidden; min-width: 90px; }}
.bar i {{ display: block; height: 100%; background: {accent}; }}
</style></head><body>
<h1>Painel de vendas</h1>
<p>Outubro a dezembro de 2026</p>
<div class="cards">
<div class="card"><span>Total</span><strong>R$ 620.450</strong><em>+21%</em></div>
<div class="card"><span>Pedidos</span><strong>1.284</strong><em>+9%</em></div>
<div class="card"><span>Ticket médio</span><strong>R$ 483</strong><em>+11%</em></div>
</div>
<table>
<tr><th>Mês</th><th>Vendas</th><th>Participação</th></tr>
<tr><td>Outubro</td><td>R$ 182.400</td><td><div class="bar"><i style="width:62%"></i></div></td></tr>
<tr><td>Novembro</td><td>R$ 201.150</td><td><div class="bar"><i style="width:68%"></i></div></td></tr>
<tr><td>Dezembro</td><td>R$ 236.900</td><td><div class="bar"><i style="width:100%"></i></div></td></tr>
</table>
</body></html>"#
                    )
                };
                let drawing = r##"<svg xmlns="http://www.w3.org/2000/svg" width="560" height="200" viewBox="0 0 560 200" font-family="Segoe UI, sans-serif" font-size="13">
<defs><marker id="seta" markerWidth="8" markerHeight="8" refX="7" refY="4" orient="auto"><path d="M0 0 L8 4 L0 8 z" fill="#8a8983"/></marker></defs>
<g fill="#fff" stroke="#c96a47" stroke-width="1.5">
<rect x="20" y="76" width="130" height="48" rx="10"/><rect x="215" y="76" width="130" height="48" rx="10"/><rect x="410" y="76" width="130" height="48" rx="10"/>
</g>
<g fill="#1f1f1e" text-anchor="middle"><text x="85" y="104">Pedido</text><text x="280" y="104">Aprovação</text><text x="475" y="104">Pagamento</text></g>
<g stroke="#8a8983" stroke-width="1.5" marker-end="url(#seta)"><line x1="150" y1="100" x2="208" y2="100"/><line x1="345" y1="100" x2="403" y2="100"/></g>
</svg>"##;
                let turn = |role, content| Turn {
                    role,
                    content,
                    attachments: Vec::new(),
                    usage: None,
                    thinking_ms: None,
                    helper_traces: Vec::new(),
                    file_changes: Vec::new(),
                };
                let call = |id: &str, input: serde_json::Value| Block::ToolUse {
                    id: id.to_string(),
                    name: artifacts::TOOL.to_string(),
                    input,
                };
                let result = |id: &str| Block::ToolResult {
                    tool_use_id: id.to_string(),
                    content:
                        "Artefato pronto. A pessoa o vê na pré-visualização ao lado da conversa."
                            .to_string(),
                    is_error: false,
                };
                let mut conversation = Conversation::new();
                conversation.messages.push(turn(
                    Role::User,
                    vec![Block::Text {
                        text: "Monte um painel com as vendas de outubro a dezembro: total, \
                               pedidos, ticket médio e a participação de cada mês."
                            .to_string(),
                    }],
                ));
                conversation.messages.push(turn(
                    Role::Assistant,
                    vec![call("u1", serde_json::json!({"id": "painel-vendas", "type": "text/html", "title": "Painel de vendas", "content": dashboard("#217a4b", "#f2f4ef")}))],
                ));
                conversation
                    .messages
                    .push(turn(Role::User, vec![result("u1")]));
                conversation.messages.push(turn(
                    Role::Assistant,
                    vec![Block::Text {
                        text: "Criei o **Painel de vendas** ao lado: três cartões com os totais \
                               e a participação de cada mês."
                            .to_string(),
                    }],
                ));
                conversation.messages.push(turn(
                    Role::User,
                    vec![Block::Text {
                        text: "Passe o tom para terracota, com fundo claro, e desenhe o fluxo \
                               de aprovação de um pedido."
                            .to_string(),
                    }],
                ));
                let report = r##"# Resumo do trimestre

O último trimestre de 2026 fechou **21% acima** do anterior, puxado por dezembro.

## O que pesou

- **Dezembro** responde por 38% do total, com a campanha de fim de ano.
- O **ticket médio** subiu de R$ 435 para R$ 483.
- Outubro foi o mês mais fraco, igual ao ano passado.

## Por mês

| Mês | Vendas | Pedidos |
|---|---:|---:|
| Outubro | R$ 182.400 | 371 |
| Novembro | R$ 201.150 | 412 |
| Dezembro | R$ 236.900 | 501 |

## Recomendações

1. Antecipar em duas semanas a próxima campanha.
2. Repetir o combo de dezembro, que teve o melhor ticket.

> Números consolidados em 02/01/2027.
"##;
                conversation.messages.push(turn(
                    Role::Assistant,
                    vec![
                        call("u2", serde_json::json!({"id": "painel-vendas", "type": "text/html", "title": "Painel de vendas", "content": dashboard("#c96a47", "#faf9f5")})),
                        call("u3", serde_json::json!({"id": "fluxo-aprovacao", "type": "image/svg+xml", "title": "Fluxo de aprovação", "content": drawing})),
                        call("u4", serde_json::json!({"id": "resumo-trimestre", "type": "text/markdown", "title": "Resumo do trimestre", "content": report})),
                    ],
                ));
                conversation.messages.push(turn(
                    Role::User,
                    vec![result("u2"), result("u3"), result("u4")],
                ));
                conversation.refresh_title();
                app.current = Some(conversation);
                // "artefatos" mostra o painel; "artefatos-svg" e "artefatos-md",
                // os outros dois tipos.
                let shown = match std::env::var("GLM_DESKTOP_PREVIA").as_deref() {
                    Ok("artefatos-svg") => "fluxo-aprovacao",
                    Ok("artefatos-md") => "resumo-trimestre",
                    _ => "painel-vendas",
                };
                app.artifact_open = Some(shown.to_string());
                app.browser_open = true;
                app.scroll_to_bottom = false;
            }
            Ok("config") => {
                // Mostra a janela com uma chave de exemplo, nunca a chave de verdade.
                app.open_settings();
                app.draft.api_key = "exemplo-de-chave-abcdef0123456789".to_string();
                app.show_api_key = true;
            }
            _ => {}
        }
        app
    }

    // ---------- Conversas ----------

    pub fn new_conversation(&mut self) {
        self.leave_current();
        self.current = Some(Conversation::new());
        self.banner = None;
        self.want_focus = true;
    }

    pub fn open_conversation(&mut self, id: &str) {
        if self.current.as_ref().map(|c| c.id.as_str()) == Some(id) {
            return;
        }
        self.leave_current();
        self.current = self.store.as_ref().and_then(|s| s.load(id));
        self.banner = None;
        self.scroll_to_bottom = true;
        self.want_focus = true;
    }

    /// Troca de conversa com uma execução rodando: a execução é cancelada, e o
    /// que ela já produziu é guardado quando o aviso de término chegar.
    fn leave_current(&mut self) {
        if self.busy {
            self.engine.cancel();
        }
        self.busy = false;
        self.live.clear();
        self.pending.clear();
        self.turn_started = None;
        self.retrying = None;
        // O que estava na fila era para a conversa anterior.
        self.queued.clear();
        // "Sempre nesta conversa" vale só até o fim dela.
        if let Ok(mut set) = self.always_allow.lock() {
            set.clear();
        }
        // O que não deu para desfazer depende dos arquivos de cada conversa.
        self.blocked_changes.clear();
        // A pré-visualização era de um artefato da conversa anterior.
        self.artifact_open = None;
        self.scroll_to_bottom = false;
    }

    pub fn delete_conversation(&mut self, id: &str) {
        if let Some(store) = &self.store {
            let _ = store.delete(id);
        }
        // As cópias dos arquivos que o assistente alterou nesta conversa não
        // servem mais para nada.
        if let Some(folder) = self.changes_dir(id) {
            let _ = std::fs::remove_dir_all(folder);
        }
        if self.current.as_ref().map(|c| c.id.as_str()) == Some(id) {
            self.leave_current();
            self.current = None;
        }
        self.refresh_list();
    }

    /// A pasta das cópias dos arquivos alterados numa conversa.
    fn changes_dir(&self, conversation: &str) -> Option<PathBuf> {
        changes::dir_for(&self.app_dir.join("changes"), conversation)
    }

    /// Devolve uma alteração do assistente ao que era antes. Com `force`,
    /// grava a versão anterior mesmo que o arquivo tenha mudado depois (o
    /// usuário já viu o aviso e pediu isso).
    fn undo_change(&mut self, id: &str, force: bool) {
        let Some(conversation) = self.current.as_mut() else {
            return;
        };
        let root = self.app_dir.join("changes");
        let outcome = changes::undo_in(conversation, &root, id, force);
        match outcome {
            changes::Undone::Done(message) => {
                self.blocked_changes.remove(id);
                self.save_current();
                self.banner = Some((message, false));
            }
            changes::Undone::ChangedAfter => {
                // A linha passa a oferecer só restaurar a versão anterior.
                self.blocked_changes.insert(id.to_string());
                self.banner = Some((changes::CHANGED_AFTER.to_string(), true));
            }
            changes::Undone::Failed(message) => self.banner = Some((message, true)),
        }
    }

    /// Fixa ou desfaz a fixação de uma conversa. As fixadas ficam no topo da
    /// lista, sem contar como atividade recente.
    pub fn toggle_pin(&mut self, id: &str) {
        let mut pinned = false;
        if let Some(store) = &self.store {
            let was = store
                .load(id)
                .map(|conversation| conversation.pinned)
                .unwrap_or(false);
            pinned = store.set_pinned(id, !was);
        }
        if pinned {
            if let Some(current) = &mut self.current {
                if current.id == id {
                    // A conversa aberta precisa saber, para não desfazer a
                    // fixação na próxima vez que for salva.
                    current.pinned = !current.pinned;
                }
            }
        }
        self.refresh_list();
    }

    pub fn refresh_list(&mut self) {
        self.conversations = self.store.as_ref().map(Store::list).unwrap_or_default();
    }

    pub fn save_current(&mut self) {
        if let (Some(current), Some(store)) = (&mut self.current, &self.store) {
            let _ = store.save(current);
        }
        self.refresh_list();
    }

    // ---------- Execução ----------

    fn start_run(&mut self, ctx: &egui::Context) {
        let Some(current) = &self.current else {
            return;
        };
        let (tx, rx): (Sender<Event>, Receiver<Event>) = std::sync::mpsc::channel();
        let skills_index = skills::index_prompt(&self.skills);
        // Sem pasta escolhida, vale a pasta do usuário: o assistente nunca fica
        // sem onde trabalhar, e continua lendo qualquer outra pasta.
        let workspace_path = self
            .cfg
            .workspace
            .clone()
            .unwrap_or_else(tools::default_workspace);
        let workspace: Option<&std::path::Path> = Some(workspace_path.as_path());
        // O teto de cada resposta: o limite escolhido, ou menos se a janela do
        // modelo já estiver perto de fechar com a conversa.
        let max_tokens = self.cfg.answer_limit(context::used(&current.messages));
        // O modelo em uso decide com quem o agente fala e por qual formato de
        // API: a Z.ai, um servidor local ou outro serviço de IA com a chave do
        // usuário. Modelos locais recebem o prompt em versão curta, porque têm
        // pouco contexto; só com as de arquivos, ficam fora do prompt o
        // navegador e as skills.
        let (client, system, tool_defs) = match self.cfg.other_model() {
            Some(model) => {
                let backend = match model.source {
                    // Claude e compatíveis: a mesma API Messages da Z.ai, mas
                    // sem o nível de raciocínio, que é um recurso da Z.ai.
                    Source::Anthropic => agent::Backend::Claude(Client::new(
                        &model.base_url,
                        &model.api_key,
                        &model.model,
                        max_tokens,
                    )),
                    Source::OpenAi => agent::Backend::OpenAi(openai::Client::new(
                        &model.base_url,
                        &model.api_key,
                        &model.model,
                        max_tokens,
                    )),
                    Source::Local => agent::Backend::OpenAi(
                        openai::Client::new(
                            &model.base_url,
                            &model.api_key,
                            &model.model,
                            max_tokens,
                        )
                        .local(model.context),
                    ),
                };
                let system = match (model.source.is_local(), model.tools) {
                    (_, ToolsMode::None) => agent::chat_prompt(),
                    (false, _) => agent::system_prompt(workspace, &skills_index, self.mode),
                    (true, ToolsMode::Files) => {
                        agent::compact_prompt(workspace, "", self.mode, false)
                    }
                    (true, ToolsMode::All) => {
                        agent::compact_prompt(workspace, &skills_index, self.mode, true)
                    }
                };
                (backend, system, tools::definitions_for(model.tools))
            }
            None => {
                let client = Client::new(
                    &self.cfg.base_url,
                    &self.cfg.api_key,
                    &self.cfg.model,
                    max_tokens,
                )
                .with_effort(self.cfg.effort());
                (
                    agent::Backend::Claude(client),
                    agent::system_prompt(workspace, &skills_index, self.mode),
                    tools::definitions(),
                )
            }
        };
        let tool_ctx = ToolContext {
            workspace: workspace_path.clone(),
            skills: self.skills.clone(),
            browser: Some(self.browser.clone()),
            mode: self.permission.clone(),
            // Cada gravação deixa cópia das duas versões, para o usuário
            // desfazer.
            changes: self.changes_dir(&current.id),
        };
        self.engine = agent::Engine::new();
        agent::spawn(Request {
            engine: self.engine.clone(),
            client,
            system,
            tool_defs,
            tool_ctx,
            history: current.messages.clone(),
            always_allow: self.always_allow.clone(),
            tx,
            egui: ctx.clone(),
        });
        self.rx = Some(rx);
        self.busy = true;
        self.turn_started = Some(Instant::now());
        self.retrying = None;
        self.live.clear();
        self.pending.clear();
        self.banner = None;
        self.run_on = Some(current.id.clone());
    }

    /// Envia o texto da caixa de entrada: como resposta a uma pergunta pendente,
    /// como uma nova mensagem ou, com o assistente ocupado, para a fila.
    pub fn submit(&mut self, ctx: &egui::Context) {
        let text = self.input.trim().to_string();

        // Responder a uma pergunta pendente sempre vale, mesmo com o assistente
        // ocupado: é justamente o que ele está esperando.
        if let Some(pending) = self
            .pending
            .iter()
            .position(|p| matches!(p, Pending::Question { .. }))
        {
            if text.is_empty() {
                return;
            }
            if let Pending::Question { id, question } = self.pending.remove(pending) {
                self.engine.respond(&id, &text);
                self.live.push(Item::Assistant {
                    text: format!("**Pergunta:** {question}"),
                    thinking: String::new(),
                    usage: None,
                    thinking_ms: None,
                });
                self.live.push(Item::User {
                    text: text.clone(),
                    attachments: Vec::new(),
                });
            }
            self.input.clear();
            self.want_focus = true;
            self.scroll_to_bottom = true;
            return;
        }

        if text.is_empty() && self.attachments.is_empty() {
            return;
        }

        if self.busy {
            // Enfileira: vai logo depois da resposta que está em andamento.
            self.queued.push_back(QueuedMessage {
                text,
                attachments: std::mem::take(&mut self.attachments),
            });
            self.input.clear();
            self.want_focus = true;
            self.scroll_to_bottom = true;
            return;
        }
        if !config::is_ready(&self.cfg) {
            self.open_settings();
            return;
        }
        if self.current.is_none() {
            self.current = Some(Conversation::new());
        }
        let Some(current) = self.current.as_mut() else {
            return;
        };
        // O que o usuário desfez e o modelo ainda não sabe vai com esta
        // mensagem, sem aparecer na conversa.
        let notices = changes::notices(current);

        let mut content: Vec<Block> = notices
            .into_iter()
            .map(|text| Block::Text { text })
            .collect();
        content.push(Block::Text { text });
        let mut names = Vec::new();
        for path in std::mem::take(&mut self.attachments) {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            self.thumbs.remove(&path);
            // Imagem vai inteira, para o modelo ver. Os outros arquivos vão
            // pelo texto que se extrai deles.
            let block = if crate::images::media_type(&path).is_some() {
                crate::images::block_for(&path).unwrap_or_else(|message| Block::Text {
                    text: format!("(O arquivo anexado {name} não pôde ser enviado: {message}.)"),
                })
            } else {
                let body = crate::extract::extract(&path)
                    .unwrap_or_else(|e| format!("Não foi possível ler o arquivo: {e}"));
                Block::Text {
                    text: format!("<arquivo_anexado nome=\"{name}\">\n{body}\n</arquivo_anexado>"),
                }
            };
            content.push(block);
            // O print colado já está na conversa: o arquivo temporário sai.
            if crate::images::is_pasted(&path) {
                let _ = std::fs::remove_file(&path);
            }
            names.push(name);
        }

        let first = current.messages.is_empty();
        current.messages.push(Turn {
            role: Role::User,
            content,
            attachments: names,
            usage: None,
            thinking_ms: None,
            helper_traces: Vec::new(),
            file_changes: Vec::new(),
        });
        if first {
            current.refresh_title();
        }
        current.updated_at = model::now_secs();
        self.save_current();

        self.input.clear();
        self.want_focus = true;
        self.scroll_to_bottom = true;
        self.start_run(ctx);
    }

    /// Troca o modo de permissão: vale para a próxima execução e, no que
    /// ainda não rodou, para a que estiver em andamento.
    pub fn set_mode(&mut self, mode: agent::PermissionMode) {
        self.mode = mode;
        self.permission.set(mode);
    }

    pub fn cancel_run(&mut self) {
        if self.busy {
            self.engine.cancel();
            // Cede o lugar ao aviso de "Parando…".
            self.retrying = None;
        }
    }

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::ResponseStarted => {
                chat_view::start_response(&mut self.live);
                self.turn_started = Some(Instant::now());
                self.retrying = None;
            }
            Event::Retry {
                attempt,
                of,
                drop_text,
                drop_thinking,
            } => {
                chat_view::rewind(&mut self.live, drop_text, drop_thinking);
                self.retrying = Some((attempt, of));
            }
            Event::Text(delta) => {
                if let Item::Assistant { text, .. } = chat_view::push_text_target(&mut self.live) {
                    text.push_str(&delta);
                }
                self.retrying = None;
                self.scroll_to_bottom = true;
            }
            Event::Thinking(delta) => {
                if let Item::Assistant { thinking, .. } =
                    chat_view::push_text_target(&mut self.live)
                {
                    thinking.push_str(&delta);
                }
                self.retrying = None;
                self.scroll_to_bottom = true;
            }
            Event::ToolStarted { id, name, input } => {
                let summary = tools::summarize(&name, &input);
                self.retrying = None;
                // A linha de uma delegação acompanha o auxiliar passo a passo.
                let delegated = name == helper::TOOL;
                // Artefato: a linha diz se cria ou atualiza, conforme o que a
                // conversa já tem.
                self.refresh_artifacts();
                let summary = if name == artifacts::TOOL {
                    match artifacts::parse(&id, &input).ok() {
                        Some(created) => {
                            let first = !self
                                .artifacts
                                .iter()
                                .any(|artifact| artifact.id == created.id);
                            chat_view::artifact_summary(&input, first)
                        }
                        None => summary,
                    }
                } else {
                    summary
                };
                self.live.push(Item::Tool {
                    id,
                    name,
                    summary,
                    input,
                    output: None,
                    is_error: false,
                    helper: delegated.then(HelperView::default),
                    change: None,
                });
                self.scroll_to_bottom = true;
            }
            Event::HelperStep {
                id,
                name,
                input,
                output,
                is_error,
            } => match output {
                // Sem saída, o auxiliar acabou de começar a usar a ferramenta.
                None => {
                    chat_view::helper_begin(&mut self.live, &id, tools::summarize(&name, &input))
                }
                Some(_) => chat_view::helper_end(&mut self.live, &id, is_error),
            },
            Event::HelperFinished {
                id,
                elapsed_ms,
                tokens,
            } => chat_view::helper_finished(&mut self.live, &id, elapsed_ms, tokens),
            Event::ToolFinished {
                id,
                output,
                is_error,
                change,
            } => {
                chat_view::finish_tool(&mut self.live, &id, &output, is_error, change);
                // Artefato criado: entra na lista da conversa e abre na
                // pré-visualização ao lado.
                let running_here = self.run_on.is_some()
                    && self.run_on.as_deref() == self.current.as_ref().map(|c| c.id.as_str());
                if !is_error && running_here {
                    let created = chat_view::tool_input(&self.live, &id, artifacts::TOOL)
                        .and_then(|input| artifacts::parse(&id, &input).ok());
                    if let Some(created) = created {
                        let shown = created.id.clone();
                        artifacts::add(&mut self.artifacts, &created, &id);
                        self.artifact_open = Some(shown.clone());
                        self.artifact_version.remove(&shown);
                        self.browser_open = true;
                    }
                }
            }
            Event::ApprovalRequested { id, summary, .. } => {
                self.pending.push(Pending::Approval { id, summary });
                self.scroll_to_bottom = true;
            }
            Event::QuestionAsked { id, question } => {
                self.pending.push(Pending::Question { id, question });
                self.scroll_to_bottom = true;
                self.want_focus = true;
            }
            Event::Finished {
                appended,
                cancelled,
                notice,
            } => self.finish(appended, cancelled, notice),
            Event::Failed(message) => {
                self.busy = false;
                self.live.clear();
                self.pending.clear();
                self.turn_started = None;
                self.retrying = None;
                // Depois de um erro não manda o que estava na fila: o usuário
                // decide se quer tentar de novo.
                self.send_queued = false;
                // O que a execução criou até aqui não entrou na conversa: a
                // lista de artefatos volta a sair do histórico.
                self.artifacts_from = (String::new(), usize::MAX);
                if self.artifact_open.is_some() {
                    self.refresh_artifacts();
                }
                // Quando o erro é de tamanho, diz o que fazer, sem esconder o
                // que o servidor informou.
                self.banner = Some((
                    if context::says_overflow(&message) {
                        format!(
                            "Esta conversa passou do tamanho que o modelo aceita. Comece uma \
                             conversa nova e leve um resumo. ({message})"
                        )
                    } else {
                        message
                    },
                    true,
                ));
            }
        }
    }

    fn finish(&mut self, appended: Vec<Turn>, cancelled: bool, notice: Option<String>) {
        let run_on = self.run_on.take();
        let same =
            run_on.is_some() && self.current.as_ref().map(|c| c.id.as_str()) == run_on.as_deref();
        if !same {
            // O usuário trocou de conversa: guarda o que foi produzido na conversa original.
            if let (Some(id), Some(store)) = (run_on.as_deref(), self.store.as_ref()) {
                if let Some(mut conversation) = store.load(id) {
                    conversation.messages.extend(appended);
                    let _ = store.save(&conversation);
                }
            }
            self.refresh_list();
            self.queued.clear();
            // Os artefatos mostrados até aqui eram da outra conversa.
            self.artifacts_from = (String::new(), usize::MAX);
            self.refresh_artifacts();
            return;
        }
        if let Some(current) = &mut self.current {
            current.messages.extend(appended);
        }
        self.busy = false;
        self.live.clear();
        self.pending.clear();
        self.turn_started = None;
        self.retrying = None;
        self.save_current();
        self.banner = if let Some(notice) = notice {
            Some((notice, false))
        } else if cancelled {
            Some(("Interrompido.".to_string(), false))
        } else {
            None
        };
        self.scroll_to_bottom = true;
        self.want_focus = true;
        self.usage_dirty = true;
        // Se algo foi enfileirado, parte em seguida, a não ser que o usuário
        // tenha interrompido. (Um erro chega logo depois e cancela o envio.)
        self.send_queued = !cancelled;
    }

    /// Janela de contexto do modelo em uso, em tokens, quando se sabe.
    pub fn context_window(&self) -> Option<u64> {
        match self.cfg.other_model() {
            // Modelos locais: o limite que o aplicativo pede ao servidor.
            Some(local) => Some(u64::from(local.context)),
            None => self.cfg.context_window(),
        }
    }

    /// Aviso de contexto da conversa aberta: aparece quando já faltam 15% ou
    /// menos da janela do modelo em uso. `None` enquanto há folga, ou enquanto
    /// não se sabe o tamanho da janela ou da conversa.
    pub fn context_warning(&self) -> Option<context::Warning> {
        context::warning(self.context_window()?, &self.current.as_ref()?.messages)
    }

    /// Manda a próxima mensagem da fila, se houver.
    fn send_next_queued(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        if let Some(next) = self.queued.pop_front() {
            self.input = next.text;
            self.attachments = next.attachments;
            self.submit(ctx);
        }
    }

    /// Busca o uso do plano em outra thread; o resultado chega por `usage_rx`.
    /// O plano é da Z.ai, então só existe com a chave dela configurada.
    pub fn refresh_usage(&mut self, ctx: &egui::Context) {
        if !self.cfg.cloud_ready() || self.usage_in_flight.load(Ordering::Relaxed) {
            return;
        }
        self.usage_in_flight.store(true, Ordering::Relaxed);
        self.last_usage_fetch = Some(Instant::now());
        let (tx, rx) = std::sync::mpsc::channel();
        self.usage_rx = Some(rx);
        let base_url = self.cfg.base_url.clone();
        let api_key = self.cfg.api_key.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = usage::fetch(&base_url, &api_key);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    /// Recebe o resultado da busca do uso e decide quando buscar de novo: na
    /// abertura, depois de cada resposta, a cada 10 minutos e, com o cartão
    /// aberto, a cada 2 minutos.
    fn tick_usage(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.usage_rx {
            if let Ok(result) = rx.try_recv() {
                self.usage_in_flight.store(false, Ordering::Relaxed);
                match result {
                    Ok(report) => {
                        self.usage = Some(report);
                        self.usage_error = None;
                    }
                    Err(error) => self.usage_error = Some(error),
                }
                ctx.request_repaint();
            }
        }
        if self.usage_in_flight.load(Ordering::Relaxed) || !self.cfg.cloud_ready() {
            return;
        }
        let elapsed = self
            .last_usage_fetch
            .map_or(Duration::MAX, |at| at.elapsed());
        let periodic = if self.show_usage {
            elapsed > Duration::from_secs(120)
        } else {
            elapsed > Duration::from_secs(600)
        };
        let never = self.usage.is_none() && self.usage_error.is_none();
        if self.usage_dirty || periodic || never {
            self.usage_dirty = false;
            self.refresh_usage(ctx);
        }
    }

    /// Recebe os eventos da thread do agente. Roda também com a janela em segundo plano.
    fn drain_events(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.rx.take() else {
            return;
        };
        let mut handled = false;
        while let Ok(event) = rx.try_recv() {
            handled = true;
            self.handle_event(event);
        }
        self.rx = Some(rx);
        if handled {
            ctx.request_repaint();
        }
    }

    fn collect_dropped(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx
            .input(|i| i.raw.dropped_files.clone())
            .into_iter()
            .map(|file| file.path().to_path_buf())
            .collect();
        if dropped.is_empty() {
            return;
        }
        for path in dropped {
            self.attach_file(path);
        }
    }

    /// Um arquivo arrastado ou escolhido vira anexo, se ainda não é.
    pub fn attach_file(&mut self, path: PathBuf) {
        if !self.attachments.contains(&path) {
            self.attachments.push(path);
        }
    }

    /// Imagem colada com Ctrl+V vira um anexo da mensagem.
    fn collect_pasted(&mut self, ctx: &egui::Context) {
        let pasted: Vec<Arc<egui::ColorImage>> = ctx.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::PasteImage(image) => Some(image.clone()),
                    _ => None,
                })
                .collect()
        });
        for image in &pasted {
            self.attach_pasted(image);
        }
    }

    /// Uma imagem da área de transferência vira um anexo da mensagem. Devolve
    /// se deu certo.
    pub fn attach_pasted(&mut self, image: &egui::ColorImage) -> bool {
        match crate::images::save_pasted(image) {
            Ok(path) => {
                self.attach_file(path);
                self.want_focus = true;
                true
            }
            Err(message) => {
                self.banner = Some((
                    format!("Não consegui guardar a imagem colada: {message}"),
                    true,
                ));
                false
            }
        }
    }

    /// A miniatura de um anexo que é imagem PNG, carregada uma só vez.
    pub fn thumbnail(
        &mut self,
        ctx: &egui::Context,
        path: &std::path::Path,
    ) -> Option<egui::TextureHandle> {
        if let Some(handle) = self.thumbs.get(path) {
            return Some(handle.clone());
        }
        let image = crate::images::thumbnail(path)?;
        let handle = ctx.load_texture(
            format!("anexo-{}", path.display()),
            image,
            egui::TextureOptions::LINEAR,
        );
        self.thumbs.insert(path.to_path_buf(), handle.clone());
        Some(handle)
    }
}

/// Modo de teste: um modelo de outro serviço de mentira, para conferir como
/// ele aparece na janela "Outras IAs" e no menu Modelo.
#[cfg(debug_assertions)]
fn preview_remote_model() -> crate::config::ExtraModel {
    crate::config::ExtraModel {
        id: "previa5".to_string(),
        label: "Claude Opus 4.6".to_string(),
        base_url: "https://api.anthropic.com".to_string(),
        model: "claude-opus-4-6".to_string(),
        api_key: String::new(),
        tools: ToolsMode::All,
        context: 200_000,
        source: Source::Anthropic,
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        if self.send_queued {
            self.send_queued = false;
            self.send_next_queued(ctx);
        }
        self.collect_dropped(ctx);
        self.collect_pasted(ctx);
        self.tick_usage(ctx);
        self.tick_local(ctx);
        self.tick_other(ctx);
        // O navegador embutido só trabalha nesta thread.
        self.refresh_artifacts();
        #[cfg(windows)]
        self.tick_browser(ctx);
        #[cfg(windows)]
        self.tick_preview(ctx);
        #[cfg(not(windows))]
        while let Ok((_, reply)) = self.browser_rx.try_recv() {
            let _ = reply.send(Err(
                "O navegador embutido só existe na versão para Windows.".to_string(),
            ));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let wants_focus = self.want_focus;
        self.draw(ui, frame);
        // Depois de clicar dentro do navegador embutido, o teclado fica preso
        // nele. Qualquer clique na interface devolve o teclado à janela, e o
        // mesmo vale quando a interface pede o foco para o campo de mensagem.
        #[cfg(windows)]
        {
            let clicked = ui.ctx().input(|input| input.pointer.any_pressed());
            if clicked || wants_focus {
                browser::focus_window(self.window, !clicked);
            }
        }
    }
}

/// Ajuda para os testes da interface: roda um quadro da tela com eventos de
/// ponteiro, para conferir hover e clique sem precisar do mouse de verdade.
#[cfg(test)]
pub(crate) mod test_ui {
    /// Roda um quadro com os eventos dados e devolve o que `draw` devolver.
    pub fn pass<R>(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        draw: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        pass_sized(ctx, egui::vec2(400.0, 300.0), events, draw)
    }

    /// O mesmo, numa tela do tamanho dado, para partes que precisam de mais
    /// espaço, como um painel inteiro.
    pub fn pass_sized<R>(
        ctx: &egui::Context,
        screen: egui::Vec2,
        events: Vec<egui::Event>,
        draw: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        let mut result = None;
        let mut draw = Some(draw);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
                events,
                ..Default::default()
            },
            |ui| {
                if let Some(draw) = draw.take() {
                    result = Some(draw(ui));
                }
            },
        );
        // Ninguém pinta este quadro; as texturas das fontes ficam sem aplicar.
        output.textures_delta.clear();
        result.expect("o quadro roda")
    }

    /// Move o ponteiro para `pos`.
    pub fn move_to(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerMoved(pos)]
    }

    /// Os eventos de um clique em `pos`: mover, pressionar e soltar.
    pub fn tap(pos: egui::Pos2) -> Vec<egui::Event> {
        let mut events = move_to(pos);
        events.extend(press(pos));
        events.extend(release(pos));
        events
    }

    /// Pressiona o botão principal em `pos`.
    pub fn press(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    /// Solta o botão principal em `pos`.
    pub fn release(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    /// Clica em `pos`, num quadro só, e devolve a resposta de `draw` nesse
    /// quadro.
    pub fn click<R>(ctx: &egui::Context, pos: egui::Pos2, draw: impl Fn(&mut egui::Ui) -> R) -> R {
        let mut events = move_to(pos);
        events.extend(press(pos));
        events.extend(release(pos));
        pass(ctx, events, draw)
    }
}
