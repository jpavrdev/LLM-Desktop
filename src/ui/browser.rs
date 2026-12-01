//! Navegador embutido no painel da direita: um WebView2 do Windows ocupando um
//! retângulo da janela, com a barra de endereço desenhada pelo egui.
//!
//! O WebView2 só responde na thread da interface, que é a do laço de mensagens.
//! Por isso tudo aqui avança em `tick`, chamado a cada ciclo, e as respostas
//! chegam por callbacks que pedem um novo quadro. Nada bloqueia a thread.

use super::preview::State as PreviewState;
use super::{icons, theme, App};
use crate::artifacts::Kind;
use crate::browser::{self, Command, Envelope, Reply};
use egui::{pos2, vec2, CursorIcon, Key, Rect, Sense, Stroke, StrokeKind, Ui};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    ExecuteScriptCompletedHandler, HistoryChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, SourceChangedEventHandler,
};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_POINTER, HWND, RECT};

/// Tempo máximo para o navegador iniciar e para uma página carregar.
const START_TIMEOUT: Duration = Duration::from_secs(20);
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);

/// O que a página está fazendo, para a barra de endereço e para o agente.
#[derive(Default)]
struct Page {
    url: String,
    title: String,
    loading: bool,
    can_back: bool,
    can_forward: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Starting,
    Ready,
    Failed(String),
}

pub struct View {
    state: State,
    page: Rc<RefCell<Page>>,
    environment: Rc<RefCell<Option<Result<ICoreWebView2Environment, String>>>>,
    created: Rc<RefCell<Option<Result<ICoreWebView2Controller, String>>>>,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    ctx: egui::Context,
    hwnd: HWND,
    /// Comandos esperando a página terminar de carregar.
    waiting: VecDeque<(Command, Reply, Instant)>,
    /// Comandos que chegaram antes de o navegador ficar pronto.
    inbox: VecDeque<(Command, Reply, Instant)>,
    bounds: Option<RECT>,
    started: Instant,
    /// Teste dos scripts numa página de mentira (variável
    /// GLM_DESKTOP_BROWSER_TESTE), só na versão de teste.
    #[cfg(debug_assertions)]
    test: Option<SelfTest>,
}

/// Página com um link e um formulário para o teste dos scripts.
#[cfg(debug_assertions)]
const TEST_PAGE: &str = "data:text/html;charset=utf-8,";

#[cfg(debug_assertions)]
fn test_page_url() -> String {
    let html = "<!doctype html><html><head><meta charset=utf-8><title>Pagina de teste</title></head><body>\
<h1 id=t>Antes</h1>\
<a href=#um id=l1 onclick=\"document.getElementById('t').textContent='Clicou'\">Primeiro link</a>\
<form onsubmit=\"document.getElementById('t').textContent='Enviado '+this.q.value; return false\">\
<input name=q placeholder=Busca></form></body></html>";
    format!("{TEST_PAGE}{}", browser::percent_encode(html))
}

/// Estado do teste dos scripts: um comando por passo, cada um disparado quando
/// a resposta do anterior chega.
#[cfg(debug_assertions)]
struct SelfTest {
    step: usize,
    issued: bool,
    log: String,
    output: std::path::PathBuf,
    tx: crate::browser::Reply,
    rx: std::sync::mpsc::Receiver<Result<String, String>>,
}

#[cfg(debug_assertions)]
impl SelfTest {
    /// Só existe quando a variável de ambiente aponta um arquivo de saída.
    fn from_env() -> Option<SelfTest> {
        let output = std::env::var_os("GLM_DESKTOP_BROWSER_TESTE")?;
        let (tx, rx) = std::sync::mpsc::sync_channel(8);
        Some(SelfTest {
            step: 0,
            issued: false,
            log: String::new(),
            output: std::path::PathBuf::from(output),
            tx,
            rx,
        })
    }
}

/// Texto terminado em nulo, como as funções do Windows esperam.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn navigate(webview: &ICoreWebView2, url: &str) -> windows::core::Result<()> {
    let address = wide(url);
    unsafe { webview.Navigate(PCWSTR::from_raw(address.as_ptr())) }
}

impl View {
    /// Começa a criar o navegador. A criação é em duas etapas assíncronas; `tick`
    /// conduz as duas.
    pub fn start(hwnd: HWND, ctx: egui::Context, data_folder: &std::path::Path) -> View {
        let environment = Rc::new(RefCell::new(None));
        let slot = environment.clone();
        let notify = ctx.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |status, environment| {
                *slot.borrow_mut() = Some(
                    status
                        .and_then(|()| {
                            environment.ok_or_else(|| windows::core::Error::from(E_POINTER))
                        })
                        .map_err(|error| error.to_string()),
                );
                notify.request_repaint();
                Ok(())
            },
        ));
        let options: ICoreWebView2EnvironmentOptions =
            CoreWebView2EnvironmentOptions::default().into();
        unsafe {
            let _ = options.SetLanguage(w!("pt-BR"));
        }
        let folder = wide(&data_folder.to_string_lossy());
        let outcome = unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR::from_raw(folder.as_ptr()),
                &options,
                &handler,
            )
        };
        let state = match outcome {
            Ok(()) => State::Starting,
            Err(error) => State::Failed(format!(
                "Não consegui iniciar o navegador embutido: {error}"
            )),
        };
        View {
            state,
            page: Rc::new(RefCell::new(Page::default())),
            environment,
            created: Rc::new(RefCell::new(None)),
            controller: None,
            webview: None,
            ctx,
            hwnd,
            waiting: VecDeque::new(),
            inbox: VecDeque::new(),
            bounds: None,
            started: Instant::now(),
            #[cfg(debug_assertions)]
            test: SelfTest::from_env(),
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn address(&self) -> String {
        self.page.borrow().url.clone()
    }

    pub fn title(&self) -> String {
        self.page.borrow().title.clone()
    }

    pub fn can_go_back(&self) -> bool {
        self.page.borrow().can_back
    }

    pub fn can_go_forward(&self) -> bool {
        self.page.borrow().can_forward
    }

    pub fn is_loading(&self) -> bool {
        self.page.borrow().loading
    }

    /// Recebe os comandos novos do agente e dá andamento nos que estavam esperando.
    pub fn tick(&mut self, queue: &mut VecDeque<Envelope>) {
        self.advance();
        while let Some((command, reply)) = queue.pop_front() {
            self.inbox.push_back((command, reply, Instant::now()));
        }
        if self.state == State::Ready {
            // Cada comando cru passa por `handle`, que é quem sabe se ele roda
            // já ou só depois a página carregar.
            while let Some((command, reply, _)) = self.inbox.pop_front() {
                self.handle(command, reply);
            }
        }
        self.settle();
        #[cfg(debug_assertions)]
        self.run_self_test();
    }

    /// Teste dos scripts: abre a página de teste, lê, clica no primeiro link,
    /// digita no primeiro campo e envia, relendo a página entre um passo e outro.
    /// O resultado vai para o arquivo da variável GLM_DESKTOP_BROWSER_TESTE.
    #[cfg(debug_assertions)]
    fn run_self_test(&mut self) {
        if self.state != State::Ready {
            return;
        }
        let Some(test) = &mut self.test else {
            return;
        };
        while let Ok(result) = test.rx.try_recv() {
            let text = result.unwrap_or_else(|error| format!("ERRO: {error}"));
            test.log
                .push_str(&format!("--- passo {} ---\n{text}\n", test.step));
            test.step += 1;
            test.issued = false;
        }
        if test.issued {
            return;
        }
        let command = match test.step {
            0 => Command::Open {
                url: test_page_url(),
            },
            1 => Command::Click {
                target: browser::Target {
                    index: Some(0),
                    ..Default::default()
                },
            },
            2 => Command::Read,
            3 => Command::Type {
                target: browser::Target {
                    text: Some("busca".to_string()),
                    ..Default::default()
                },
                text: "ola".to_string(),
                submit: true,
            },
            4 => Command::Read,
            _ => {
                let log = std::mem::take(&mut test.log);
                if let Some(parent) = test.output.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&test.output, log);
                self.test = None;
                return;
            }
        };
        test.issued = true;
        let reply = test.tx.clone();
        self.handle(command, reply);
    }

    /// Conduz a criação: ambiente, depois controlador, depois os eventos da página.
    fn advance(&mut self) {
        if self.state != State::Starting {
            return;
        }
        if self.controller.is_none() {
            // O resultado é tirado da célula antes de agir, para não segurar o
            // empréstimo enquanto `self` é usado de novo.
            let environment = self.environment.borrow_mut().take();
            if let Some(result) = environment {
                match result {
                    Ok(environment) => {
                        let slot = self.created.clone();
                        let notify = self.ctx.clone();
                        let handler = CreateCoreWebView2ControllerCompletedHandler::create(
                            Box::new(move |status, controller| {
                                *slot.borrow_mut() = Some(
                                    status
                                        .and_then(|()| {
                                            controller.ok_or_else(|| {
                                                windows::core::Error::from(E_POINTER)
                                            })
                                        })
                                        .map_err(|error| error.to_string()),
                                );
                                notify.request_repaint();
                                Ok(())
                            }),
                        );
                        if let Err(error) =
                            unsafe { environment.CreateCoreWebView2Controller(self.hwnd, &handler) }
                        {
                            self.fail(format!("Não consegui abrir o navegador embutido: {error}"));
                            return;
                        }
                    }
                    Err(error) => {
                        self.fail(error);
                        return;
                    }
                }
            }
            let created = self.created.borrow_mut().take();
            if let Some(result) = created {
                match result {
                    Ok(controller) => self.attach(controller),
                    Err(error) => self.fail(error),
                }
            }
        }
        if self.state == State::Starting && self.started.elapsed() > START_TIMEOUT {
            self.fail("O navegador embutido demorou demais para iniciar.".to_string());
        }
    }

    /// Liga os eventos da página e mostra a página inicial.
    fn attach(&mut self, controller: ICoreWebView2Controller) {
        let webview = match unsafe { controller.CoreWebView2() } {
            Ok(webview) => webview,
            Err(error) => {
                self.fail(format!("Não consegui abrir o navegador embutido: {error}"));
                return;
            }
        };
        let page = self.page.clone();
        let notify = self.ctx.clone();
        let mut token = 0i64;
        let wired = (|| -> windows::core::Result<()> {
            unsafe {
                let shared = page.clone();
                let repaint = notify.clone();
                webview.add_NavigationStarting(
                    &NavigationStartingEventHandler::create(Box::new(move |_sender, _args| {
                        shared.borrow_mut().loading = true;
                        repaint.request_repaint();
                        Ok(())
                    })),
                    &mut token,
                )?;
                let shared = page.clone();
                let repaint = notify.clone();
                webview.add_NavigationCompleted(
                    &NavigationCompletedEventHandler::create(Box::new(move |sender, _args| {
                        let mut back = windows::core::BOOL(0);
                        let mut forward = windows::core::BOOL(0);
                        if let Some(sender) = &sender {
                            let _ = sender.CanGoBack(&mut back);
                            let _ = sender.CanGoForward(&mut forward);
                        }
                        let mut shared = shared.borrow_mut();
                        shared.loading = false;
                        shared.can_back = back.as_bool();
                        shared.can_forward = forward.as_bool();
                        repaint.request_repaint();
                        Ok(())
                    })),
                    &mut token,
                )?;
                let shared = page.clone();
                let repaint = notify.clone();
                webview.add_SourceChanged(
                    &SourceChangedEventHandler::create(Box::new(move |sender, _args| {
                        if let Some(sender) = &sender {
                            let mut uri = PWSTR::null();
                            if sender.Source(&mut uri).is_ok() {
                                shared.borrow_mut().url = take_pwstr(uri);
                            }
                        }
                        repaint.request_repaint();
                        Ok(())
                    })),
                    &mut token,
                )?;
                let shared = page.clone();
                let repaint = notify.clone();
                webview.add_HistoryChanged(
                    &HistoryChangedEventHandler::create(Box::new(move |sender, _args| {
                        let mut back = windows::core::BOOL(0);
                        let mut forward = windows::core::BOOL(0);
                        if let Some(sender) = &sender {
                            let _ = sender.CanGoBack(&mut back);
                            let _ = sender.CanGoForward(&mut forward);
                        }
                        let mut shared = shared.borrow_mut();
                        shared.can_back = back.as_bool();
                        shared.can_forward = forward.as_bool();
                        repaint.request_repaint();
                        Ok(())
                    })),
                    &mut token,
                )?;
                let shared = page.clone();
                let repaint = notify.clone();
                webview.add_DocumentTitleChanged(
                    &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _args| {
                        if let Some(sender) = &sender {
                            let mut title = PWSTR::null();
                            if sender.DocumentTitle(&mut title).is_ok() {
                                shared.borrow_mut().title = take_pwstr(title);
                            }
                        }
                        repaint.request_repaint();
                        Ok(())
                    })),
                    &mut token,
                )?;
                // Links que pediriam uma janela nova abrem na mesma página.
                let shared = page.clone();
                let repaint = notify.clone();
                webview.add_NewWindowRequested(
                    &NewWindowRequestedEventHandler::create(Box::new(move |sender, args| {
                        if let (Some(webview), Some(args)) = (sender, args) {
                            let mut uri = PWSTR::null();
                            if args.Uri(&mut uri).is_ok() {
                                let url = take_pwstr(uri);
                                let _ = args.SetHandled(true);
                                shared.borrow_mut().loading = true;
                                let _ = navigate(&webview, &url);
                            }
                        }
                        repaint.request_repaint();
                        Ok(())
                    })),
                    &mut token,
                )?;
                // Páginas não recebem permissões (câmera, localização, notificações).
                webview.add_PermissionRequested(
                    &PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
                        if let Some(args) = args {
                            let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            Ok(())
        })();
        if let Err(error) = wired {
            self.fail(format!(
                "Não consegui configurar o navegador embutido: {error}"
            ));
            return;
        }

        let start = wide(START_PAGE);
        unsafe {
            let _ = controller.SetIsVisible(false);
            let _ = webview.NavigateToString(PCWSTR::from_raw(start.as_ptr()));
        }
        self.page.borrow_mut().url = "about:blank".to_string();
        self.controller = Some(controller);
        self.webview = Some(webview);
        self.state = State::Ready;
    }

    fn fail(&mut self, message: String) {
        self.state = State::Failed(message.clone());
        let unanswered = self.inbox.drain(..).chain(self.waiting.drain(..));
        for (_, reply, _) in unanswered {
            let _ = reply.send(Err(format!(
                "O navegador embutido não pôde ser usado: {message}"
            )));
        }
        if let Some(controller) = &self.controller {
            unsafe {
                let _ = controller.SetIsVisible(false);
            }
        }
    }

    /// Decide se o comando roda já ou depois a página carregar.
    fn handle(&mut self, command: Command, reply: Reply) {
        match &command {
            Command::Open { url } => {
                self.navigate(url);
                // A resposta do comando é a página já carregada.
                self.waiting
                    .push_back((Command::Read, reply, Instant::now()));
            }
            Command::Back => {
                if !self.page.borrow().can_back {
                    let _ = reply.send(Err("Não há página anterior.".to_string()));
                } else {
                    self.go_back();
                    self.waiting
                        .push_back((Command::Read, reply, Instant::now()));
                }
            }
            _ if self.page.borrow().loading => {
                self.waiting.push_back((command, reply, Instant::now()))
            }
            _ => self.execute(&command, reply),
        }
    }

    /// Executa os comandos que estavam esperando a página, e desiste dos que
    /// esperaram demais.
    fn settle(&mut self) {
        loop {
            let Some(since) = self.waiting.front().map(|(_, _, since)| *since) else {
                break;
            };
            if since.elapsed() > LOAD_TIMEOUT {
                if let Some((_, reply, _)) = self.waiting.pop_front() {
                    let _ = reply.send(Err("A página demorou demais para carregar.".to_string()));
                }
                continue;
            }
            if self.page.borrow().loading {
                break;
            }
            let Some((command, reply, _)) = self.waiting.pop_front() else {
                break;
            };
            self.execute(&command, reply);
        }
    }

    fn execute(&mut self, command: &Command, reply: Reply) {
        let (script, format): (String, fn(&str) -> Result<String, String>) = match command {
            Command::Read => (browser::read_script(), browser::format_read),
            Command::Click { target } => (browser::click_script(target), browser::format_action),
            Command::Type {
                target,
                text,
                submit,
            } => (
                browser::type_script(target, text, *submit),
                browser::format_action,
            ),
            Command::Open { .. } | Command::Back => {
                let _ = reply.send(Err(
                    "Esse comando só roda depois de a página carregar.".to_string()
                ));
                return;
            }
        };
        self.run_script(script, format, reply);
    }

    /// Roda um script na página e devolve ao agente o texto formatado, quando o
    /// WebView2 responder.
    fn run_script(&self, script: String, format: fn(&str) -> Result<String, String>, reply: Reply) {
        let Some(webview) = self.webview.clone() else {
            let _ = reply.send(Err("O navegador ainda está iniciando.".to_string()));
            return;
        };
        let notify = self.ctx.clone();
        // O canal de resposta fica numa célula: quem responder primeiro leva,
        // seja o callback do WebView2 ou a falha logo abaixo.
        let slot = Rc::new(RefCell::new(Some(reply)));
        let for_callback = slot.clone();
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |status, result| {
            let answer = status
                .map_err(|error| format!("A página não aceitou o comando: {error}"))
                .and_then(|()| format(&result));
            if let Some(reply) = for_callback.borrow_mut().take() {
                let _ = reply.send(answer);
            }
            notify.request_repaint();
            Ok(())
        }));
        let script = wide(&script);
        if let Err(error) =
            unsafe { webview.ExecuteScript(PCWSTR::from_raw(script.as_ptr()), &handler) }
        {
            if let Some(reply) = slot.borrow_mut().take() {
                let _ = reply.send(Err(format!(
                    "Não consegui executar o comando na página: {error}"
                )));
            }
        }
    }

    pub fn navigate(&self, url: &str) {
        if let Some(webview) = &self.webview {
            self.page.borrow_mut().loading = true;
            let _ = navigate(webview, url);
        }
    }

    pub fn go_back(&self) {
        if let Some(webview) = &self.webview {
            self.page.borrow_mut().loading = true;
            let _ = unsafe { webview.GoBack() };
        }
    }

    pub fn go_forward(&self) {
        if let Some(webview) = &self.webview {
            self.page.borrow_mut().loading = true;
            let _ = unsafe { webview.GoForward() };
        }
    }

    pub fn reload(&self) {
        if let Some(webview) = &self.webview {
            self.page.borrow_mut().loading = true;
            let _ = unsafe { webview.Reload() };
        }
    }

    /// Ajusta o retângulo que a página ocupa na janela. `rect` vem em pontos do
    /// egui; o WebView2 quer pixels da área da janela.
    pub fn place(&mut self, rect: Rect, scale: f32, visible: bool) {
        let Some(controller) = &self.controller else {
            return;
        };
        let to_pixels = |value: f32| (value * scale).round() as i32;
        let bounds = RECT {
            left: to_pixels(rect.left()),
            top: to_pixels(rect.top()),
            right: to_pixels(rect.right()),
            bottom: to_pixels(rect.bottom()),
        };
        let fits = bounds.right > bounds.left && bounds.bottom > bounds.top;
        unsafe {
            let _ = controller.SetIsVisible(visible && fits);
            if self.bounds != Some(bounds) {
                let _ = controller.SetBounds(bounds);
                self.bounds = Some(bounds);
            }
            let _ = controller.NotifyParentWindowPositionChanged();
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        if let Some(controller) = self.controller.take() {
            unsafe {
                let _ = controller.Close();
            }
        }
    }
}

/// Página inicial, mostrada antes do primeiro endereço.
const START_PAGE: &str = r#"<!doctype html><html lang="pt-BR"><head><meta charset="utf-8"><title>Nova aba</title><style>
html,body{height:100%;margin:0}
body{display:flex;flex-direction:column;align-items:center;justify-content:center;font-family:"Segoe UI",system-ui,sans-serif;color:#141413;background:#fff}
.g{position:relative;width:44px;height:44px;margin-bottom:18px;border:2px solid #b4b2aa;border-radius:50%}
.g i{position:absolute;background:#b4b2aa}
.g i:nth-child(1){left:0;right:0;top:50%;height:2px}
.g i:nth-child(2){left:50%;top:0;bottom:0;width:2px}
.g i:nth-child(3){left:12%;right:12%;top:25%;height:2px}
.g i:nth-child(4){left:12%;right:12%;top:70%;height:2px}
h1{font-size:17px;font-weight:600;margin:0 0 8px}
p{font-size:13.5px;line-height:1.5;color:#73726c;margin:0;text-align:center}
</style></head><body>
<div class="g"><i></i><i></i><i></i><i></i></div>
<h1>Navegar com o GLM</h1>
<p>Digite um endereço acima ou peça ao GLM para abrir um site.<br>O GLM pode ler, clicar e digitar na página.</p>
</body></html>"#;

impl App {
    /// O painel da direita: a pré-visualização de um artefato ou o navegador,
    /// cada um com a sua barra. Devolve o retângulo, em pontos, onde a página
    /// fica (o WebView2 é desenhado por cima).
    pub(super) fn browser_pane(&mut self, ui: &mut Ui) -> Option<Rect> {
        let width = (ui.available_width() * 0.46).clamp(380.0, 920.0);
        let mut viewport = None;
        let previewing = self.artifact_open.is_some();
        egui::Panel::right("navegador")
            .exact_size(width)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(egui::Margin::symmetric(10, 8)),
            )
            .show(ui, |ui| {
                if previewing {
                    self.artifact_toolbar(ui);
                } else {
                    self.browser_toolbar(ui);
                }
                ui.add_space(6.0);
                let (rect, _) = ui.allocate_exact_size(
                    vec2(ui.available_width(), ui.available_height()),
                    Sense::hover(),
                );
                ui.painter().rect_stroke(
                    rect,
                    10.0,
                    Stroke::new(1.0, theme::BORDER),
                    StrokeKind::Inside,
                );
                if previewing {
                    match self.open_version() {
                        // Documento em Markdown: o aplicativo mesmo o desenha,
                        // com o renderizador da conversa.
                        Some((version, mark)) if version.kind == Kind::Markdown => {
                            self.artifact_document(ui, rect, version, mark);
                        }
                        _ => {
                            match self
                                .preview
                                .as_ref()
                                .map(|preview| (preview.state(), preview.refused()))
                            {
                                Some((PreviewState::Starting, _)) => {
                                    pane_message(ui, rect, "Abrindo a pré-visualização…", None)
                                }
                                Some((PreviewState::Failed(message), _)) => pane_message(
                                    ui,
                                    rect,
                                    "A pré-visualização não abriu.",
                                    Some(message),
                                ),
                                Some((PreviewState::Ready, Some(message))) => pane_message(
                                    ui,
                                    rect,
                                    "Este artefato não pôde ser mostrado.",
                                    Some(message),
                                ),
                                _ => {}
                            }
                        }
                    }
                } else if let Some(view) = &self.browser_view {
                    if let State::Failed(message) = view.state() {
                        pane_message(ui, rect, "O navegador embutido não abriu.", Some(message));
                    }
                }
                viewport = Some(rect);
            });
        viewport
    }

    fn browser_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let (can_back, can_forward, loading, url) = match &self.browser_view {
                Some(view) => (
                    view.can_go_back(),
                    view.can_go_forward(),
                    view.is_loading(),
                    view.address(),
                ),
                None => (false, false, false, String::new()),
            };
            let title = match &self.browser_view {
                Some(view) => view.title(),
                None => String::new(),
            };
            // Enter na barra de endereço navega; não pode virar envio de mensagem.
            if !self.address_focused {
                self.browser_address = url.clone();
            }
            let mut back = false;
            let mut forward = false;
            let mut reload = false;
            if nav_button(
                ui,
                can_back,
                |p, c, color| icons::arrow_left(p, c, color),
                "Voltar",
            )
            .clicked()
            {
                back = true;
            }
            if nav_button(
                ui,
                can_forward,
                |p, c, color| icons::arrow_right(p, c, color),
                "Avançar",
            )
            .clicked()
            {
                forward = true;
            }
            if nav_button(
                ui,
                !url.is_empty() && url != "about:blank",
                |p, c, color| icons::refresh(p, c, color),
                "Recarregar",
            )
            .clicked()
            {
                reload = true;
            }
            ui.add_space(2.0);

            // O campo não pode ocupar a linha inteira, senão empurra o indicador
            // de carregamento e o botão de abrir fora da barra.
            let address_width = (ui.available_width() - 56.0).max(80.0);
            let field = egui::Frame::new()
                .fill(theme::BG)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .corner_radius(egui::CornerRadius::same(16))
                .inner_margin(egui::Margin::symmetric(12, 5));
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.browser_address)
                    .hint_text(theme::label(
                        "Digite um endereço ou uma busca",
                        14.0,
                        theme::FAINT,
                    ))
                    .font(egui::TextStyle::Body)
                    .desired_width(address_width)
                    .frame(field),
            );
            self.address_focused = response.has_focus();
            let response = response.on_hover_text(if title.is_empty() {
                "Página inicial"
            } else {
                &title
            });
            let enter = response.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if enter {
                response.surrender_focus();
                self.address_focused = false;
            }
            if loading {
                ui.spinner();
            } else {
                ui.add_space(14.0);
            }
            if url.starts_with("http") {
                let (rect, response) = ui.allocate_exact_size(vec2(28.0, 30.0), Sense::click());
                if response.hovered() {
                    ui.painter().rect_filled(rect, 8.0, theme::HOVER);
                }
                icons::external(ui.painter(), rect.center(), theme::TEXT_2);
                if response
                    .on_hover_text("Abrir no navegador do computador")
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url.clone()));
                }
            }

            if let Some(view) = &mut self.browser_view {
                if back {
                    view.go_back();
                }
                if forward {
                    view.go_forward();
                }
                if reload {
                    view.reload();
                }
                if enter {
                    view.navigate(&browser::normalize_url(&self.browser_address));
                }
            }
        });
    }

    pub(super) fn toggle_browser(&mut self, ctx: &egui::Context) {
        if self.browser_open && self.artifact_open.take().is_some() {
            // O painel está mostrando um artefato: o globo volta ao navegador.
        } else {
            self.browser_open = !self.browser_open;
            self.artifact_open = None;
        }
        if self.browser_open {
            self.ensure_browser(ctx);
        }
    }

    /// Cria o navegador na primeira vez que o painel mostra ele.
    pub(super) fn ensure_browser(&mut self, ctx: &egui::Context) {
        if self.browser_view.is_none() {
            if let Some(window) = self.window {
                let folder = self.app_dir.join("browser");
                self.browser_view = Some(View::start(HWND(window as _), ctx.clone(), &folder));
            }
        }
    }

    /// Recebe os comandos do agente e mantém a barra de endereço em dia.
    pub(super) fn tick_browser(&mut self, ctx: &egui::Context) {
        while let Ok(envelope) = self.browser_rx.try_recv() {
            self.browser_queue.push_back(envelope);
            // O assistente está navegando: o painel mostra o navegador, e não
            // um artefato que por acaso estava aberto.
            self.artifact_open = None;
            self.browser_open = true;
        }
        // O navegador só é criado quando é ele que o painel mostra. Com um
        // artefato na frente, ficaria ocioso e gastando memória à toa.
        if self.browser_open && self.artifact_open.is_none() {
            self.ensure_browser(ctx);
        }
        if let Some(view) = &mut self.browser_view {
            view.tick(&mut self.browser_queue);
        }
    }

    /// Ajusta a página ao retângulo reservado para ela. Com um artefato no
    /// painel, a página fica escondida.
    pub(super) fn place_browser(&mut self, viewport: Option<Rect>, scale: f32) {
        let shown = self.browser_open && self.artifact_open.is_none();
        let rect = if shown {
            viewport.unwrap_or(Rect::NOTHING)
        } else {
            Rect::NOTHING
        };
        if let Some(view) = &mut self.browser_view {
            view.place(rect, scale, shown);
        }
    }

    #[cfg(windows)]
    pub(crate) fn set_window(&mut self, frame: &eframe::Frame) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        self.window = frame
            .window_handle()
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(handle) => {
                    Some(handle.hwnd.get() as isize).filter(|value| *value != 0)
                }
                _ => None,
            });
    }
}

/// Devolve o teclado à janela principal. Depois de clicar numa página, o teclado
/// fica com o navegador embutido, e o campo de mensagem ficaria mudo. Com
/// `only_if_foreground`, não mexe se o usuário estiver em outro programa.
pub fn focus_window(window: Option<isize>, only_if_foreground: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let Some(window) = window else {
        return;
    };
    let hwnd = HWND(window as _);
    unsafe {
        if only_if_foreground && GetForegroundWindow() != hwnd {
            return;
        }
        if GetFocus() != hwnd {
            return;
        }
        let _ = SetFocus(Some(hwnd));
    }
}

/// Aviso no alto do retângulo do painel, para quando a página não pôde ser
/// mostrada.
fn pane_message(ui: &mut Ui, rect: Rect, title: &str, message: Option<&str>) {
    let top = pos2(rect.center().x, rect.top() + 36.0);
    let painter = ui.painter();
    painter.text(
        top,
        egui::Align2::CENTER_TOP,
        title,
        egui::FontId::proportional(15.0),
        if message.is_some() {
            theme::ERROR
        } else {
            theme::MUTED
        },
    );
    if let Some(message) = message {
        painter.text(
            top + vec2(0.0, 26.0),
            egui::Align2::CENTER_TOP,
            message,
            egui::FontId::proportional(13.0),
            theme::MUTED,
        );
    }
}

/// Botão quadrado de ícone da barra do navegador; apagado quando não tem efeito.
pub(super) fn nav_button(
    ui: &mut Ui,
    enabled: bool,
    icon: impl Fn(&egui::Painter, egui::Pos2, egui::Color32),
    tip: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    if enabled && response.hovered() {
        ui.painter().rect_filled(rect, 8.0, theme::HOVER);
    }
    icon(
        ui.painter(),
        rect.center(),
        if enabled {
            theme::TEXT_2
        } else {
            theme::BORDER_DARK
        },
    );
    response
        .on_hover_text(tip)
        .on_hover_cursor(CursorIcon::PointingHand)
}
