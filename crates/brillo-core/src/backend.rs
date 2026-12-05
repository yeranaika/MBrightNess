//! Contrato del backend de brillo: lo implementan `DdcBackend` (T4, Windows)
//! y [`crate::mock::MockBackend`] (pruebas).

use crate::model::{MonitorId, MonitorInfo};

/// Acceso al brillo de los monitores físicos.
///
/// Su único dueño es el hilo trabajador DDC; por eso basta con `Send`.
pub trait BrightnessBackend: Send {
    /// Enumera los monitores físicos con su estado actual (RF-01).
    fn list(&mut self) -> Result<Vec<MonitorInfo>, BackendError>;
    /// Lee el brillo actual de un monitor, en porcentaje 0..=100 (RF-03).
    fn get(&mut self, id: &MonitorId) -> Result<u8, BackendError>;
    /// Fija el brillo de un monitor, en porcentaje 0..=100 (RF-03).
    fn set(&mut self, id: &MonitorId, pct: u8) -> Result<(), BackendError>;
}

/// Errores del backend de brillo.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    /// No existe un monitor con ese ID.
    #[error("monitor no encontrado: {0}")]
    NotFound(MonitorId),
    /// El monitor existe pero no responde a DDC/CI (RF-05).
    #[error("el monitor {0} no soporta DDC/CI")]
    NoDdc(MonitorId),
    /// Fallo de E/S o de la API del sistema, con su descripción.
    #[error("error de E/S: {0}")]
    Io(String),
}
