//! Parte solo-Windows de BrilloTray: backend DDC/CI, IDs estables, eventos
//! del sistema, atajos, named pipe, autoarranque e instancia única.
//!
//! En T0 este crate solo contiene el probe de compilación del supuesto 1
//! ([`probe`], `#[cfg(windows)]`). Los módulos reales (`events`, `hotkeys`,
//! `pipe`, `autostart`, `single`) los agregan T5 y T6; T4 agrega [`ddc`] e
//! [`ids`], cuya lógica pura también compila y se prueba en Linux.

/// Backend DDC/CI (T4): lógica pura + `DdcBackend` en Windows.
pub mod ddc;
/// ID estable de monitor (RF-02, T4).
pub mod ids;
#[cfg(windows)]
pub mod probe;

/// Named pipe del IPC y su cliente (T6).
#[cfg(windows)]
pub mod pipe;
