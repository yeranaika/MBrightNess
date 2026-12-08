//! Parte solo-Windows de MBrightNess: backend DDC/CI, IDs estables, eventos
//! del sistema, atajos, named pipe, autoarranque e instancia única.
//!
//! En T0 este crate solo tenía el probe del supuesto 1; T4 agregó [`ddc`] e
//! [`ids`] (lógica pura que también se prueba en Linux), T5 los módulos de
//! eventos (`events`, `hotkeys`, `watch`, `run`, `single`, `autostart`) y T6
//! el named pipe [`pipe`].

/// Backend DDC/CI (T4): lógica pura + `DdcBackend` en Windows.
pub mod ddc;
/// ID estable de monitor (RF-02, T4).
pub mod ids;
#[cfg(windows)]
pub mod probe;

/// Named pipe del IPC y su cliente (T6).
#[cfg(windows)]
pub mod pipe;

/// Atajos globales: parser `"Ctrl+Alt+Up"` y registro (T5).
pub mod hotkeys;

/// Eventos del sistema → `Event` del motor (T5).
pub mod events;

/// Vigilancia de `config.toml` con espera de 500 ms (T5).
pub mod watch;

/// Ejecución de programas de `ejecutar` (T5).
pub mod run;

/// Instancia única y mensaje "mostrar panel" (T5).
pub mod single;

/// "Iniciar con Windows" (clave `Run`) (T5).
pub mod autostart;
