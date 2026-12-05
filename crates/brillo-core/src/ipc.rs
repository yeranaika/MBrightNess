//! Tipos del protocolo IPC (contrato de T0): JSON por línea en la named pipe.
//!
//! El sobre con versión (`"v":1`), la serialización y el cliente/servidor los
//! implementa T6.

use serde::{Deserialize, Serialize};

use crate::model::{Action, Target};

/// Código de respuesta: todo bien (coincide con los códigos de salida de RF-19).
pub const CODE_OK: u8 = 0;
/// Código de respuesta: uso incorrecto.
pub const CODE_USAGE: u8 = 1;
/// Código de respuesta: monitor no encontrado.
pub const CODE_MONITOR_NOT_FOUND: u8 = 2;
/// Código de respuesta: fallo DDC.
pub const CODE_DDC_FAILURE: u8 = 3;
/// Código de respuesta: error de config.
pub const CODE_CONFIG_ERROR: u8 = 4;
/// Código de respuesta: la app no responde.
pub const CODE_NO_RESPONSE: u8 = 5;

/// Petición de un cliente (CLI o script) a la instancia en ejecución (RF-17).
///
/// Se serializa con etiqueta interna `"op"` en snake_case, por ejemplo
/// `{"op":"rule","name":"noche"}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum IpcRequest {
    /// `brillotray list`: lista de monitores.
    List,
    /// `brillotray get`: brillo de los monitores indicados.
    Get {
        /// Monitores a consultar ([`Target::All`] para todos).
        target: Target,
    },
    /// `brillotray set`: aplica acciones de brillo (cuenta como cambio manual).
    Set {
        /// Acciones a aplicar.
        actions: Vec<Action>,
    },
    /// `brillotray apply`: aplica ahora las reglas vigentes.
    Apply,
    /// `brillotray pause`: pausa la automatización.
    Pause,
    /// `brillotray resume`: reanuda la automatización.
    Resume,
    /// `brillotray reload`: recarga `config.toml`.
    Reload,
    /// `brillotray status`: estado de la app.
    Status,
    /// `brillotray rule <nombre>`: ejecuta una regla por nombre.
    Rule {
        /// Nombre de la regla.
        name: String,
    },
}

/// Respuesta de la instancia en ejecución a una [`IpcRequest`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IpcResponse {
    /// `true` si la petición se atendió sin errores.
    pub ok: bool,
    /// Código de salida según RF-19 (ver constantes `CODE_*`).
    pub code: u8,
    /// Datos de respuesta (lista de monitores, estado, etc.).
    pub data: serde_json::Value,
    /// Mensaje de error legible, si `ok` es `false`.
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Level, MonitorId};

    #[test]
    fn formato_json_de_las_peticiones() {
        let rule = IpcRequest::Rule {
            name: "noche".into(),
        };
        assert_eq!(
            serde_json::to_string(&rule).unwrap(),
            r#"{"op":"rule","name":"noche"}"#
        );
        assert_eq!(
            serde_json::to_string(&IpcRequest::List).unwrap(),
            r#"{"op":"list"}"#
        );
        let set = IpcRequest::Set {
            actions: vec![Action {
                target: Target::Id(MonitorId("SAM-7123-DP1".into())),
                level: Level::Rel(-20),
                fade_ms: 0,
            }],
        };
        let json = serde_json::to_string(&set).unwrap();
        assert_eq!(serde_json::from_str::<IpcRequest>(&json).unwrap(), set);
        let get: IpcRequest = serde_json::from_str(r#"{"op":"get","target":"all"}"#).unwrap();
        assert_eq!(
            get,
            IpcRequest::Get {
                target: Target::All
            }
        );
    }
}
