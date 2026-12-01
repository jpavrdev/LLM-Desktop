//! Pré-visualização dos artefatos: um WebView2 do Windows ocupando o painel da
//! direita, em cima do qual o egui desenha a barra com o título e as versões.
//!
//! É mais leve do que o navegador embutido: só mostra um texto em HTML e não
//! recebe comandos. Fica no mesmo processo do navegador (mesma pasta de dados),
//! mas com um perfil próprio, então não enxerga os logins e os cookies dos
//! sites que o usuário visitou. Links de dentro do artefato abrem no navegador
//! do computador, nunca aqui.

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
};
use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_POINTER, HWND, RECT};

use egui::Rect;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Tempo máximo para a pré-visualização iniciar.
const START_TIMEOUT: Duration = Duration::from_secs(20);

/// O perfil do WebView2 em que os artefatos rodam. Separado do perfil do
/// navegador embutido.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Starting,
    Ready,
    Failed(String),
}

pub struct Preview {
    state: State,
    environment: Rc<RefCell<Option<Result<ICoreWebView2Environment, String>>>>,
    created: Rc<RefCell<Option<Result<ICoreWebView2Controller, String>>>>,
    environment_ready: Option<ICoreWebView2Environment>,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    ctx: egui::Context,
    hwnd: HWND,
    /// A página que deve estar na tela, e a marca do que já foi carregado.
    wanted: Option<(String, u64)>,
    loaded: Option<u64>,
    /// Por que a última página não pôde ser mostrada.
    refused: Option<String>,
    bounds: Option<RECT>,
    started: Instant,
    /// Se o controlador já foi pedido ao ambiente (uma vez por tentativa).
    requested: bool,
    /// Segunda tentativa, sem o perfil próprio: para o WebView2 que não o aceita.
    plain: bool,
}

/// Texto terminado em nulo, como as funções do Windows esperam.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

impl Preview {
    /// Começa a criar a pré-visualização. A criação é em duas etapas
    /// assíncronas; `tick` conduz as duas.
    pub fn start(hwnd: HWND, ctx: egui::Context, data_folder: &std::path::Path) -> Preview {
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
        // As mesmas opções do navegador embutido: mesma pasta de dados no
        // mesmo processo só pode ter uma configuração.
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
            Err(error) => {
                State::Failed(format!("Não consegui iniciar a pré-visualização: {error}"))
            }
        };
        Preview {
            state,
            environment,
            created: Rc::new(RefCell::new(None)),
            environment_ready: None,
            controller: None,
            webview: None,
            ctx,
            hwnd,
            wanted: None,
            loaded: None,
            refused: None,
            bounds: None,
            started: Instant::now(),
            requested: false,
            plain: false,
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Por que a página pedida não pôde ser mostrada, quando não pôde.
    pub fn refused(&self) -> Option<&str> {
        self.refused.as_deref()
    }

    /// Pede para mostrar esta página. `mark` identifica o conteúdo: muda
    /// quando muda a versão ou o texto do artefato. Pede uma vez só: isto roda
    /// a cada ciclo, e recarregar a página apagaria o que o usuário digitou nela.
    pub fn show(&mut self, document: &str, mark: u64) {
        if needs_load(self.loaded, self.wanted_mark(), mark) {
            self.wanted = Some((document.to_string(), mark));
            self.refused = None;
        }
    }

    fn wanted_mark(&self) -> Option<u64> {
        self.wanted.as_ref().map(|(_, mark)| *mark)
    }

    /// Dá andamento à criação e carrega a página pedida.
    pub fn tick(&mut self) {
        self.advance();
        if self.state == State::Ready {
            let Some((document, mark)) = self.wanted.take() else {
                return;
            };
            let Some(webview) = &self.webview else {
                return;
            };
            let html = wide(&document);
            let outcome = unsafe { webview.NavigateToString(PCWSTR::from_raw(html.as_ptr())) };
            match outcome {
                Ok(()) => {
                    self.loaded = Some(mark);
                    self.refused = None;
                }
                Err(error) => {
                    // A marca fica como carregada para não ficar repetindo o pedido.
                    self.loaded = Some(mark);
                    self.refused = Some(format!(
                        "A pré-visualização não conseguiu mostrar este artefato: {error}"
                    ));
                }
            }
        }
    }

    /// Conduz a criação: primeiro o ambiente, depois o controlador (com perfil
    /// próprio, e sem ele se o WebView2 recusar).
    fn advance(&mut self) {
        if self.state != State::Starting {
            return;
        }
        // O resultado é tirado da célula antes de agir, para não segurar o
        // empréstimo enquanto `self` é usado de novo.
        if self.environment_ready.is_none() {
            let environment = self.environment.borrow_mut().take();
            match environment {
                Some(Ok(environment)) => self.environment_ready = Some(environment),
                Some(Err(error)) => {
                    self.fail(error);
                    return;
                }
                None => {}
            }
        }
        if self.controller.is_none() {
            let created = self.created.borrow_mut().take();
            match created {
                Some(Ok(controller)) => self.attach(controller),
                Some(Err(_)) if !self.plain => {
                    // Pode ser o perfil próprio que o WebView2 não aceita:
                    // tenta de novo sem ele antes de desistir.
                    self.plain = true;
                    self.requested = false;
                }
                Some(Err(error)) => {
                    self.fail(format!("Não consegui abrir a pré-visualização: {error}"));
                    return;
                }
                None => {}
            }
        }
        if self.state != State::Starting {
            return;
        }
        if self.environment_ready.is_some() && !self.requested {
            match self.create() {
                Ok(()) => self.requested = true,
                Err(_) if !self.plain => {
                    self.plain = true;
                }
                Err(error) => {
                    self.fail(format!("Não consegui abrir a pré-visualização: {error}"));
                    return;
                }
            }
        }
        if self.state == State::Starting && self.started.elapsed() > START_TIMEOUT {
            self.fail("A pré-visualização demorou demais para iniciar.".to_string());
        }
    }

    /// Pede o controlador ao ambiente que já está pronto.
    fn create(&self) -> windows::core::Result<()> {
        let Some(environment) = &self.environment_ready else {
            return Err(windows::core::Error::from(E_POINTER));
        };
        let slot = self.created.clone();
        let notify = self.ctx.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |status, controller| {
                *slot.borrow_mut() = Some(
                    status
                        .and_then(|()| {
                            controller.ok_or_else(|| windows::core::Error::from(E_POINTER))
                        })
                        .map_err(|error| error.to_string()),
                );
                notify.request_repaint();
                Ok(())
            },
        ));
        unsafe {
            if self.plain {
                environment.CreateCoreWebView2Controller(self.hwnd, &handler)
            } else {
                // O perfil próprio é um recurso mais novo do WebView2: as duas
                // funções ficam numa versão mais nova da interface.
                let newer: ICoreWebView2Environment10 = environment.cast()?;
                let options = newer.CreateCoreWebView2ControllerOptions()?;
                options.SetProfileName(w!("artifacts"))?;
                newer.CreateCoreWebView2ControllerWithOptions(self.hwnd, &options, &handler)
            }
        }
    }

    /// Liga os eventos da página: links saem daqui, e nada pede permissão.
    fn attach(&mut self, controller: ICoreWebView2Controller) {
        let webview = match unsafe { controller.CoreWebView2() } {
            Ok(webview) => webview,
            Err(error) => {
                self.fail(format!("Não consegui abrir a pré-visualização: {error}"));
                return;
            }
        };
        let notify = self.ctx.clone();
        let mut token = 0i64;
        let wired = (|| -> windows::core::Result<()> {
            unsafe {
                // Link clicado dentro do artefato: não navega aqui. Abre no
                // navegador do computador, onde o usuário vê o endereço.
                let opener = notify.clone();
                webview.add_NavigationStarting(
                    &NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
                        if let Some(args) = &args {
                            let mut uri = PWSTR::null();
                            if args.Uri(&mut uri).is_ok() {
                                let url = take_pwstr(uri);
                                if is_web(&url) {
                                    let _ = args.SetCancel(true);
                                    opener.open_url(egui::OpenUrl::new_tab(url));
                                }
                            }
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                let opener = notify.clone();
                webview.add_NewWindowRequested(
                    &NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
                        if let Some(args) = &args {
                            let mut uri = PWSTR::null();
                            if args.Uri(&mut uri).is_ok() {
                                let url = take_pwstr(uri);
                                let _ = args.SetHandled(true);
                                if is_web(&url) {
                                    opener.open_url(egui::OpenUrl::new_tab(url));
                                }
                            }
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                // A página não recebe permissões (câmera, localização, notificações).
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
                "Não consegui configurar a pré-visualização: {error}"
            ));
            return;
        }
        unsafe {
            let _ = controller.SetIsVisible(false);
        }
        self.controller = Some(controller);
        self.webview = Some(webview);
        self.state = State::Ready;
    }

    fn fail(&mut self, message: String) {
        self.state = State::Failed(message);
        self.wanted = None;
        if let Some(controller) = &self.controller {
            unsafe {
                let _ = controller.SetIsVisible(false);
            }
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

/// Se a página de marca `mark` ainda precisa ser pedida: não foi carregada e
/// não está pedida. Mesmo conteúdo pedido de novo não recarrega.
fn needs_load(loaded: Option<u64>, wanted: Option<u64>, mark: u64) -> bool {
    loaded != Some(mark) && wanted != Some(mark)
}

/// Se é um endereço de site. `about:blank` e outros esquemas internos passam.
fn is_web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

impl Drop for Preview {
    fn drop(&mut self) {
        if let Some(controller) = self.controller.take() {
            unsafe {
                let _ = controller.Close();
            }
        }
    }
}

impl super::App {
    /// Mantém a pré-visualização de acordo com o artefato aberto e dá
    /// andamento à criação dela.
    pub(super) fn tick_preview(&mut self, ctx: &egui::Context) {
        self.refresh_artifacts();
        if !self.browser_open {
            // Painel fechado não mostra artefato.
            self.artifact_open = None;
        }
        // O artefato aberto não está mais na conversa (a pessoa trocou de
        // conversa, por exemplo): o painel volta ao navegador.
        if self.artifact_open.is_some() && self.open_version().is_none() {
            self.artifact_open = None;
        }
        // Documento em Markdown não entra aqui: o aplicativo mesmo o desenha.
        let mark = self.preview_mark();
        if mark.is_some() && self.preview.is_none() {
            if let Some(window) = self.window {
                // Mesma pasta de dados do navegador: os dois ficam no mesmo
                // processo do WebView2.
                let folder = self.app_dir.join("browser");
                self.preview = Some(Preview::start(HWND(window as _), ctx.clone(), &folder));
            }
        }
        if let (Some(preview), Some(mark)) = (&mut self.preview, mark) {
            // A página guardada é a da marca pedida (ver `preview_mark`).
            let document = self
                .preview_page
                .as_ref()
                .map(|(page, _)| page.as_str())
                .unwrap_or_default();
            preview.show(document, mark);
        }
        if let Some(preview) = &mut self.preview {
            preview.tick();
        }
    }

    /// Ajusta a pré-visualização ao retângulo reservado para ela.
    pub(super) fn place_preview(&mut self, viewport: Option<Rect>, scale: f32) {
        // Só aparece quando tem uma página para mostrar (calculado antes do
        // empréstimo da pré-visualização, que é mutável).
        let shown = self.preview_mark().is_some();
        let rect = if shown {
            viewport.unwrap_or(Rect::NOTHING)
        } else {
            Rect::NOTHING
        };
        if let Some(preview) = &mut self.preview {
            preview.place(rect, scale, shown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::needs_load;

    #[test]
    fn the_same_content_is_loaded_once() {
        // Ainda não foi carregada: pede.
        assert!(needs_load(None, None, 7));
        // Pedida e ainda carregando: não pede de novo.
        assert!(!needs_load(None, Some(7), 7));
        // Carregada (o pedido já saiu da fila): continua sem pedir. É o que
        // acontece a cada ciclo com o artefato aberto.
        assert!(!needs_load(Some(7), None, 7));
        // Outro conteúdo, ou outra versão: pede.
        assert!(needs_load(Some(7), None, 8));
        assert!(needs_load(Some(7), Some(7), 8));
    }
}
