//! Biblioteca del binario MBrightNess: expone la CLI y la UI para probarlas en Linux.
//! `main.rs`/`app.rs` (T10) las usan para el modo CLI y el modo bandeja.

/// API REST local en 127.0.0.1 (T16).
pub mod api;
/// Búsqueda y comparación de `MBRIGHTNESS_API_KEY` (T21).
pub mod apikey;
pub mod cli;
/// Bandeja y panel (T7).
pub mod ui3d;
