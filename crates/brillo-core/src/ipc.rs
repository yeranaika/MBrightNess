//! Tipos y lógica del protocolo IPC: JSON por línea en la named pipe.
//!
//! Los tipos [`IpcRequest`] e [`IpcResponse`] son contrato de T0. T6 agrega el
//! sobre con versión (`"v":1`), la codificación, el cliente/servidor sobre un
//! flujo cualquiera, el parseo de argumentos de la CLI y el modo directo
//! (sin la app, RF-18).

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::backend::{BackendError, BrightnessBackend};
use crate::engine::Event;
use crate::model::{Action, Level, MonitorId, MonitorInfo, Target};

/// Versión del protocolo; viaja como `"v"` en cada mensaje.
pub const PROTOCOL_VERSION: u64 = 1;
/// Tamaño máximo de un mensaje (una línea) en bytes.
pub const MAX_LINE_BYTES: u64 = 64 * 1024;
/// Timeout de cliente: 2 s para recibir respuesta.
pub const CLIENT_TIMEOUT: Duration = Duration::from_secs(2);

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

impl IpcResponse {
    /// Respuesta correcta (`code` 0) con datos.
    pub fn ok(data: Value) -> Self {
        IpcResponse {
            ok: true,
            code: CODE_OK,
            data,
            error: None,
        }
    }

    /// Respuesta de error con su código RF-19 y mensaje.
    pub fn error(code: u8, message: impl Into<String>) -> Self {
        IpcResponse {
            ok: false,
            code,
            data: Value::Null,
            error: Some(message.into()),
        }
    }

    /// Código de salida del proceso para esta respuesta (RF-19): 0 si `ok`;
    /// si no, su `code`, nunca 0.
    pub fn exit_code(&self) -> i32 {
        if self.ok {
            0
        } else {
            i32::from(self.code.max(CODE_USAGE))
        }
    }
}

/// Error de protocolo al decodificar un mensaje.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    /// El mensaje no es JSON válido o no tiene la forma esperada.
    #[error("mensaje inválido: {0}")]
    Invalid(String),
    /// Falta `"v"` o no es la versión soportada.
    #[error("versión de protocolo no soportada (se esperaba v=1)")]
    UnsupportedVersion,
}

fn with_version<T: Serialize>(msg: &T) -> String {
    let mut value = serde_json::to_value(msg).unwrap_or(Value::Null);
    if let Value::Object(map) = &mut value {
        map.insert("v".into(), json!(PROTOCOL_VERSION));
    }
    value.to_string()
}

fn from_versioned<T: for<'de> Deserialize<'de>>(line: &str) -> Result<T, ProtocolError> {
    let value: Value =
        serde_json::from_str(line.trim()).map_err(|e| ProtocolError::Invalid(e.to_string()))?;
    if value.get("v").and_then(Value::as_u64) != Some(PROTOCOL_VERSION) {
        return Err(ProtocolError::UnsupportedVersion);
    }
    serde_json::from_value(value).map_err(|e| ProtocolError::Invalid(e.to_string()))
}

/// Serializa una petición como una línea JSON con `"v":1` (sin salto de línea).
pub fn encode_request(req: &IpcRequest) -> String {
    with_version(req)
}

/// Decodifica una línea JSON a [`IpcRequest`], exigiendo `"v":1`.
pub fn decode_request(line: &str) -> Result<IpcRequest, ProtocolError> {
    from_versioned(line)
}

/// Serializa una respuesta como una línea JSON con `"v":1` (sin salto de línea).
pub fn encode_response(resp: &IpcResponse) -> String {
    with_version(resp)
}

/// Decodifica una línea JSON a [`IpcResponse`], exigiendo `"v":1`.
pub fn decode_response(line: &str) -> Result<IpcResponse, ProtocolError> {
    from_versioned(line)
}

/// Fallo al hablar con la instancia en ejecución.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum ChannelError {
    /// No hay instancia escuchando: la CLI debe actuar directo (RF-18).
    #[error("la app no está en ejecución")]
    NotRunning,
    /// La app existe pero no respondió bien o a tiempo (código 5).
    #[error("la app no responde: {0}")]
    NoResponse(String),
}

/// Canal hacia la instancia en ejecución; lo implementa la named pipe en
/// Windows (`brillo_win::pipe::PipeClient`) y los dobles de prueba.
pub trait IpcChannel {
    /// Envía una petición y espera la respuesta.
    fn send(&mut self, req: &IpcRequest) -> Result<IpcResponse, ChannelError>;
}

/// Cliente sobre un flujo ya conectado: escribe una línea y lee otra.
pub fn call_stream<S: Read + Write>(
    stream: &mut S,
    req: &IpcRequest,
) -> Result<IpcResponse, ChannelError> {
    let no_response = |e: &dyn std::fmt::Display| ChannelError::NoResponse(e.to_string());
    let mut line = encode_request(req);
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|e| no_response(&e))?;
    let reply = read_line(stream).map_err(|e| no_response(&e))?;
    decode_response(&reply).map_err(|e| no_response(&e))
}

fn read_line<R: Read>(stream: &mut R) -> io::Result<String> {
    let mut reader = BufReader::new(stream.take(MAX_LINE_BYTES));
    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    if n == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "conexión cerrada sin mensaje",
        ));
    }
    Ok(line)
}

/// Atiende un mensaje en un flujo ya conectado: lee una petición, llama a
/// `handler` y escribe la respuesta. Un mensaje inválido recibe una respuesta
/// de uso incorrecto (código 1) sin llamar a `handler`.
pub fn serve_stream<S: Read + Write>(
    stream: &mut S,
    handler: impl FnOnce(IpcRequest) -> IpcResponse,
) -> io::Result<()> {
    let line = read_line(stream)?;
    let resp = match decode_request(&line) {
        Ok(req) => handler(req),
        Err(e) => IpcResponse::error(CODE_USAGE, e.to_string()),
    };
    let mut out = encode_response(&resp);
    out.push('\n');
    stream.write_all(out.as_bytes())?;
    stream.flush()
}

/// Entrega una petición al motor como [`Event::Ipc`] y espera su respuesta
/// hasta `timeout`; si el motor no contesta, responde con el código 5.
pub fn dispatch_to_engine(
    engine: &Sender<Event>,
    req: IpcRequest,
    timeout: Duration,
) -> IpcResponse {
    let (tx, rx) = channel();
    if engine.send(Event::Ipc(req, tx)).is_err() {
        return IpcResponse::error(CODE_NO_RESPONSE, "el motor no está disponible");
    }
    rx.recv_timeout(timeout)
        .unwrap_or_else(|_| IpcResponse::error(CODE_NO_RESPONSE, "el motor no respondió a tiempo"))
}

/// Interpreta un destino de la CLI: `todos`/`all`, un número 1..n o un alias.
pub fn parse_target(text: &str) -> Target {
    let t = text.trim();
    if t.eq_ignore_ascii_case("todos") || t.eq_ignore_ascii_case("all") {
        return Target::All;
    }
    match t.parse::<u8>() {
        Ok(n) => Target::Index(n),
        Err(_) => Target::Alias(t.to_string()),
    }
}

/// Interpreta un nivel de la CLI: `45` (absoluto) o `+10`/`-10` (relativo).
pub fn parse_level(text: &str) -> Result<Level, String> {
    let t = text.trim();
    let bad = || format!("valor de brillo inválido: \"{t}\" (use 0-100, +N o -N)");
    let relative = t.starts_with(['+', '-']);
    let digits = if relative { &t[1..] } else { t };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let n: i32 = t.parse().map_err(|_| bad())?;
    if relative {
        i8::try_from(n)
            .ok()
            .filter(|v| (-100..=100).contains(v))
            .map(Level::Rel)
            .ok_or_else(bad)
    } else {
        u8::try_from(n)
            .ok()
            .filter(|v| *v <= 100)
            .map(Level::Abs)
            .ok_or_else(bad)
    }
}

/// Interpreta asignaciones `destino=valor` (por ejemplo `principal=40`,
/// `todos=-10`) como acciones sin fade.
pub fn parse_assignments<S: AsRef<str>>(items: &[S]) -> Result<Vec<Action>, String> {
    items
        .iter()
        .map(|item| {
            let item = item.as_ref();
            let (target, level) = item
                .split_once('=')
                .filter(|(t, _)| !t.trim().is_empty())
                .ok_or_else(|| format!("se esperaba destino=valor, se recibió \"{item}\""))?;
            Ok(Action {
                target: parse_target(target),
                level: parse_level(level)?,
                fade_ms: 0,
            })
        })
        .collect()
}

fn code_for(err: &BackendError) -> u8 {
    match err {
        BackendError::NotFound(_) => CODE_MONITOR_NOT_FOUND,
        BackendError::NoDdc(_) | BackendError::Io(_) => CODE_DDC_FAILURE,
    }
}

fn monitor_json(m: &MonitorInfo) -> Value {
    json!({
        "index": m.index,
        "id": m.id,
        "alias": m.alias,
        "name": m.name,
        "ddc": m.ddc,
        "brightness": m.brightness,
    })
}

/// Resuelve un destino contra la lista de monitores. `aliases` mapea alias →
/// ID estable (sección `[monitores]`); también se usa el alias del propio
/// [`MonitorInfo`]. Devuelve los monitores afectados (vacío si no hay ninguno).
pub fn resolve_target<'a>(
    target: &Target,
    monitors: &'a [MonitorInfo],
    aliases: &HashMap<String, MonitorId>,
) -> Vec<&'a MonitorInfo> {
    match target {
        Target::All => monitors.iter().collect(),
        Target::Index(n) => monitors.iter().filter(|m| m.index == *n).collect(),
        Target::Id(id) => monitors.iter().filter(|m| &m.id == id).collect(),
        Target::Alias(a) => {
            let by_map = aliases.get(a);
            monitors
                .iter()
                .filter(|m| by_map == Some(&m.id) || m.alias.as_deref() == Some(a.as_str()))
                .collect()
        }
    }
}

fn describe(target: &Target) -> String {
    match target {
        Target::All => "todos".into(),
        Target::Index(n) => n.to_string(),
        Target::Alias(a) => a.clone(),
        Target::Id(id) => id.to_string(),
    }
}

/// Atiende una petición directamente sobre un backend, sin la app (RF-18).
///
/// Soporta `list`, `get`, `set` y `status`; `apply`, `pause`, `resume`,
/// `reload` y `rule` necesitan la app en ejecución y devuelven el código 5.
/// Un monitor que falla no detiene a los demás: la respuesta lleva el primer
/// error (con su código) y el resto se aplica igual.
pub fn handle_direct<B: BrightnessBackend + ?Sized>(
    backend: &mut B,
    aliases: &HashMap<String, MonitorId>,
    req: &IpcRequest,
) -> IpcResponse {
    let listed = match backend.list() {
        Ok(list) => list,
        Err(e) => return IpcResponse::error(code_for(&e), e.to_string()),
    };
    let monitors: Vec<MonitorInfo> = listed
        .into_iter()
        .map(|mut m| {
            if m.alias.is_none() {
                m.alias = aliases
                    .iter()
                    .find(|(_, id)| **id == m.id)
                    .map(|(a, _)| a.clone());
            }
            m
        })
        .collect();
    match req {
        IpcRequest::List => {
            IpcResponse::ok(Value::Array(monitors.iter().map(monitor_json).collect()))
        }
        IpcRequest::Status => IpcResponse::ok(json!({
            "running": false,
            "monitors": monitors.iter().map(monitor_json).collect::<Vec<_>>(),
        })),
        IpcRequest::Get { target } => {
            let found = resolve_target(target, &monitors, aliases);
            if found.is_empty() {
                return IpcResponse::error(
                    CODE_MONITOR_NOT_FOUND,
                    format!("monitor no encontrado: {}", describe(target)),
                );
            }
            IpcResponse::ok(Value::Array(found.into_iter().map(monitor_json).collect()))
        }
        IpcRequest::Set { actions } => direct_set(backend, aliases, &monitors, actions),
        IpcRequest::Apply
        | IpcRequest::Pause
        | IpcRequest::Resume
        | IpcRequest::Reload
        | IpcRequest::Rule { .. } => IpcResponse::error(
            CODE_NO_RESPONSE,
            "este comando requiere la app en ejecución",
        ),
    }
}

fn direct_set<B: BrightnessBackend + ?Sized>(
    backend: &mut B,
    aliases: &HashMap<String, MonitorId>,
    monitors: &[MonitorInfo],
    actions: &[Action],
) -> IpcResponse {
    let mut applied = Vec::new();
    let mut first_error: Option<(u8, String)> = None;
    for action in actions {
        let found = resolve_target(&action.target, monitors, aliases);
        if found.is_empty() {
            first_error.get_or_insert((
                CODE_MONITOR_NOT_FOUND,
                format!("monitor no encontrado: {}", describe(&action.target)),
            ));
            continue;
        }
        for m in found {
            let target_pct = match action.level {
                Level::Abs(v) => Ok(v.min(100)),
                Level::Rel(d) => backend
                    .get(&m.id)
                    .map(|cur| (i16::from(cur) + i16::from(d)).clamp(0, 100) as u8),
            };
            match target_pct.and_then(|pct| backend.set(&m.id, pct).map(|()| pct)) {
                Ok(pct) => applied.push(json!({"index": m.index, "id": m.id, "brightness": pct})),
                Err(e) => {
                    first_error.get_or_insert((code_for(&e), e.to_string()));
                }
            }
        }
    }
    match first_error {
        None => IpcResponse::ok(Value::Array(applied)),
        Some((code, msg)) => {
            let mut resp = IpcResponse::error(code, msg);
            resp.data = Value::Array(applied);
            resp
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::BackendError;
    use crate::mock::{MockBackend, MockOp};
    use crate::model::{Level, MonitorId};

    fn principal() -> MonitorId {
        MonitorId("SAM-7123-DP1".into())
    }

    fn todas_las_peticiones() -> Vec<IpcRequest> {
        vec![
            IpcRequest::List,
            IpcRequest::Get {
                target: Target::All,
            },
            IpcRequest::Get {
                target: Target::Index(2),
            },
            IpcRequest::Get {
                target: Target::Alias("principal".into()),
            },
            IpcRequest::Set {
                actions: vec![
                    Action {
                        target: Target::Id(principal()),
                        level: Level::Rel(-20),
                        fade_ms: 0,
                    },
                    Action {
                        target: Target::All,
                        level: Level::Abs(40),
                        fade_ms: 500,
                    },
                ],
            },
            IpcRequest::Apply,
            IpcRequest::Pause,
            IpcRequest::Resume,
            IpcRequest::Reload,
            IpcRequest::Status,
            IpcRequest::Rule {
                name: "noche".into(),
            },
        ]
    }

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

    #[test]
    fn ida_y_vuelta_de_cada_peticion_con_version() {
        for req in todas_las_peticiones() {
            let line = encode_request(&req);
            assert!(!line.contains('\n'), "una sola línea: {line}");
            let v: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(v["v"], 1, "cada mensaje lleva v=1: {line}");
            assert_eq!(decode_request(&line).unwrap(), req, "{line}");
        }
    }

    #[test]
    fn ida_y_vuelta_de_las_respuestas() {
        let respuestas = [
            IpcResponse::ok(json!([{"index": 1}])),
            IpcResponse::error(CODE_DDC_FAILURE, "falló"),
            IpcResponse::error(CODE_MONITOR_NOT_FOUND, "no existe"),
        ];
        for resp in respuestas {
            let line = encode_response(&resp);
            let v: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(v["v"], 1);
            assert_eq!(decode_response(&line).unwrap(), resp);
        }
    }

    #[test]
    fn version_ausente_o_distinta_se_rechaza() {
        assert_eq!(
            decode_request(r#"{"op":"list"}"#),
            Err(ProtocolError::UnsupportedVersion)
        );
        assert_eq!(
            decode_request(r#"{"v":2,"op":"list"}"#),
            Err(ProtocolError::UnsupportedVersion)
        );
        assert_eq!(
            decode_response(r#"{"v":9,"ok":true,"code":0,"data":null,"error":null}"#),
            Err(ProtocolError::UnsupportedVersion)
        );
    }

    #[test]
    fn mensajes_malformados_se_rechazan() {
        assert!(matches!(
            decode_request("no es json"),
            Err(ProtocolError::Invalid(_))
        ));
        assert!(matches!(
            decode_request(r#"{"v":1,"op":"explotar"}"#),
            Err(ProtocolError::Invalid(_))
        ));
        assert!(matches!(
            decode_request(r#"{"v":1,"op":"rule"}"#),
            Err(ProtocolError::Invalid(_))
        ));
    }

    #[test]
    fn codigos_de_salida_de_las_respuestas() {
        assert_eq!(IpcResponse::ok(Value::Null).exit_code(), 0);
        for code in 1..=5u8 {
            assert_eq!(IpcResponse::error(code, "x").exit_code(), i32::from(code));
        }
        // Un error con code 0 nunca debe salir como éxito.
        assert_eq!(IpcResponse::error(0, "x").exit_code(), 1);
    }

    #[test]
    fn parse_level_valido_e_invalido() {
        assert_eq!(parse_level("0"), Ok(Level::Abs(0)));
        assert_eq!(parse_level("100"), Ok(Level::Abs(100)));
        assert_eq!(parse_level("+10"), Ok(Level::Rel(10)));
        assert_eq!(parse_level("-10"), Ok(Level::Rel(-10)));
        for bad in ["101", "+", "-", "", "abc", "1.5", "+101", "-101", "999999"] {
            assert!(parse_level(bad).is_err(), "{bad:?} debe ser inválido");
        }
    }

    #[test]
    fn parse_assignments_destinos_y_errores() {
        let acts = parse_assignments(&["principal=40", "2=+10", "todos=-5"]).unwrap();
        assert_eq!(acts[0].target, Target::Alias("principal".into()));
        assert_eq!(acts[0].level, Level::Abs(40));
        assert_eq!(acts[1].target, Target::Index(2));
        assert_eq!(acts[1].level, Level::Rel(10));
        assert_eq!(acts[2].target, Target::All);
        assert_eq!(acts[2].level, Level::Rel(-5));
        assert!(parse_assignments(&["sin-igual"]).is_err());
        assert!(parse_assignments(&["=40"]).is_err());
        assert!(parse_assignments(&["principal=abc"]).is_err());
    }

    fn aliases() -> HashMap<String, MonitorId> {
        HashMap::from([("principal".to_string(), principal())])
    }

    fn set_req(target: Target, level: Level) -> IpcRequest {
        IpcRequest::Set {
            actions: vec![Action {
                target,
                level,
                fade_ms: 0,
            }],
        }
    }

    #[test]
    fn directo_set_absoluto_y_relativo_acotado() {
        let mut b = MockBackend::two_monitors();
        let r = handle_direct(
            &mut b,
            &aliases(),
            &set_req(Target::Alias("principal".into()), Level::Abs(40)),
        );
        assert!(r.ok, "{r:?}");
        assert_eq!(b.brightness_of(&principal()), Some(40));
        assert_eq!(
            b.brightness_of(&MonitorId("GSM-5B7F-HDMI1".into())),
            Some(60)
        );
        let r = handle_direct(
            &mut b,
            &aliases(),
            &set_req(Target::Index(1), Level::Rel(-90)),
        );
        assert!(r.ok);
        assert_eq!(b.brightness_of(&principal()), Some(0));
    }

    #[test]
    fn directo_list_get_y_status() {
        let mut b = MockBackend::two_monitors();
        let r = handle_direct(&mut b, &aliases(), &IpcRequest::List);
        assert_eq!(r.data.as_array().unwrap().len(), 2);
        let r = handle_direct(
            &mut b,
            &aliases(),
            &IpcRequest::Get {
                target: Target::Index(2),
            },
        );
        assert_eq!(r.data[0]["brightness"], 60);
        let r = handle_direct(&mut b, &aliases(), &IpcRequest::Status);
        assert_eq!(r.data["running"], false);
    }

    #[test]
    fn directo_monitor_inexistente_da_codigo_2() {
        let mut b = MockBackend::two_monitors();
        let r = handle_direct(
            &mut b,
            &aliases(),
            &set_req(Target::Index(9), Level::Abs(10)),
        );
        assert!(!r.ok);
        assert_eq!(r.code, CODE_MONITOR_NOT_FOUND);
        let r = handle_direct(
            &mut b,
            &aliases(),
            &IpcRequest::Get {
                target: Target::Alias("fantasma".into()),
            },
        );
        assert_eq!(r.code, CODE_MONITOR_NOT_FOUND);
    }

    #[test]
    fn directo_fallo_ddc_da_codigo_3_y_el_otro_monitor_se_aplica() {
        let mut b = MockBackend::two_monitors();
        b.fail_next(
            MockOp::Set,
            Some(principal()),
            BackendError::Io("boom".into()),
        );
        let r = handle_direct(&mut b, &aliases(), &set_req(Target::All, Level::Abs(33)));
        assert!(!r.ok);
        assert_eq!(r.code, CODE_DDC_FAILURE);
        assert_eq!(
            b.brightness_of(&MonitorId("GSM-5B7F-HDMI1".into())),
            Some(33)
        );
        assert_eq!(r.data.as_array().unwrap().len(), 1);
    }

    #[test]
    fn directo_sin_ddc_da_codigo_3() {
        let mut b = MockBackend::two_monitors();
        assert!(b.set_ddc(&principal(), false));
        let r = handle_direct(
            &mut b,
            &aliases(),
            &set_req(Target::Index(1), Level::Abs(10)),
        );
        assert_eq!(r.code, CODE_DDC_FAILURE);
    }

    #[test]
    fn directo_comandos_que_requieren_la_app_dan_codigo_5() {
        let mut b = MockBackend::two_monitors();
        for req in [
            IpcRequest::Apply,
            IpcRequest::Pause,
            IpcRequest::Resume,
            IpcRequest::Reload,
            IpcRequest::Rule { name: "x".into() },
        ] {
            let r = handle_direct(&mut b, &aliases(), &req);
            assert_eq!(r.code, CODE_NO_RESPONSE, "{req:?}");
        }
    }

    #[test]
    fn dispatch_responde_el_motor_y_da_codigo_5_si_no() {
        let (tx, rx) = channel::<Event>();
        let engine = std::thread::spawn(move || {
            if let Ok(Event::Ipc(req, reply)) = rx.recv() {
                assert_eq!(req, IpcRequest::Pause);
                let _ = reply.send(IpcResponse::ok(json!("pausado")));
            }
        });
        let r = dispatch_to_engine(&tx, IpcRequest::Pause, Duration::from_secs(2));
        assert!(r.ok);
        engine.join().unwrap();
        // Motor caído: el receptor ya no existe.
        let r = dispatch_to_engine(&tx, IpcRequest::Pause, Duration::from_millis(50));
        assert_eq!(r.code, CODE_NO_RESPONSE);
        // Motor vivo pero mudo.
        let (tx, _rx) = channel::<Event>();
        let r = dispatch_to_engine(&tx, IpcRequest::Pause, Duration::from_millis(50));
        assert_eq!(r.code, CODE_NO_RESPONSE);
    }

    #[cfg(unix)]
    #[test]
    fn cliente_y_servidor_sobre_un_flujo_real() {
        use std::os::unix::net::UnixStream;
        for req in todas_las_peticiones() {
            let (mut cli, mut srv) = UnixStream::pair().unwrap();
            let expected = req.clone();
            let server = std::thread::spawn(move || {
                serve_stream(&mut srv, |got| {
                    assert_eq!(got, expected);
                    IpcResponse::ok(json!("eco"))
                })
                .unwrap();
            });
            let resp = call_stream(&mut cli, &req).unwrap();
            assert_eq!(resp, IpcResponse::ok(json!("eco")));
            server.join().unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn servidor_rechaza_mensaje_invalido_con_codigo_1() {
        use std::os::unix::net::UnixStream;
        let (mut cli, mut srv) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            serve_stream(&mut srv, |_| panic!("no debe llamarse")).unwrap();
        });
        cli.write_all(b"basura\n").unwrap();
        let reply = read_line(&mut cli).unwrap();
        let resp = decode_response(&reply).unwrap();
        assert_eq!(resp.code, CODE_USAGE);
        server.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cliente_con_servidor_mudo_o_cerrado_da_no_response() {
        use std::os::unix::net::UnixStream;
        let (mut cli, srv) = UnixStream::pair().unwrap();
        drop(srv);
        assert!(matches!(
            call_stream(&mut cli, &IpcRequest::List),
            Err(ChannelError::NoResponse(_))
        ));
    }
}
