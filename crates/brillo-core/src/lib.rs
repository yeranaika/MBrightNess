//! Núcleo de MBrightNess, en Rust puro.
//!
//! Compila y se prueba en Linux (`cargo test -p brillo-core`). Contiene los
//! contratos compartidos por todas las tareas (modelo, backend, motor, IPC),
//! el reloj inyectable, el backend simulado y el logger rotado.
//!
//! [`scheduler`] decide qué regla de estado rige y cuándo es la siguiente;
//! [`sun`] calcula amanecer y atardecer (algoritmo NOAA, sin red).
//!
//! Los contratos de [`model`], [`backend`], [`engine`] e [`ipc`] los fija T0 y
//! solo el orquestador puede cambiarlos.

pub mod backend;
pub mod clock;
/// Parser y validación de `config.toml` (T1).
pub mod config;
/// Agrega reglas por intervalo a `config.toml` sin reformatearlo (T15).
pub mod config_write;
pub mod engine;
/// Fades de brillo con pasos limitados (T3).
pub mod fade;
/// Lectura de la config desde disco y texto de los globos de error (T10).
pub mod glue;
pub mod ipc;
pub mod log;
pub mod mock;
pub mod model;
/// Rutas de la config: `%APPDATA%` o modo portable (T10).
pub mod paths;
pub mod scheduler;
pub mod sun;
/// Trabajador DDC: agrupa los `Set`, escribe al backend y registra el resultado (T10).
pub mod worker;
