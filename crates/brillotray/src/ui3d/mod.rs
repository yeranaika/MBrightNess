//! Bandeja y panel de BrilloTray (T7: RF-06, RF-07, RF-08, RF-23, RNF-06,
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

pub mod icon;
pub mod layout;
pub mod model;
pub mod theme;
pub mod throttle;

#[cfg(windows)]
mod panel;
#[cfg(windows)]
mod tray;

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use brillo_core::config::Perfil;
use brillo_core::engine::Event;
use brillo_core::model::{Action, MonitorInfo};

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
        assert!(tooltip(&mons).starts_with("BrilloTray — 1:"));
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
