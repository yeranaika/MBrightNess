//! Cableado de la app (T10): modo CLI y modo bandeja.
//!
//! Hilos y canales (SPEC, "Hilos"):
//!
//! ```text
//!  UI (principal) ─┐
//!  EventSource ────┤ Event ┌────────┐ Command ┌─────────────┐
//!  PipeServer ─────┼──────▶│ motor  │────────▶│ trabajador  │──▶ DdcBackend
//!  ConfigWatcher ──┘       └────────┘         │ DDC         │──▶ run::spawn
//!                              ▲              └─────────────┘
//!                              └── MonitorState (brillo conocido, alias)
//! ```

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;

use brillo_core::backend::BrightnessBackend;
use brillo_core::config;
use brillo_core::ipc::{handle_direct, IpcChannel, IpcRequest, IpcResponse};
use brillo_core::model::MonitorId;
use brillo_core::paths::default_config_path;

use brillotray::cli;

/// Modo CLI (RF-17..RF-19): habla con la app por la pipe y, si no corre,
/// actúa directo sobre los monitores. Devuelve el código de salida.
pub fn run_cli(args: Vec<OsString>) -> i32 {
    let aliases = load_aliases();
    let mut backend = direct_backend();
    let mut app = app_channel();
    let mut direct =
        |req: &IpcRequest| -> IpcResponse { handle_direct(&mut backend, &aliases, req) };
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    let code = cli::run(args, &mut app, &mut direct, &mut out, &mut err);
    let _ = out.flush();
    let _ = err.flush();
    code
}

/// Alias de `[monitores]` de la config; si no se puede leer, no hay alias.
fn load_aliases() -> HashMap<String, MonitorId> {
    default_config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| config::parse(&text).ok())
        .map(|cfg| cfg.monitores.into_iter().collect())
        .unwrap_or_default()
}

#[cfg(windows)]
fn direct_backend() -> impl BrightnessBackend {
    brillo_win::ddc::DdcBackend::new()
}

#[cfg(windows)]
fn app_channel() -> impl IpcChannel {
    brillo_win::pipe::PipeClient::new()
}

/// Fuera de Windows no hay DDC/CI: toda operación directa falla con código 3.
#[cfg(not(windows))]
struct Unavailable;

#[cfg(not(windows))]
impl BrightnessBackend for Unavailable {
    fn list(
        &mut self,
    ) -> Result<Vec<brillo_core::model::MonitorInfo>, brillo_core::backend::BackendError> {
        Err(unavailable())
    }
    fn get(&mut self, _id: &MonitorId) -> Result<u8, brillo_core::backend::BackendError> {
        Err(unavailable())
    }
    fn set(&mut self, _id: &MonitorId, _pct: u8) -> Result<(), brillo_core::backend::BackendError> {
        Err(unavailable())
    }
}

#[cfg(not(windows))]
fn unavailable() -> brillo_core::backend::BackendError {
    brillo_core::backend::BackendError::Io("DDC/CI solo está disponible en Windows".into())
}

#[cfg(not(windows))]
fn direct_backend() -> impl BrightnessBackend {
    Unavailable
}

/// Fuera de Windows no hay app en ejecución a la que hablarle.
#[cfg(not(windows))]
struct NoApp;

#[cfg(not(windows))]
impl IpcChannel for NoApp {
    fn send(&mut self, _req: &IpcRequest) -> Result<IpcResponse, brillo_core::ipc::ChannelError> {
        Err(brillo_core::ipc::ChannelError::NotRunning)
    }
}

#[cfg(not(windows))]
fn app_channel() -> impl IpcChannel {
    NoApp
}

/// Modo bandeja: solo existe en Windows.
#[cfg(not(windows))]
pub fn run_tray() -> i32 {
    eprintln!(
        "MBrightNess: la bandeja solo existe en Windows; usa un comando (MBrightNess --help)."
    );
    1
}

/// Modo bandeja (RF-06..RF-08, RF-21): crea los hilos y corre la UI.
#[cfg(windows)]
pub fn run_tray() -> i32 {
    tray_mode::run()
}

#[cfg(windows)]
mod tray_mode {
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::sync::Arc;
    use std::thread;

    use brillo_core::clock::SystemClock;
    use brillo_core::config::Config;
    use brillo_core::engine::{run_with, Command, Env, Event};
    use brillo_core::glue::{
        describe_errors, disabled_path, exclude_disabled, load_config_filtered, load_disabled,
        load_or_create_config,
    };
    use brillo_core::log::{default_log_dir, Level, Logger};
    use brillo_core::paths::default_config_path;
    use brillo_core::worker::{
        logger_sink, null_sink, run_worker, LogSink, MonitorState, WorkerHooks,
    };
    use brillo_win::autostart;
    use brillo_win::ddc::DdcBackend;
    use brillo_win::events::{EventOptions, EventSource};
    use brillo_win::hotkeys::bindings_from_config;
    use brillo_win::pipe::PipeServer;
    use brillo_win::run as run_program;
    use brillo_win::single::{notify_existing, SingleInstance};
    use brillo_win::watch::ConfigWatcher;
    use brillotray::api::ApiServer;
    use brillotray::ui3d::{self, MenuAction, UiContext, UiHandle};
    use windows::Win32::System::Console::FreeConsole;

    /// Registra los pánicos en el log. Con `panic = "abort"` el proceso termina
    /// igual, pero al menos queda la causa en el archivo.
    fn install_panic_hook(sink: LogSink) {
        std::panic::set_hook(Box::new(move |info| {
            sink(Level::Error, &format!("PÁNICO: {info}"));
        }));
    }

    /// Aplica a la app viva lo que depende de la config: alias, perfiles del
    /// menú y atajos (RF-13, RF-15) y la sección "Automatización" del panel
    /// (T13). `full` trae todas las reglas; `active` excluye las apagadas
    /// desde el panel (`reglas-deshabilitadas.json`).
    fn apply_config(
        full: &Config,
        active: &Config,
        disabled_file: Option<&std::path::Path>,
        state: &MonitorState,
        ui: &UiHandle,
        events: Option<&EventSource>,
    ) {
        state.set_aliases(active.monitores.clone());
        ui.set_profiles(active.perfiles.clone());
        ui.set_auto(full, disabled_file.map(std::path::Path::to_path_buf));
        if let Some(events) = events {
            events.set_hotkeys(bindings_from_config(active));
        }
        ui.refresh();
    }

    /// Abre `target` con un programa gráfico (sin consola); falla sin abortar.
    fn open_with(program: &str, target: &std::path::Path, sink: &LogSink) {
        if let Err(e) = std::process::Command::new(program).arg(target).spawn() {
            sink(
                Level::Error,
                &format!("no se pudo abrir {} con {program}: {e}", target.display()),
            );
        }
    }

    pub fn run() -> i32 {
        // El .exe es de consola para que la CLI funcione desde cmd y .bat; en
        // modo bandeja no queremos esa ventana.
        // SAFETY: FreeConsole no tiene precondiciones; falla sin efecto si no hay consola.
        unsafe {
            let _ = FreeConsole();
        }

        let logger: Option<Arc<Logger>> = default_log_dir()
            .and_then(|dir| Logger::new(dir).ok())
            .map(Arc::new);
        let sink: LogSink = logger.clone().map(logger_sink).unwrap_or_else(null_sink);
        install_panic_hook(sink.clone());
        sink(Level::Info, "MBrightNess arrancando");

        // RF-21: una sola instancia; la segunda pide mostrar el panel y sale.
        let _single = match SingleInstance::acquire() {
            Ok(SingleInstance::First(guard)) => Some(guard),
            Ok(SingleInstance::AlreadyRunning) => {
                if let Err(e) = notify_existing() {
                    sink(
                        Level::Warn,
                        &format!("no se pudo avisar a la instancia: {e}"),
                    );
                }
                return 0;
            }
            Err(e) => {
                sink(
                    Level::Warn,
                    &format!("instancia única no disponible, sigo igual: {e}"),
                );
                None
            }
        };

        // RNF-14: config en %APPDATA% o junto al .exe.
        let config_path: Option<PathBuf> = default_config_path();
        let disabled_file: Option<PathBuf> = config_path.as_deref().map(disabled_path);
        let (initial_full, initial_errors) = match config_path.as_deref().map(load_or_create_config)
        {
            Some(Ok(cfg)) => (cfg, Vec::new()),
            Some(Err(errors)) => (Config::default(), errors),
            None => {
                sink(Level::Error, "no se pudo determinar la ruta de config.toml");
                (Config::default(), Vec::new())
            }
        };
        // Las reglas apagadas desde el panel no rigen en el motor.
        let initial = exclude_disabled(
            initial_full.clone(),
            &disabled_file
                .as_deref()
                .map(load_disabled)
                .unwrap_or_default(),
        );
        if !initial_errors.is_empty() {
            sink(
                Level::Warn,
                &format!(
                    "config inicial inválida: {}",
                    describe_errors(&initial_errors)
                ),
            );
        }

        let state = MonitorState::new();
        let (ev_tx, ev_rx) = mpsc::channel::<Event>();
        let (cmd_tx, cmd_rx) = mpsc::channel::<Command>();

        let mut ui = UiContext::new(ev_tx.clone(), {
            let state = state.clone();
            Box::new(move || state.snapshot())
        });
        let ui_handle = ui.handle.clone();
        state.set_aliases(initial.monitores.clone());
        ui_handle.set_profiles(initial.perfiles.clone());
        ui_handle.set_auto(&initial_full, disabled_file.clone());
        if !initial_errors.is_empty() {
            ui_handle.notify(&describe_errors(&initial_errors));
        }

        // Aviso al usuario (globo) y panel pedido desde otra instancia.
        let notify: Arc<dyn Fn(&str) + Send + Sync> = {
            let ui = ui_handle.clone();
            Arc::new(move |text| ui.notify(text))
        };
        let show_panel: Arc<dyn Fn() + Send + Sync> = {
            let ui = ui_handle.clone();
            Arc::new(move || ui.show_panel())
        };

        // Eventos del sistema, atajos y mensaje "mostrar panel".
        let events: Option<Arc<EventSource>> = match EventSource::start(
            ev_tx.clone(),
            bindings_from_config(&initial),
            EventOptions {
                log: logger.clone(),
                notify: Some(notify.clone()),
                show_panel: Some(show_panel),
            },
        ) {
            Ok(source) => Some(Arc::new(source)),
            Err(e) => {
                sink(
                    Level::Error,
                    &format!("eventos del sistema no disponibles: {e}"),
                );
                None
            }
        };

        // Recarga de config (RF-13): el motor llama a este cierre en
        // `Event::ConfigChanged` y en `reload`. Con errores conserva la
        // config anterior y avisa con línea y motivo.
        let loader = {
            let path = config_path.clone();
            let disabled_file = disabled_file.clone();
            let (sink, notify, state, ui, events) = (
                sink.clone(),
                notify.clone(),
                state.clone(),
                ui_handle.clone(),
                events.clone(),
            );
            move || {
                let Some(path) = path.as_deref() else {
                    return Err(Vec::new());
                };
                let disabled = disabled_file.clone().unwrap_or_else(|| disabled_path(path));
                match load_config_filtered(path, &disabled) {
                    Ok((full, active)) => {
                        apply_config(
                            &full,
                            &active,
                            Some(disabled.as_path()),
                            &state,
                            &ui,
                            events.as_deref(),
                        );
                        sink(Level::Info, "config recargada");
                        Ok(active)
                    }
                    Err(errors) => {
                        let text = describe_errors(&errors);
                        sink(Level::Warn, &format!("config inválida: {text}"));
                        notify(&text);
                        Err(errors)
                    }
                }
            }
        };

        // `Api` es Copy: se guarda antes de que `initial` pase al hilo motor.
        let api_cfg = initial.api;

        // Hilo motor.
        let engine = thread::Builder::new().name("brillo-engine".into()).spawn({
            let env = Env::new(state.clone()).with_loader(loader);
            move || run_with(ev_rx, cmd_tx, SystemClock, initial, env)
        });
        let engine = match engine {
            Ok(handle) => handle,
            Err(e) => {
                sink(
                    Level::Error,
                    &format!("no se pudo crear el hilo motor: {e}"),
                );
                return 1;
            }
        };

        // Hilo trabajador DDC: dueño único del backend.
        let worker = thread::Builder::new().name("brillo-ddc".into()).spawn({
            let state = state.clone();
            let mut hooks = WorkerHooks::new(sink.clone());
            hooks.run = {
                let sink = sink.clone();
                Box::new(move |spec| {
                    let log = sink.clone();
                    if let Err(e) = run_program::spawn(spec, move |level, msg| log(level, msg)) {
                        sink(Level::Error, &format!("no se pudo lanzar el programa: {e}"));
                    }
                })
            };
            hooks.on_refresh = {
                let ui = ui_handle.clone();
                Box::new(move || ui.refresh())
            };
            hooks.on_ready = {
                let tx = ev_tx.clone();
                Some(Box::new(move || {
                    let _ = tx.send(Event::Startup);
                }))
            };
            move || {
                let mut backend = DdcBackend::new();
                run_worker(&cmd_rx, &mut backend, &state, &mut hooks);
            }
        });
        let worker = match worker {
            Ok(handle) => Some(handle),
            Err(e) => {
                sink(Level::Error, &format!("no se pudo crear el hilo DDC: {e}"));
                None
            }
        };

        // Hilo de la named pipe (RF-18) y vigilancia de la config (RF-13).
        let pipe = match PipeServer::start(ev_tx.clone()) {
            Ok(server) => Some(server),
            Err(e) => {
                sink(Level::Error, &format!("pipe no disponible: {e}"));
                None
            }
        };
        // API REST local (T16): entrega sus órdenes al motor como la pipe.
        let api = ApiServer::start(&api_cfg, ev_tx.clone(), sink.clone());
        let watcher = config_path.as_deref().and_then(|path| {
            let tx = ev_tx.clone();
            match ConfigWatcher::start(path, move || {
                let _ = tx.send(Event::ConfigChanged);
            }) {
                Ok(w) => Some(w),
                Err(e) => {
                    sink(Level::Error, &format!("no se pudo vigilar la config: {e}"));
                    None
                }
            }
        });

        // Acciones del menú que resuelve la integración.
        ui.on_action = {
            let (sink, notify, config_path) = (sink.clone(), notify.clone(), config_path.clone());
            Box::new(move |action| match action {
                MenuAction::EditRules => match config_path.as_deref() {
                    Some(path) => open_with("notepad.exe", path, &sink),
                    None => notify("No hay ruta de config.toml"),
                },
                MenuAction::OpenLogs => match default_log_dir() {
                    Some(dir) => {
                        let _ = std::fs::create_dir_all(&dir);
                        open_with("explorer.exe", &dir, &sink);
                    }
                    None => notify("No hay carpeta de logs (falta LOCALAPPDATA)"),
                },
                MenuAction::ToggleAutostart => {
                    let result = std::env::current_exe().and_then(|exe| {
                        let on = autostart::is_enabled(&exe).unwrap_or(false);
                        autostart::set_enabled(!on, &exe).map(|()| !on)
                    });
                    match result {
                        Ok(on) => sink(Level::Info, &format!("Iniciar con Windows: {on}")),
                        Err(e) => {
                            sink(Level::Error, &format!("Iniciar con Windows falló: {e}"));
                            notify(&format!("No se pudo cambiar \"Iniciar con Windows\": {e}"));
                        }
                    }
                }
                _ => {}
            })
        };
        ui.autostart = Box::new(|| {
            std::env::current_exe()
                .and_then(|exe| autostart::is_enabled(&exe))
                .unwrap_or(false)
        });
        ui.on_panel_opened = {
            let sink = sink.clone();
            Box::new(move |elapsed| {
                sink(
                    Level::Info,
                    &format!("panel abierto en {} ms", elapsed.as_millis()),
                );
            })
        };

        // Hilo principal: la UI hasta "Salir".
        let ui_result = ui3d::run(ui);
        let code = match ui_result {
            Ok(()) => 0,
            Err(e) => {
                sink(Level::Error, &format!("la interfaz terminó con error: {e}"));
                1
            }
        };

        // Cierre ordenado: el motor termina con Quit, al soltar sus comandos el
        // trabajador escribe lo pendiente y termina.
        sink(Level::Info, "MBrightNess cerrando");
        let _ = ev_tx.send(Event::Quit);
        if engine.join().is_err() {
            sink(Level::Error, "el hilo motor terminó con pánico");
        }
        if let Some(worker) = worker {
            if worker.join().is_err() {
                sink(Level::Error, "el hilo DDC terminó con pánico");
            }
        }
        if let Some(pipe) = pipe {
            pipe.stop();
        }
        if let Some(api) = api {
            api.stop();
        }
        if let Some(watcher) = watcher {
            watcher.stop();
        }
        drop(events);
        code
    }
}
