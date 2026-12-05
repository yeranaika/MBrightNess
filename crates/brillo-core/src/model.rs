//! Modelo de datos compartido: monitores, objetivos, niveles, acciones,
//! disparadores y reglas.
//!
//! Contrato de T0: los tipos y sus campos no se cambian sin pasar por el
//! orquestador.

use std::fmt;

use chrono::{NaiveTime, Weekday};
use serde::{Deserialize, Serialize};

/// ID estable de un monitor: fabricante EDID + código de producto + conector
/// (RF-02), por ejemplo `"SAM-7123-DP1"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MonitorId(pub String);

impl fmt::Display for MonitorId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Datos de un monitor físico tal como los entrega el backend (RF-01).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    /// Número 1..n, en orden estable por ID.
    pub index: u8,
    /// ID estable (RF-02).
    pub id: MonitorId,
    /// Alias definido en `[monitores]` de `config.toml`, si existe.
    pub alias: Option<String>,
    /// Nombre amigable EDID.
    pub name: String,
    /// `true` si el monitor responde a DDC/CI.
    pub ddc: bool,
    /// Brillo actual 0..=100, si se pudo leer.
    pub brightness: Option<u8>,
}

/// A qué monitores apunta una acción (RF-10).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// Todos los monitores.
    All,
    /// Monitor por número (1..n).
    Index(u8),
    /// Monitor por alias de `[monitores]`; se resuelve por ID estable.
    Alias(String),
    /// Monitor por ID estable.
    Id(MonitorId),
}

/// Nivel de brillo de una acción (RF-11). El resultado final se acota a 0..=100.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Valor absoluto en porcentaje (0..=100).
    Abs(u8),
    /// Valor relativo al brillo real leído ("+10" → `Rel(10)`, "-10" → `Rel(-10)`).
    Rel(i8),
}

/// Una acción de brillo sobre uno o varios monitores.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Action {
    /// Monitores afectados.
    pub target: Target,
    /// Nivel a aplicar.
    pub level: Level,
    /// Duración de la transición en milisegundos (0 = inmediata) (RF-12).
    pub fade_ms: u32,
}

/// Conjunto de días de la semana en que una regla de estado aplica.
///
/// Máscara de bits: bit 0 = lunes … bit 6 = domingo (mismo orden que
/// [`Weekday::num_days_from_monday`]). Los bits 7 en adelante se ignoran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DaySet(pub u8);

impl DaySet {
    /// Ningún día.
    pub const NONE: DaySet = DaySet(0);
    /// Todos los días (`dias = "todos"`, valor por defecto).
    pub const ALL: DaySet = DaySet(0b0111_1111);
    /// Lunes a viernes (`dias = "lun-vie"`).
    pub const WEEKDAYS: DaySet = DaySet(0b0001_1111);
    /// Sábado y domingo (`dias = "sab-dom"`).
    pub const WEEKEND: DaySet = DaySet(0b0110_0000);

    /// Devuelve `true` si el día está en el conjunto.
    pub fn contains(self, day: Weekday) -> bool {
        self.0 & (1 << day.num_days_from_monday()) != 0
    }

    /// Devuelve una copia del conjunto con el día agregado.
    #[must_use]
    pub fn with(self, day: Weekday) -> DaySet {
        DaySet(self.0 | (1 << day.num_days_from_monday()))
    }
}

impl Default for DaySet {
    fn default() -> Self {
        DaySet::ALL
    }
}

/// Tipo de evento solar para disparadores `amanecer`/`atardecer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SunKind {
    /// Amanecer.
    Sunrise,
    /// Atardecer.
    Sunset,
}

/// Programa o script que ejecuta una regla (`ejecutar`, RF-16, semántica 9).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RunSpec {
    /// Línea de comando tal cual aparece en `ejecutar` (ruta y argumentos).
    pub command: String,
    /// Tiempo máximo de ejecución en milisegundos (por defecto 30 000).
    pub timeout_ms: u32,
}

impl RunSpec {
    /// Timeout por defecto de RF-16: 30 s.
    pub const DEFAULT_TIMEOUT_MS: u32 = 30_000;

    /// Crea un `RunSpec` con el timeout por defecto.
    pub fn new(command: impl Into<String>) -> Self {
        RunSpec {
            command: command.into(),
            timeout_ms: Self::DEFAULT_TIMEOUT_MS,
        }
    }
}

/// Disparador de una regla (RF-09).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// Regla de estado a una hora fija (`cuando = "07:30"`).
    Time {
        /// Hora local.
        at: NaiveTime,
        /// Días en que aplica.
        days: DaySet,
    },
    /// Regla de estado relativa al sol (`cuando = "atardecer+30"`).
    Sun {
        /// Amanecer o atardecer.
        kind: SunKind,
        /// Desfase en minutos (puede ser negativo).
        offset_min: i32,
        /// Días en que aplica.
        days: DaySet,
    },
    /// Al iniciar la app (`cuando = "inicio"`).
    Startup,
    /// Al desbloquear la sesión (`cuando = "desbloqueo"`).
    Unlock,
    /// Al volver de suspensión (`cuando = "reanudar"`).
    Resume,
    /// Al cambiar la configuración de monitores (`cuando = "cambio_monitores"`).
    DisplayChange,
    /// Mientras una app está en primer plano (`cuando = "app:x.exe"`); revierte al salir.
    Foreground {
        /// Nombre del ejecutable, por ejemplo `"eldenring.exe"`.
        exe: String,
    },
    /// Al pulsar un atajo de teclado.
    Hotkey {
        /// Combinación textual, por ejemplo `"Ctrl+Alt+Up"`.
        combo: String,
    },
}

/// Regla de automatización definida en `config.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rule {
    /// Nombre único de la regla.
    pub name: String,
    /// Cuándo se dispara.
    pub trigger: Trigger,
    /// Acciones de brillo que aplica.
    pub actions: Vec<Action>,
    /// Programa a ejecutar, si la regla tiene `ejecutar`.
    pub run: Option<RunSpec>,
    /// `false` si la regla está deshabilitada.
    pub enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dayset_lun_vie_no_incluye_fin_de_semana() {
        assert!(DaySet::WEEKDAYS.contains(Weekday::Mon));
        assert!(DaySet::WEEKDAYS.contains(Weekday::Fri));
        assert!(!DaySet::WEEKDAYS.contains(Weekday::Sat));
        assert!(!DaySet::WEEKDAYS.contains(Weekday::Sun));
        assert_eq!(
            DaySet::NONE.with(Weekday::Sat).with(Weekday::Sun),
            DaySet::WEEKEND
        );
        assert_eq!(DaySet::default(), DaySet::ALL);
    }

    #[test]
    fn monitor_id_display() {
        assert_eq!(MonitorId("SAM-7123-DP1".into()).to_string(), "SAM-7123-DP1");
    }
}
