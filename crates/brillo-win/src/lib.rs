//! Parte solo-Windows de BrilloTray: backend DDC/CI, IDs estables, eventos
//! del sistema, atajos, named pipe, autoarranque e instancia única.
//!
//! Los módulos de T5 (`events`, `hotkeys`, `watch`, `run`, `single`,
//! `autostart`) exponen su lógica pura en todas las plataformas (se prueba en
//! Linux) y la parte de la API de Windows bajo `#[cfg(windows)]`.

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
