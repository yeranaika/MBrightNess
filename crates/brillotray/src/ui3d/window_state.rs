//! Ciclo de vida de la ventana de ajustes (T14), sin Win32.
//!
//! La ventana se crea una sola vez, se oculta al cerrarla (X) y solo se
//! destruye al salir de la app. Esta máquina de estados decide qué hacer con
//! la ventana en cada evento; el glue Win32 solo ejecuta el [`WinCmd`].

/// Dónde está la ventana de ajustes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WinState {
    /// Aún no se ha creado (se crea al primer "Ajustes").
    #[default]
    NotCreated,
    /// Creada pero oculta (tras cerrarla con la X).
    Hidden,
    /// Visible.
    Visible,
    /// Minimizada a la barra de tareas.
    Minimized,
    /// Destruida: la app está saliendo.
    Destroyed,
}

/// Qué le pasó a la ventana.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinEvent {
    /// El usuario pidió "Ajustes" (botón del panel o menú de bandeja).
    Open,
    /// `WM_CLOSE` (la X, Alt+F4 o "Cerrar" del menú del sistema).
    Close,
    /// La ventana quedó minimizada (`WM_SIZE` con `SIZE_MINIMIZED`).
    Minimized,
    /// La ventana volvió de minimizada (`WM_SIZE` con otro tamaño).
    Restored,
    /// La app sale (ítem "Salir" de la bandeja).
    Quit,
}

/// Orden para el glue Win32.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinCmd {
    /// Nada que hacer.
    None,
    /// Crear la ventana y mostrarla.
    Create,
    /// Mostrarla (`SW_SHOW`).
    Show,
    /// Sacarla de minimizada (`SW_RESTORE`).
    Restore,
    /// Ya está visible: traerla al frente.
    Focus,
    /// Ocultarla (`SW_HIDE`); NO destruirla.
    Hide,
    /// Destruirla (solo al salir de la app).
    Destroy,
}

impl WinCmd {
    /// `true` si la orden destruye la ventana.
    pub fn destroys(self) -> bool {
        self == WinCmd::Destroy
    }
}

impl WinState {
    /// Aplica `ev`, actualiza el estado y devuelve la orden a ejecutar.
    pub fn apply(&mut self, ev: WinEvent) -> WinCmd {
        use WinState::*;
        let (next, cmd) = match (*self, ev) {
            (Destroyed, _) => (Destroyed, WinCmd::None),
            (NotCreated, WinEvent::Open) => (Visible, WinCmd::Create),
            (Hidden, WinEvent::Open) => (Visible, WinCmd::Show),
            (Minimized, WinEvent::Open) => (Visible, WinCmd::Restore),
            (Visible, WinEvent::Open) => (Visible, WinCmd::Focus),
            (Visible | Minimized, WinEvent::Close) => (Hidden, WinCmd::Hide),
            (Visible, WinEvent::Minimized) => (Minimized, WinCmd::None),
            (Minimized, WinEvent::Restored) => (Visible, WinCmd::None),
            (NotCreated, WinEvent::Quit) => (Destroyed, WinCmd::None),
            (_, WinEvent::Quit) => (Destroyed, WinCmd::Destroy),
            (s, _) => (s, WinCmd::None),
        };
        *self = next;
        cmd
    }

    /// `true` mientras la ventana existe (visible, oculta o minimizada).
    pub fn exists(self) -> bool {
        matches!(
            self,
            WinState::Hidden | WinState::Visible | WinState::Minimized
        )
    }

    /// `true` si hay que mantener vivos los temporizadores de la ventana.
    pub fn is_shown(self) -> bool {
        matches!(self, WinState::Visible | WinState::Minimized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primera_apertura_crea_y_las_siguientes_muestran() {
        let mut w = WinState::default();
        assert_eq!(w.apply(WinEvent::Open), WinCmd::Create);
        assert_eq!(w, WinState::Visible);
        assert_eq!(w.apply(WinEvent::Open), WinCmd::Focus);
        assert_eq!(w.apply(WinEvent::Close), WinCmd::Hide);
        assert_eq!(w, WinState::Hidden);
        assert!(w.exists() && !w.is_shown());
        assert_eq!(w.apply(WinEvent::Open), WinCmd::Show);
        assert_eq!(w, WinState::Visible);
    }

    #[test]
    fn cerrar_oculta_y_nunca_destruye() {
        for start in [WinState::Visible, WinState::Minimized] {
            let mut w = start;
            let cmd = w.apply(WinEvent::Close);
            assert_eq!(cmd, WinCmd::Hide);
            assert!(!cmd.destroys());
            assert!(w.exists(), "la ventana sigue viva tras cerrarla");
        }
        // Cerrar algo ya oculto o inexistente no hace nada.
        let mut w = WinState::Hidden;
        assert_eq!(w.apply(WinEvent::Close), WinCmd::None);
        let mut w = WinState::NotCreated;
        assert_eq!(w.apply(WinEvent::Close), WinCmd::None);
        assert_eq!(w, WinState::NotCreated);
    }

    #[test]
    fn minimizar_es_estandar_y_abrir_la_restaura() {
        let mut w = WinState::Visible;
        assert_eq!(w.apply(WinEvent::Minimized), WinCmd::None);
        assert_eq!(w, WinState::Minimized);
        assert!(w.is_shown());
        assert_eq!(w.apply(WinEvent::Open), WinCmd::Restore);
        assert_eq!(w, WinState::Visible);
        assert_eq!(w.apply(WinEvent::Minimized), WinCmd::None);
        assert_eq!(w.apply(WinEvent::Restored), WinCmd::None);
        assert_eq!(w, WinState::Visible);
    }

    #[test]
    fn solo_salir_destruye() {
        for start in [WinState::Hidden, WinState::Visible, WinState::Minimized] {
            let mut w = start;
            assert!(w.apply(WinEvent::Quit).destroys());
            assert_eq!(w, WinState::Destroyed);
            assert!(!w.exists());
        }
        let mut w = WinState::NotCreated;
        assert_eq!(w.apply(WinEvent::Quit), WinCmd::None);
        // Tras destruirse no se reabre.
        assert_eq!(w.apply(WinEvent::Open), WinCmd::None);
        assert_eq!(w, WinState::Destroyed);
    }

    #[test]
    fn ningun_evento_de_ventana_distinto_de_quit_destruye() {
        let estados = [
            WinState::NotCreated,
            WinState::Hidden,
            WinState::Visible,
            WinState::Minimized,
        ];
        let eventos = [
            WinEvent::Open,
            WinEvent::Close,
            WinEvent::Minimized,
            WinEvent::Restored,
        ];
        for s in estados {
            for e in eventos {
                let mut w = s;
                assert!(!w.apply(e).destroys(), "{s:?} + {e:?}");
                assert_ne!(w, WinState::Destroyed);
            }
        }
    }
}
