//! Núcleo de BrilloTray, en Rust puro.
//!
//! Compila y se prueba en Linux (`cargo test -p brillo-core`). Contiene los
//! contratos compartidos por todas las tareas (modelo, backend, motor, IPC),
//! el reloj inyectable, el backend simulado y el logger rotado.
//!
//! Los contratos de [`model`], [`backend`], [`engine`] e [`ipc`] los fija T0 y
//! solo el orquestador puede cambiarlos.

pub mod backend;
pub mod clock;
/// Parser y validación de `config.toml` (T1).
pub mod config;
pub mod engine;
pub mod ipc;
pub mod log;
pub mod mock;
pub mod model;
