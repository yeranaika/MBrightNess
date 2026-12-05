//! Parte solo-Windows de BrilloTray: backend DDC/CI, IDs estables, eventos
//! del sistema, atajos, named pipe, autoarranque e instancia única.
//!
//! En T0 este crate solo contiene el probe de compilación del supuesto 1
//! ([`probe`], `#[cfg(windows)]`). Los módulos reales (`ddc`, `ids`,
//! `events`, `hotkeys`, `pipe`, `autostart`, `single`) los agregan T4, T5 y T6.
//! En Linux el crate compila vacío.

#[cfg(windows)]
pub mod probe;

/// Named pipe del IPC y su cliente (T6).
#[cfg(windows)]
pub mod pipe;
