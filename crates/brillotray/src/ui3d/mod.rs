//! Bandeja y panel de MBrightNess (T7: RF-06, RF-07, RF-08, RF-23, RNF-06,
//! RNF-11, RNF-12).
//!
//! UI Win32 nativa (SPEC: `Shell_NotifyIconW` + `TRACKBAR_CLASS`), sin crates
//! de UI. La lógica sin Win32 (modelo, geometría, tema, agrupación de
//! cambios, icono) es Rust puro y se prueba en Linux; el cableado Win32 está
//! en `tray` y `panel` (solo `cfg(windows)`).
//!
//! ## Cómo lo usa la integración (T10)
//! ```ignore
//! let ui = UiContext::new(event_tx, Box::new(move || monitores_actuales()));
//! let handle = ui.handle.clone();      // Send + Clone: refresh()/show_panel()/quit()
//! handle.set_profiles(config.perfiles.clone());
//! ui3d::run(ui)?;                      // bloquea en el hilo principal hasta "Salir"
//! ```
//! La UI solo habla con el motor por `Event` (cambios del slider →
//! `Event::Manual`; pausa → `PauseAuto`/`ResumeAuto`; aplicar → `Ipc(Apply)`;
//! salir → `Quit`). Lo que depende de otras tareas (editar reglas, abrir
//! logs, autoarranque) sale por `on_action`.
//!
//! Desarrollo contra `MockBackend`: `MockBackend::two_monitors().list()`
//! alimenta `monitors`; no se necesita DDC real.
#![allow(dead_code)] // T10 conecta este módulo desde main.rs/app.rs.

pub mod appearance;
pub mod auto_state;
pub mod clock;
pub mod icon;
pub mod layout;
pub mod model;
pub mod theme;
pub mod throttle;
pub mod timeline;
pub mod window_state;

#[cfg(windows)]
mod confirm;
#[cfg(windows)]
mod panel;
#[cfg(windows)]
mod skin;
#[cfg(windows)]
mod tray;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use brillo_core::config::{Config, Perfil, Tema};
use brillo_core::engine::Event;
use brillo_core::glue::{load_disabled, save_disabled};
use brillo_core::model::{Action, MonitorInfo};

pub use auto_state::AutoConfig;
pub use model::MenuAction;

/// Error al crear la UI.
#[derive(Debug)]
pub struct UiError(pub String);

impl std::fmt::Display for UiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "error de interfaz: {}", self.0)
    }
}

impl std::error::Error for UiError {}

#[derive(Default)]
struct Shared {
    /// `HWND` de la ventana anfitriona (0 = aún no existe).
    hwnd: AtomicIsize,
    profiles: Mutex<Vec<Perfil>>,
    /// Avisos pendientes de mostrar como globo de la bandeja.
    notices: Mutex<Vec<String>>,
    /// Reglas, perfiles y reglas apagadas para la sección "Automatización".
    auto: Mutex<AutoShared>,
}

/// Estado compartido de la sección "Automatización" (T13).
#[derive(Default)]
struct AutoShared {
    config: AutoConfig,
    /// Colores de `[tema]` (T20).
    tema: Tema,
    /// `reglas-deshabilitadas.json`; `None` si no se conoce la carpeta de config.
    disabled_file: Option<PathBuf>,
}

/// Mensajes que otros hilos pueden enviar a la UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UiMessage {
    /// Releer monitores y actualizar el tooltip.
    Refresh,
    /// Mostrar el panel (segunda instancia, RF-21).
    ShowPanel,
    /// Cerrar la UI.
    Quit,
    /// Mostrar los avisos pendientes como globo.
    Notify,
}

/// Asa para hablar con la UI desde otros hilos.
#[derive(Clone, Default)]
pub struct UiHandle {
    shared: Arc<Shared>,
}

impl UiHandle {
    /// Reemplaza los perfiles del menú (tras recargar `config.toml`).
    pub fn set_profiles(&self, profiles: Vec<Perfil>) {
        if let Ok(mut p) = self.shared.profiles.lock() {
            *p = profiles;
        }
    }

    /// Guarda la config **completa** (con todas las reglas) para la sección
    /// "Automatización" del panel y relee las reglas apagadas de
    /// `disabled_file` (T13). Lo llama la integración tras cada recarga.
    pub fn set_auto(&self, cfg: &Config, disabled_file: Option<PathBuf>) {
        let disabled = disabled_file
            .as_deref()
            .map(load_disabled)
            .unwrap_or_default();
        if let Ok(mut a) = self.shared.auto.lock() {
            a.config = AutoConfig::from_config(cfg, disabled);
            a.tema = cfg.tema;
            a.disabled_file = disabled_file;
        }
    }

    /// Colores de `[tema]` de la última config cargada (T20).
    pub fn tema(&self) -> Tema {
        self.shared.auto.lock().map(|a| a.tema).unwrap_or_default()
    }

    /// Copia de lo que la sección "Automatización" necesita de la config.
    pub fn auto_config(&self) -> AutoConfig {
        self.shared
            .auto
            .lock()
            .map(|a| a.config.clone())
            .unwrap_or_default()
    }

    /// Enciende o apaga la regla `name` y guarda el conjunto en
    /// `reglas-deshabilitadas.json` (nunca en `config.toml`). Devuelve el
    /// texto del error si no se pudo guardar; en ese caso el estado en
    /// memoria no cambia. Tras un `Ok`, la integración debe pedir recargar la
    /// config (`Event::ConfigChanged`) para que el motor excluya la regla.
    pub fn set_rule_enabled(&self, name: &str, enabled: bool) -> Result<(), String> {
        let mut a = self
            .shared
            .auto
            .lock()
            .map_err(|_| "estado de automatización no disponible".to_string())?;
        let mut next: BTreeSet<String> = a.config.disabled.clone();
        if enabled {
            next.remove(name);
        } else {
            next.insert(name.to_owned());
        }
        match a.disabled_file.as_deref() {
            Some(path) => save_disabled(path, &next)
                .map_err(|e| format!("no se pudo guardar {}: {e}", path.display()))?,
            None => return Err("no hay carpeta de configuración".to_string()),
        }
        a.config.disabled = next;
        Ok(())
    }

    /// Nombres de los perfiles, en orden.
    pub fn profile_names(&self) -> Vec<String> {
        self.shared
            .profiles
            .lock()
            .map(|p| p.iter().map(|x| x.nombre.clone()).collect())
            .unwrap_or_default()
    }

    /// Acciones del perfil número `index`.
    pub fn profile_actions(&self, index: usize) -> Option<Vec<Action>> {
        let p = self.shared.profiles.lock().ok()?;
        Some(p.get(index)?.acciones.clone())
    }

    /// Pide a la UI releer los monitores (actualiza tooltip y panel abierto).
    pub fn refresh(&self) {
        self.post(UiMessage::Refresh);
    }

    /// Pide a la UI mostrar el panel.
    pub fn show_panel(&self) {
        self.post(UiMessage::ShowPanel);
    }

    /// Muestra un globo de la bandeja con `text` (RF-13, RF-15). Si la UI aún
    /// no existe, el aviso espera y se muestra al crearse el icono.
    pub fn notify(&self, text: &str) {
        if let Ok(mut n) = self.shared.notices.lock() {
            n.push(text.to_owned());
        }
        self.post(UiMessage::Notify);
    }

    /// Saca los avisos pendientes (los consume la UI).
    pub(crate) fn take_notices(&self) -> Vec<String> {
        self.shared
            .notices
            .lock()
            .map(|mut n| std::mem::take(&mut *n))
            .unwrap_or_default()
    }

    /// Pide a la UI terminar su bucle de mensajes.
    pub fn quit(&self) {
        self.post(UiMessage::Quit);
    }

    pub(crate) fn set_hwnd(&self, hwnd: isize) {
        self.shared.hwnd.store(hwnd, Ordering::SeqCst);
    }

    fn post(&self, msg: UiMessage) {
        let hwnd = self.shared.hwnd.load(Ordering::SeqCst);
        if hwnd == 0 {
            return;
        }
        #[cfg(windows)]
        tray::post(hwnd, msg);
        #[cfg(not(windows))]
        let _ = msg;
    }
}

/// Todo lo que la UI necesita de la integración.
pub struct UiContext {
    /// Canal hacia el hilo motor.
    pub events: Sender<Event>,
    /// Monitores con su brillo actual (se llama en el hilo UI).
    pub monitors: Box<dyn FnMut() -> Vec<MonitorInfo>>,
    /// Acciones que resuelve la integración: `EditRules`, `OpenLogs`,
    /// `ToggleAutostart`.
    pub on_action: Box<dyn FnMut(MenuAction)>,
    /// Estado actual de "Iniciar con Windows" (marca del menú).
    pub autostart: Box<dyn FnMut() -> bool>,
    /// Se llama con lo que tardó en abrirse el panel (RNF-06: < 150 ms); la
    /// integración lo escribe en el log con marca de tiempo.
    pub on_panel_opened: Box<dyn FnMut(std::time::Duration)>,
    /// Asa compartida (perfiles y mensajes desde otros hilos).
    pub handle: UiHandle,
}

impl UiContext {
    /// Contexto mínimo: sin acciones externas y autoarranque desactivado.
    pub fn new(events: Sender<Event>, monitors: Box<dyn FnMut() -> Vec<MonitorInfo>>) -> Self {
        UiContext {
            events,
            monitors,
            on_action: Box::new(|_| {}),
            autostart: Box::new(|| false),
            on_panel_opened: Box::new(|_| {}),
            handle: UiHandle::default(),
        }
    }
}

/// Ejecuta la UI en el hilo actual hasta que el usuario elige "Salir".
#[cfg(windows)]
pub fn run(ctx: UiContext) -> Result<(), UiError> {
    tray::run(ctx)
}

/// Fuera de Windows no hay bandeja.
#[cfg(not(windows))]
pub fn run(_ctx: UiContext) -> Result<(), UiError> {
    Err(UiError("la bandeja solo existe en Windows".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use brillo_core::backend::BrightnessBackend;
    use brillo_core::config::Perfil;
    use brillo_core::mock::MockBackend;
    use brillo_core::model::{Level, Target};

    use self::model::{menu_entries, tooltip, MenuEntry, PanelModel};

    #[test]
    fn panel_y_tooltip_contra_mockbackend() {
        let mut backend = MockBackend::two_monitors();
        let mons = backend.list().unwrap_or_default();
        assert_eq!(mons.len(), 2);

        let panel = PanelModel::from_monitors(&mons, true);
        assert_eq!(panel.rows.len(), 2);
        assert!(tooltip(&mons).starts_with("MBrightNess — 1:"));
    }

    #[test]
    fn mover_juntos_genera_una_accion_por_monitor() {
        let mut backend = MockBackend::two_monitors();
        let mons = backend.list().unwrap_or_default();
        let mut panel = PanelModel::from_monitors(&mons, true);
        let rows = panel.set_percent(0, 30);
        let changes: Vec<(usize, u8)> = rows.into_iter().map(|r| (r, 30)).collect();
        let actions = panel.actions_for(&changes);
        let enabled = mons.iter().filter(|m| m.ddc).count();
        assert_eq!(actions.len(), enabled);
        assert!(actions
            .iter()
            .all(|a| a.level == Level::Abs(30) && matches!(a.target, Target::Id(_))));
    }

    #[test]
    fn handle_guarda_perfiles_y_los_expone_al_menu() {
        let h = UiHandle::default();
        assert!(h.profile_names().is_empty());
        let accion = Action {
            target: Target::All,
            level: Level::Abs(20),
            fade_ms: 0,
        };
        h.set_profiles(vec![Perfil {
            nombre: "cine".into(),
            acciones: vec![accion.clone()],
        }]);
        assert_eq!(h.profile_names(), vec!["cine".to_string()]);
        assert_eq!(h.profile_actions(0), Some(vec![accion]));
        assert_eq!(h.profile_actions(3), None);
        let e = menu_entries(&h.profile_names(), false, false);
        assert!(e.iter().any(|x| matches!(
            x,
            MenuEntry::Item {
                action: MenuAction::Profile(0),
                ..
            }
        )));
    }

    #[test]
    fn handle_apaga_y_enciende_reglas_en_el_json_y_no_en_el_toml() {
        let dir = std::env::temp_dir().join(format!("brillotray-ui-t13-{}", std::process::id()));
        let toml = dir.join("config.toml");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&toml, brillo_core::config::default_config());
        let cfg =
            brillo_core::config::parse(brillo_core::config::default_config()).unwrap_or_default();
        let json = brillo_core::glue::disabled_path(&toml);

        let h = UiHandle::default();
        assert!(h.set_rule_enabled("noche", false).is_err(), "sin ruta");
        h.set_auto(&cfg, Some(json.clone()));
        assert!(h.auto_config().is_enabled("noche"));

        assert!(h.set_rule_enabled("noche", false).is_ok());
        assert!(!h.auto_config().is_enabled("noche"));
        assert!(load_disabled(&json).contains("noche"));
        // Una recarga (set_auto) conserva lo guardado.
        h.set_auto(&cfg, Some(json.clone()));
        assert!(!h.auto_config().is_enabled("noche"));
        // config.toml intacto.
        let texto = std::fs::read_to_string(&toml).unwrap_or_default();
        assert_eq!(texto, brillo_core::config::default_config());

        assert!(h.set_rule_enabled("noche", true).is_ok());
        assert!(h.auto_config().is_enabled("noche"));
        assert!(!json.exists(), "sin reglas apagadas no queda archivo");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn botones_de_perfil_con_y_sin_perfiles() {
        let h = UiHandle::default();
        assert!(auto_state::profile_buttons(&h.profile_names()).is_empty());
        let perfil = |n: &str| Perfil {
            nombre: n.into(),
            acciones: vec![Action {
                target: Target::All,
                level: Level::Abs(30),
                fade_ms: 0,
            }],
        };
        h.set_profiles(vec![perfil("cine"), perfil("lectura")]);
        let botones = auto_state::profile_buttons(&h.profile_names());
        assert_eq!(botones.len(), 2);
        assert_eq!(
            (botones[1].index, botones[1].label.as_str()),
            (1, "lectura")
        );
        // El índice del botón es el que resuelve profile_actions (mismo camino que el menú).
        assert!(h.profile_actions(botones[1].index).is_some());
        h.set_profiles(Vec::new());
        assert!(auto_state::profile_buttons(&h.profile_names()).is_empty());
    }

    #[test]
    fn una_regla_apagada_se_excluye_al_recargar_y_la_config_completa_la_conserva() {
        let dir = std::env::temp_dir().join(format!("brillotray-ui-t13x-{}", std::process::id()));
        let toml = dir.join("config.toml");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&toml, brillo_core::config::default_config());
        let json = brillo_core::glue::disabled_path(&toml);
        let (full, _) = brillo_core::glue::load_config_filtered(&toml, &json)
            .unwrap_or_else(|_| (Config::default(), Config::default()));
        let h = UiHandle::default();
        h.set_auto(&full, Some(json.clone()));
        assert!(h.set_rule_enabled("noche", false).is_ok());
        let (full2, activa) = brillo_core::glue::load_config_filtered(&toml, &json)
            .unwrap_or_else(|_| (Config::default(), Config::default()));
        assert_eq!(full2.reglas.len(), full.reglas.len());
        assert_eq!(activa.reglas.len(), full.reglas.len() - 1);
        assert!(activa.reglas.iter().all(|r| r.name != "noche"));
        // El panel sigue listando la regla (apagada) tras la recarga.
        h.set_auto(&full2, Some(json.clone()));
        let filas = h.auto_config().rule_rows();
        assert!(filas.iter().any(|f| f.name == "noche" && !f.enabled));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn handle_no_cambia_el_estado_si_no_puede_guardar() {
        let cfg =
            brillo_core::config::parse(brillo_core::config::default_config()).unwrap_or_default();
        let h = UiHandle::default();
        // La "carpeta" es un archivo: create_dir_all/escritura fallan.
        let file = std::env::temp_dir().join(format!("brillotray-ui-t13f-{}", std::process::id()));
        let _ = std::fs::write(&file, "x");
        h.set_auto(&cfg, Some(file.join("reglas-deshabilitadas.json")));
        assert!(h.set_rule_enabled("noche", false).is_err());
        assert!(h.auto_config().is_enabled("noche"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn panel_y_ventana_comparten_el_mismo_handle_y_los_sliders() {
        // T14: panel y ventana de ajustes usan el mismo UiHandle (Arc interno).
        let dir = std::env::temp_dir().join(format!("brillotray-ui-t14-{}", std::process::id()));
        let toml = dir.join("config.toml");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&toml, brillo_core::config::default_config());
        let cfg =
            brillo_core::config::parse(brillo_core::config::default_config()).unwrap_or_default();
        let json = brillo_core::glue::disabled_path(&toml);

        let handle = UiHandle::default();
        let del_panel = handle.clone();
        let de_la_ventana = handle.clone();
        handle.set_auto(&cfg, Some(json));
        // Apagar una regla desde la ventana se ve desde el panel.
        assert!(de_la_ventana.set_rule_enabled("noche", false).is_ok());
        assert!(!del_panel.auto_config().is_enabled("noche"));
        assert!(!handle.auto_config().is_enabled("noche"));
        // Perfiles: un solo origen para ambas.
        del_panel.set_profiles(vec![Perfil {
            nombre: "cine".into(),
            acciones: Vec::new(),
        }]);
        assert_eq!(de_la_ventana.profile_names(), vec!["cine".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);

        // Los sliders: mover uno en el panel actualiza el modelo de la ventana.
        let mut backend = MockBackend::two_monitors();
        let mons = backend.list().unwrap_or_default();
        let mut panel = PanelModel::from_monitors(&mons, false);
        let mut ventana = PanelModel::from_monitors(&mons, false);
        let afectadas = panel.set_percent(0, 12);
        let reflejadas = ventana.sync_from(&panel);
        assert_eq!(afectadas, reflejadas);
        assert_eq!(ventana.rows[0].percent, 12);
    }

    #[test]
    fn cerrar_la_ventana_no_emite_evento_de_salida() {
        use self::window_state::{WinCmd, WinEvent, WinState};
        // Lo único que envía la UI al motor para salir es Event::Quit, y solo
        // sale del ítem "Salir": ninguna acción de la ventana lo produce.
        let (tx, rx) = std::sync::mpsc::channel::<Event>();
        let mut win = WinState::default();
        for ev in [
            WinEvent::Open,
            WinEvent::Minimized,
            WinEvent::Restored,
            WinEvent::Close,
            WinEvent::Open,
            WinEvent::Close,
        ] {
            let cmd = win.apply(ev);
            assert!(!cmd.destroys());
            if cmd == WinCmd::Hide {
                assert!(win.exists(), "oculta, no destruida");
            }
        }
        for e in menu_entries(&[], false, false) {
            if let self::model::MenuEntry::Item { action, .. } = e {
                if action.quits_app() {
                    let _ = tx.send(Event::Quit);
                }
            }
        }
        // Exactamente un evento de salida: el del ítem "Salir".
        assert!(matches!(rx.try_recv(), Ok(Event::Quit)));
        assert!(rx.try_recv().is_err());
        // Salir sí destruye la ventana.
        assert!(win.apply(WinEvent::Quit).destroys());
    }

    #[test]
    fn handle_sin_ventana_no_falla() {
        let h = UiHandle::default();
        h.refresh();
        h.show_panel();
        h.quit();
    }

    #[test]
    #[cfg(not(windows))]
    fn fuera_de_windows_run_devuelve_error() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let ctx = UiContext::new(tx, Box::new(Vec::new));
        assert!(run(ctx).is_err());
    }
}
