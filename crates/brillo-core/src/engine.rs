//! Tipos del motor de reglas (contrato de T0).
//!
//! La lógica del bucle (`run`), los fades y el override manual los implementa
//! T3 en este mismo archivo.

use std::sync::mpsc::Sender;

use crate::ipc::{IpcRequest, IpcResponse};
use crate::model::{Action, MonitorId, RunSpec};

/// Evento que recibe el hilo motor desde la UI, el sistema o la pipe.
#[derive(Clone, Debug)]
pub enum Event {
    /// Despertar por tiempo (próximo disparador horario o paso de fade).
    Tick,
    /// La app acaba de iniciar.
    Startup,
    /// Se desbloqueó la sesión.
    Unlock,
    /// El equipo volvió de suspensión.
    Resume,
    /// Cambió la configuración de monitores.
    DisplayChange,
    /// Cambió la app en primer plano.
    Foreground {
        /// Nombre del ejecutable en primer plano, por ejemplo `"eldenring.exe"`.
        exe: String,
    },
    /// Se pulsó un atajo global registrado.
    Hotkey {
        /// ID con que se registró el atajo (`RegisterHotKey`).
        id: u32,
    },
    /// Cambio manual del usuario (slider o atajo); activa el override (RF-14).
    Manual {
        /// Acciones a aplicar.
        actions: Vec<Action>,
    },
    /// `config.toml` cambió y fue recargado.
    ConfigChanged,
    /// Pausar la automatización.
    PauseAuto,
    /// Reanudar la automatización.
    ResumeAuto,
    /// Petición de la named pipe o la CLI; la respuesta se envía por el `Sender`.
    Ipc(IpcRequest, Sender<IpcResponse>),
    /// Terminar el hilo motor.
    Quit,
}

/// Orden que el motor envía al hilo trabajador DDC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Fijar el brillo de un monitor (porcentaje ya resuelto y acotado a 0..=100).
    Set {
        /// Monitor destino.
        id: MonitorId,
        /// Porcentaje 0..=100.
        pct: u8,
    },
    /// Volver a enumerar monitores y leer su brillo.
    Refresh,
    /// Ejecutar un programa o script (RF-16).
    Run(RunSpec),
}
