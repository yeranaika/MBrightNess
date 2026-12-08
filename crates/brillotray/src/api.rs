//! API REST local (T16): servidor HTTP/1.1 mínimo en `127.0.0.1`.
//!
//! Hilo propio con `std::net::TcpListener` y un parser de peticiones mínimo
//! (sin dependencias nuevas). Cada petición se traduce a una [`IpcRequest`] y
//! se entrega al motor por el mismo camino que usa la CLI
//! ([`dispatch_to_engine`] → `Event::Ipc`), de modo que no se duplica lógica de
//! negocio. Las respuestas usan el formato de la CLI
//! `{"ok","code","data","error"}` con los mismos códigos (0..5).
//!
//! Ningún fallo de red o de parseo puede tumbar la app: todo se registra y se
//! sigue. Si ningún puerto sirve, la API queda apagada.
//!
//! | Método | Ruta | Cuerpo |
//! |---|---|---|
//! | GET | `/salud` | — |
//! | GET | `/estado`, `/monitores` | — |
//! | POST | `/brillo` | `{"valor":40}` o `{"todos":40,"principal":30}` |
//! | POST | `/pausar`, `/reanudar`, `/aplicar` | — |
//! | POST | `/regla`, `/perfil` | `{"nombre":"noche"}` |
//!
//! Toda petición exige la clave `MBRIGHTNESS_API_KEY` (T21) en la cabecera
//! `X-Api-Key` o `Authorization: Bearer`; sin clave configurada la API queda
//! cerrada (fail-closed). Véase [`crate::apikey`].

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::apikey;
use brillo_core::config::Api;
use brillo_core::engine::Event;
use brillo_core::ipc::{
    dispatch_to_engine, parse_assignments, IpcRequest, IpcResponse, CLIENT_TIMEOUT,
    CODE_CONFIG_ERROR, CODE_DDC_FAILURE, CODE_MONITOR_NOT_FOUND, CODE_NO_RESPONSE, CODE_OK,
    CODE_USAGE,
};
use brillo_core::log::Level;
use brillo_core::worker::LogSink;
use serde_json::{json, Map, Value};

/// Tamaño máximo del cuerpo de una petición.
pub const MAX_BODY: usize = 4096;
/// Tamaño máximo de la línea de petición y las cabeceras en conjunto.
const MAX_HEAD_BYTES: usize = 8 * 1024;
/// Número máximo de cabeceras.
const MAX_HEADERS: usize = 64;
/// Timeout de cada lectura/escritura del socket.
const IO_TIMEOUT: Duration = Duration::from_secs(2);
/// Tiempo total máximo para recibir una petición completa.
const REQUEST_DEADLINE: Duration = Duration::from_secs(5);
/// Conexiones atendidas a la vez; el resto recibe 503.
const MAX_CONNECTIONS: usize = 8;
/// Puertos que se prueban a partir del configurado.
const PORT_ATTEMPTS: u16 = 5;
/// Espera máxima de la respuesta del motor.
const ENGINE_TIMEOUT: Duration = CLIENT_TIMEOUT;

/// Cómo se entrega una petición al motor (en producción, `Event::Ipc`).
pub type Dispatch = Arc<dyn Fn(IpcRequest) -> IpcResponse + Send + Sync>;

// ---------------------------------------------------------------------------
// HTTP: peticiones y respuestas
// ---------------------------------------------------------------------------

/// Petición HTTP ya interpretada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    /// Método en mayúsculas (`GET`, `POST`, …).
    pub method: String,
    /// Ruta sin query ni fragmento.
    pub path: String,
    /// Cabeceras (nombre en minúsculas, valor sin espacios en los extremos).
    pub headers: Vec<(String, String)>,
    /// Cuerpo (vacío si no hubo `Content-Length`).
    pub body: Vec<u8>,
}

impl HttpRequest {
    /// Valor de la primera cabecera `name` (en minúsculas).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Error al leer una petición, con el estado HTTP que le corresponde.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpError {
    /// Estado HTTP (400, 413, 431, …).
    pub status: u16,
    /// Motivo legible.
    pub message: String,
}

impl HttpError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        HttpError {
            status,
            message: message.into(),
        }
    }
}

/// Respuesta HTTP con cuerpo JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    /// Estado HTTP.
    pub status: u16,
    /// Cuerpo JSON.
    pub body: String,
}

impl HttpResponse {
    /// Error con el formato de la CLI; el `code` sale del estado HTTP.
    fn error(status: u16, message: impl Into<String>) -> Self {
        let code = match status {
            404 => CODE_MONITOR_NOT_FOUND,
            503 => CODE_NO_RESPONSE,
            _ => CODE_USAGE,
        };
        HttpResponse::from_ipc_with(status, &IpcResponse::error(code, message))
    }

    /// Respuesta del motor; el estado HTTP sale de su `code`.
    fn from_ipc(resp: &IpcResponse) -> Self {
        HttpResponse::from_ipc_with(status_for_code(resp), resp)
    }

    fn from_ipc_with(status: u16, resp: &IpcResponse) -> Self {
        let body = serde_json::to_string(resp).unwrap_or_else(|_| {
            r#"{"ok":false,"code":4,"data":null,"error":"error al serializar"}"#.to_string()
        });
        HttpResponse { status, body }
    }

    /// Bytes a escribir en el socket.
    pub fn to_bytes(&self) -> Vec<u8> {
        let head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: application/json; charset=utf-8\r\n\
             Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            self.status,
            reason(self.status),
            self.body.len()
        );
        let mut out = head.into_bytes();
        out.extend_from_slice(self.body.as_bytes());
        out
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

/// Estado HTTP de una respuesta del motor según su código de la CLI.
fn status_for_code(resp: &IpcResponse) -> u16 {
    if resp.ok {
        return 200;
    }
    match resp.code {
        CODE_OK | CODE_USAGE => 400,
        CODE_MONITOR_NOT_FOUND => 404,
        CODE_DDC_FAILURE => 502,
        CODE_CONFIG_ERROR => 500,
        CODE_NO_RESPONSE => 503,
        _ => 500,
    }
}

/// Lee una línea (hasta `\n`) sin pasar de `budget` bytes en total.
fn read_head_line<R: BufRead>(r: &mut R, budget: &mut usize) -> Result<String, HttpError> {
    let mut buf = Vec::new();
    let limit = u64::try_from(*budget).unwrap_or(u64::MAX).saturating_add(1);
    let n = r
        .by_ref()
        .take(limit)
        .read_until(b'\n', &mut buf)
        .map_err(|e| HttpError::new(400, format!("error de lectura: {e}")))?;
    if n == 0 {
        return Err(HttpError::new(400, "petición vacía"));
    }
    if n > *budget {
        return Err(HttpError::new(431, "cabeceras demasiado largas"));
    }
    if buf.last() != Some(&b'\n') {
        return Err(HttpError::new(400, "petición incompleta"));
    }
    *budget -= n;
    let text = String::from_utf8_lossy(&buf);
    Ok(text.trim_end_matches(['\r', '\n']).to_string())
}

/// Interpreta una petición HTTP/1.1 (línea, cabeceras y cuerpo por
/// `Content-Length`). Sin `Content-Length` el cuerpo se ignora (queda vacío);
/// con más de [`MAX_BODY`] bytes se rechaza con 413 sin leerlo.
pub fn read_request<R: BufRead>(r: &mut R) -> Result<HttpRequest, HttpError> {
    let mut budget = MAX_HEAD_BYTES;
    let line = read_head_line(r, &mut budget)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(HttpError::new(400, "línea de petición inválida"));
    };
    if !method.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(HttpError::new(400, "método inválido"));
    }
    if !version.starts_with("HTTP/1.") {
        return Err(HttpError::new(400, "versión HTTP no soportada"));
    }
    let path = target
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_string();

    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        let line = read_head_line(r, &mut budget)?;
        if line.is_empty() {
            break;
        }
        if headers.len() >= MAX_HEADERS {
            return Err(HttpError::new(431, "demasiadas cabeceras"));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(HttpError::new(400, "cabecera inválida"));
        };
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }

    let mut req = HttpRequest {
        method: method.to_ascii_uppercase(),
        path,
        headers,
        body: Vec::new(),
    };
    if req.header("transfer-encoding").is_some() {
        return Err(HttpError::new(400, "Transfer-Encoding no soportado"));
    }
    let mut lengths = req
        .headers
        .iter()
        .filter(|(k, _)| k == "content-length")
        .map(|(_, v)| v.parse::<usize>());
    let length = match lengths.next() {
        None => return Ok(req),
        Some(Ok(n)) => n,
        Some(Err(_)) => return Err(HttpError::new(400, "Content-Length inválido")),
    };
    if lengths.any(|other| other != Ok(length)) {
        return Err(HttpError::new(400, "Content-Length contradictorio"));
    }
    if length > MAX_BODY {
        return Err(HttpError::new(
            413,
            format!("el cuerpo supera {MAX_BODY} bytes"),
        ));
    }
    let mut body = vec![0u8; length];
    r.read_exact(&mut body)
        .map_err(|_| HttpError::new(400, "cuerpo incompleto"))?;
    req.body = body;
    Ok(req)
}

// ---------------------------------------------------------------------------
// Rutas
// ---------------------------------------------------------------------------

fn usage(message: impl Into<String>) -> HttpResponse {
    HttpResponse::from_ipc(&IpcResponse::error(CODE_USAGE, message))
}

/// Cuerpo JSON como objeto; vacío o de otro tipo es error de uso.
fn json_object(body: &[u8]) -> Result<Map<String, Value>, String> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err("falta el cuerpo JSON".into());
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err("el cuerpo debe ser un objeto JSON".into()),
        Err(e) => Err(format!("JSON inválido: {e}")),
    }
}

/// `{"valor":40}` / `{"todos":40,"principal":"+10"}` → `IpcRequest::Set`.
fn brightness_request(body: &[u8]) -> Result<IpcRequest, String> {
    let map = json_object(body)?;
    let mut items = Vec::with_capacity(map.len());
    for (key, value) in &map {
        let target = if key == "valor" {
            "todos"
        } else {
            key.as_str()
        };
        let level = match value {
            Value::Number(n) => n
                .as_i64()
                .map(|n| n.to_string())
                .ok_or_else(|| format!("valor de brillo inválido para \"{key}\""))?,
            Value::String(s) => s.clone(),
            _ => return Err(format!("valor de brillo inválido para \"{key}\"")),
        };
        items.push(format!("{target}={level}"));
    }
    if items.is_empty() {
        return Err("indique \"valor\" o destinos (p. ej. {\"todos\":40})".into());
    }
    let actions = parse_assignments(&items)?;
    Ok(IpcRequest::Set { actions })
}

/// `{"nombre":"noche"}` → `IpcRequest::Rule` (el motor resuelve regla o perfil).
fn named_request(body: &[u8]) -> Result<IpcRequest, String> {
    let map = json_object(body)?;
    match map.get("nombre").and_then(Value::as_str).map(str::trim) {
        Some(name) if !name.is_empty() => Ok(IpcRequest::Rule {
            name: name.to_string(),
        }),
        _ => Err("falta \"nombre\" (texto no vacío)".into()),
    }
}

/// Solo se aceptan peticiones dirigidas a loopback y sin `Origin` (los
/// navegadores lo envían siempre en peticiones entre sitios): impide que una
/// página web abierta en el equipo mande órdenes por la API.
fn forbidden_reason(req: &HttpRequest) -> Option<&'static str> {
    if req.header("origin").is_some() {
        return Some("peticiones desde navegadores no permitidas");
    }
    let host_ok = req.header("host").is_none_or(|h| {
        let name = match h.strip_prefix('[') {
            Some(rest) => rest.split(']').next().unwrap_or_default(),
            None => h.split(':').next().unwrap_or_default(),
        };
        matches!(name, "127.0.0.1" | "localhost" | "::1")
    });
    if host_ok {
        None
    } else {
        Some("Host no permitido")
    }
}

/// Mensaje del `401` (T21).
const AUTH_ERROR: &str = "falta o no coincide MBRIGHTNESS_API_KEY";

/// Clave que manda el cliente: `X-Api-Key` o `Authorization: Bearer`.
fn presented_key(req: &HttpRequest) -> Option<&str> {
    req.header("x-api-key").or_else(|| {
        let auth = req.header("authorization")?;
        let (scheme, token) = auth.split_once(' ')?;
        scheme
            .eq_ignore_ascii_case("bearer")
            .then_some(token.trim())
    })
}

/// Comprueba la clave (T21). `None` = autorizada; `Some` = respuesta `401`.
/// Con `expected == None` (sin clave configurada) rechaza todo: fail-closed.
pub fn authorize(req: &HttpRequest, expected: Option<&str>) -> Option<HttpResponse> {
    let ok = match (expected, presented_key(req)) {
        (Some(expected), Some(given)) => apikey::keys_match(expected, given),
        _ => false,
    };
    if ok {
        None
    } else {
        // Código 3 de la CLI, tal y como fija la SPEC.
        Some(HttpResponse::from_ipc_with(
            401,
            &IpcResponse::error(CODE_DDC_FAILURE, AUTH_ERROR),
        ))
    }
}

/// Resuelve una petición ya interpretada contra el motor (`dispatch`).
pub fn route(req: &HttpRequest, dispatch: &dyn Fn(IpcRequest) -> IpcResponse) -> HttpResponse {
    let (allowed, simple): (&str, Option<IpcRequest>) = match req.path.as_str() {
        "/salud" | "/estado" | "/monitores" => ("GET", None),
        "/pausar" => ("POST", Some(IpcRequest::Pause)),
        "/reanudar" => ("POST", Some(IpcRequest::Resume)),
        "/aplicar" => ("POST", Some(IpcRequest::Apply)),
        "/brillo" | "/regla" | "/perfil" => ("POST", None),
        _ => return HttpResponse::error(404, format!("ruta desconocida: {}", req.path)),
    };
    if let Some(why) = forbidden_reason(req) {
        return HttpResponse::error(403, why);
    }
    if req.method != allowed {
        return HttpResponse::error(405, format!("use {allowed} en {}", req.path));
    }
    match req.path.as_str() {
        "/salud" => HttpResponse::from_ipc(&IpcResponse::ok(json!({
            "status": "ok",
            "version": env!("CARGO_PKG_VERSION"),
        }))),
        "/monitores" => HttpResponse::from_ipc(&dispatch(IpcRequest::List)),
        "/estado" => state_response(dispatch),
        "/brillo" => match brightness_request(&req.body) {
            Ok(request) => HttpResponse::from_ipc(&dispatch(request)),
            Err(msg) => usage(msg),
        },
        "/regla" | "/perfil" => match named_request(&req.body) {
            Ok(request) => HttpResponse::from_ipc(&dispatch(request)),
            Err(msg) => usage(msg),
        },
        _ => match simple {
            Some(request) => HttpResponse::from_ipc(&dispatch(request)),
            None => HttpResponse::error(404, "ruta desconocida"),
        },
    }
}

/// `GET /estado`: estado del motor más la lista de monitores.
fn state_response(dispatch: &dyn Fn(IpcRequest) -> IpcResponse) -> HttpResponse {
    let mut status = dispatch(IpcRequest::Status);
    if !status.ok {
        return HttpResponse::from_ipc(&status);
    }
    let list = dispatch(IpcRequest::List);
    if !list.ok {
        return HttpResponse::from_ipc(&list);
    }
    if let Value::Object(map) = &mut status.data {
        map.insert("monitors".into(), list.data);
    }
    HttpResponse::from_ipc(&status)
}

// ---------------------------------------------------------------------------
// Servidor
// ---------------------------------------------------------------------------

/// Lector que corta la petición cuando vence el plazo total.
struct DeadlineReader<R> {
    inner: R,
    deadline: Instant,
}

impl<R: Read> Read for DeadlineReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "plazo de la petición agotado",
            ));
        }
        self.inner.read(buf)
    }
}

/// Descuenta una conexión activa al terminar su hilo.
struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn write_response(stream: &mut TcpStream, resp: &HttpResponse) {
    let _ = stream.write_all(&resp.to_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

fn handle_connection(stream: TcpStream, dispatch: &Dispatch, log: &LogSink, key: Option<&str>) {
    let mut stream = stream;
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let response = {
        let reader = DeadlineReader {
            inner: &stream,
            deadline: Instant::now() + REQUEST_DEADLINE,
        };
        match read_request(&mut BufReader::new(reader)) {
            Ok(req) => authorize(&req, key).unwrap_or_else(|| route(&req, &|r| dispatch(r))),
            Err(e) => {
                log(
                    Level::Debug,
                    &format!("API: petición rechazada: {}", e.message),
                );
                HttpResponse::error(e.status, e.message)
            }
        }
    };
    write_response(&mut stream, &response);
}

fn accept_loop(
    listener: &TcpListener,
    stop: &AtomicBool,
    dispatch: &Dispatch,
    log: &LogSink,
    key: &Arc<Option<String>>,
) {
    let active = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::SeqCst) {
        let (stream, peer) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(e) => {
                log(Level::Warn, &format!("API: error al aceptar: {e}"));
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            let mut stream = stream;
            let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
            write_response(&mut stream, &HttpResponse::error(503, "servidor ocupado"));
            continue;
        }
        let guard = ConnGuard(Arc::clone(&active));
        let (dispatch, conn_log, key) = (Arc::clone(dispatch), Arc::clone(log), Arc::clone(key));
        let spawned = thread::Builder::new()
            .name("brillo-api-conn".into())
            .spawn(move || {
                let _guard = guard;
                handle_connection(stream, &dispatch, &conn_log, key.as_deref());
            });
        if let Err(e) = spawned {
            log(Level::Error, &format!("API: no se pudo crear el hilo: {e}"));
        }
    }
}

/// Enlaza el primer puerto libre entre `preferred` y `preferred + 4`, siempre
/// en `127.0.0.1`.
fn bind_first_free(preferred: u16) -> io::Result<TcpListener> {
    let mut last = io::Error::new(io::ErrorKind::AddrNotAvailable, "sin puertos disponibles");
    for offset in 0..PORT_ATTEMPTS {
        let Some(port) = preferred.checked_add(offset) else {
            break;
        };
        match TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))) {
            Ok(listener) => return Ok(listener),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Servidor de la API en ejecución.
pub struct ApiServer {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ApiServer {
    /// Arranca la API hablando con el motor por `engine` (como la CLI).
    ///
    /// Devuelve `None` si está deshabilitada o si ningún puerto sirve; en ese
    /// caso la app sigue normal.
    pub fn start(cfg: &Api, engine: Sender<Event>, log: LogSink) -> Option<ApiServer> {
        let dispatch: Dispatch =
            Arc::new(move |req| dispatch_to_engine(&engine, req, ENGINE_TIMEOUT));
        ApiServer::start_with(cfg, dispatch, log)
    }

    /// Como [`ApiServer::start`] con un `dispatch` propio (pruebas). La clave
    /// se busca con [`apikey::find_api_key`].
    pub fn start_with(cfg: &Api, dispatch: Dispatch, log: LogSink) -> Option<ApiServer> {
        ApiServer::start_with_key(cfg, dispatch, log, apikey::find_api_key())
    }

    /// Como [`ApiServer::start_with`] con la clave ya resuelta. `None` deja la
    /// API cerrada (todo `401`) y lo registra una sola vez.
    pub fn start_with_key(
        cfg: &Api,
        dispatch: Dispatch,
        log: LogSink,
        key: Option<String>,
    ) -> Option<ApiServer> {
        if !cfg.habilitada {
            log(Level::Info, "API local deshabilitada en la config");
            return None;
        }
        let listener = match bind_first_free(cfg.puerto) {
            Ok(l) => l,
            Err(e) => {
                log(
                    Level::Warn,
                    &format!(
                        "API local apagada: ningún puerto libre desde {}: {e}",
                        cfg.puerto
                    ),
                );
                return None;
            }
        };
        let port = match listener.local_addr() {
            Ok(addr) => addr.port(),
            Err(e) => {
                log(Level::Warn, &format!("API local apagada: {e}"));
                return None;
            }
        };
        if let Err(e) = listener.set_nonblocking(true) {
            log(Level::Warn, &format!("API local apagada: {e}"));
            return None;
        }
        if key.is_none() {
            log(
                Level::Warn,
                &format!(
                    "API local cerrada: falta {} (variable de entorno o .env); \
                     toda petición recibirá 401",
                    apikey::KEY_VAR
                ),
            );
        }
        let key = Arc::new(key);
        let stop = Arc::new(AtomicBool::new(false));
        let thread = thread::Builder::new().name("brillo-api".into()).spawn({
            let (stop, log) = (Arc::clone(&stop), Arc::clone(&log));
            move || accept_loop(&listener, &stop, &dispatch, &log, &key)
        });
        match thread {
            Ok(handle) => {
                log(
                    Level::Info,
                    &format!("API local escuchando en http://127.0.0.1:{port}"),
                );
                Some(ApiServer {
                    port,
                    stop,
                    thread: Some(handle),
                })
            }
            Err(e) => {
                log(Level::Error, &format!("API local apagada: {e}"));
                None
            }
        }
    }

    /// Puerto en el que escucha.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Detiene el hilo de aceptación y espera a que termine.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ApiServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use brillo_core::model::{Level as Lvl, Target};
    use brillo_core::worker::null_sink;

    /// Estado simulado: registra las peticiones y responde como el motor.
    #[derive(Clone, Default)]
    struct Mock {
        seen: Arc<Mutex<Vec<IpcRequest>>>,
    }

    impl Mock {
        fn dispatch(&self) -> Dispatch {
            let seen = Arc::clone(&self.seen);
            Arc::new(move |req| {
                if let Ok(mut v) = seen.lock() {
                    v.push(req.clone());
                }
                match req {
                    IpcRequest::List => IpcResponse::ok(json!([
                        {"index":1,"id":"SAM-1-DP1","alias":"principal","name":"Samsung","ddc":true,"brightness":70}
                    ])),
                    IpcRequest::Status => IpcResponse::ok(json!({
                        "paused": false, "override": false, "rule": "noche", "app": null
                    })),
                    IpcRequest::Rule { name } if name == "nada" => {
                        IpcResponse::error(CODE_USAGE, "regla o perfil no encontrado: nada")
                    }
                    IpcRequest::Set { actions }
                        if actions
                            .iter()
                            .any(|a| a.target == Target::Alias("fantasma".into())) =>
                    {
                        IpcResponse::error(CODE_MONITOR_NOT_FOUND, "monitor no encontrado")
                    }
                    _ => IpcResponse::ok(Value::Null),
                }
            })
        }

        fn requests(&self) -> Vec<IpcRequest> {
            self.seen.lock().unwrap().clone()
        }
    }

    fn parse_bytes(raw: &[u8]) -> Result<HttpRequest, HttpError> {
        read_request(&mut BufReader::new(raw))
    }

    fn req(method: &str, path: &str, body: &str) -> HttpRequest {
        HttpRequest {
            method: method.into(),
            path: path.into(),
            headers: vec![("content-length".into(), body.len().to_string())],
            body: body.as_bytes().to_vec(),
        }
    }

    fn call(mock: &Mock, r: &HttpRequest) -> (u16, Value) {
        let d = mock.dispatch();
        let resp = route(r, &|q| d(q));
        (resp.status, serde_json::from_str(&resp.body).unwrap())
    }

    // --- parser ---

    #[test]
    fn parsea_get_sin_cuerpo_y_quita_query() {
        let r = parse_bytes(b"GET /estado?x=1#f HTTP/1.1\r\nHost: 127.0.0.1:8765\r\n\r\n").unwrap();
        assert_eq!(r.method, "GET");
        assert_eq!(r.path, "/estado");
        assert_eq!(r.header("host"), Some("127.0.0.1:8765"));
        assert!(r.body.is_empty());
    }

    #[test]
    fn parsea_post_con_cuerpo_json() {
        let raw = b"POST /brillo HTTP/1.1\r\nContent-Length: 12\r\nContent-Type: application/json\r\n\r\n{\"valor\":40}";
        let r = parse_bytes(raw).unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/brillo"));
        assert_eq!(r.body, br#"{"valor":40}"#);
        let json: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(json["valor"], 40);
    }

    #[test]
    fn post_sin_content_length_ignora_el_cuerpo() {
        let r = parse_bytes(b"POST /brillo HTTP/1.1\r\n\r\n{\"valor\":40}").unwrap();
        assert!(r.body.is_empty());
        // Y el endpoint que necesita cuerpo responde 400.
        let (status, v) = call(&Mock::default(), &r);
        assert_eq!(status, 400);
        assert_eq!(v["ok"], false);
        assert_eq!(v["code"], 1);
    }

    #[test]
    fn cuerpo_de_mas_de_4kb_da_413() {
        let raw = format!(
            "POST /brillo HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY + 1
        );
        let e = parse_bytes(raw.as_bytes()).unwrap_err();
        assert_eq!(e.status, 413);
        // Justo en el límite sí se acepta.
        let mut ok =
            format!("POST /brillo HTTP/1.1\r\nContent-Length: {MAX_BODY}\r\n\r\n").into_bytes();
        ok.extend(std::iter::repeat_n(b' ', MAX_BODY));
        assert_eq!(parse_bytes(&ok).unwrap().body.len(), MAX_BODY);
    }

    #[test]
    fn peticiones_mal_formadas_dan_400() {
        for raw in [
            &b""[..],
            b"\r\n",
            b"GET\r\n\r\n",
            b"GET / HTTP/1.1 extra\r\n\r\n",
            b"GET / FTP/1.0\r\n\r\n",
            b"G3T / HTTP/1.1\r\n\r\n",
            b"GET / HTTP/1.1\r\nsin-dos-puntos\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: x",
            b"POST /brillo HTTP/1.1\r\nContent-Length: abc\r\n\r\n",
            b"POST /brillo HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
            b"POST /brillo HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab",
            b"POST /brillo HTTP/1.1\r\nContent-Length: 10\r\n\r\ncorto",
            b"POST /brillo HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        ] {
            let e = parse_bytes(raw).unwrap_err();
            assert_eq!(e.status, 400, "{:?}", String::from_utf8_lossy(raw));
        }
    }

    #[test]
    fn cabeceras_enormes_dan_431() {
        let raw = format!(
            "GET / HTTP/1.1\r\nX: {}\r\n\r\n",
            "a".repeat(MAX_HEAD_BYTES)
        );
        assert_eq!(parse_bytes(raw.as_bytes()).unwrap_err().status, 431);
        let mut many = String::from("GET / HTTP/1.1\r\n");
        for i in 0..=MAX_HEADERS {
            many.push_str(&format!("H{i}: v\r\n"));
        }
        many.push_str("\r\n");
        assert_eq!(parse_bytes(many.as_bytes()).unwrap_err().status, 431);
    }

    // --- endpoints ---

    #[test]
    fn salud_no_toca_el_motor() {
        let m = Mock::default();
        let (status, v) = call(&m, &req("GET", "/salud", ""));
        assert_eq!(status, 200);
        assert_eq!(
            (v["ok"].clone(), v["code"].clone()),
            (json!(true), json!(0))
        );
        assert_eq!(v["data"]["status"], "ok");
        assert!(m.requests().is_empty());
    }

    #[test]
    fn estado_junta_status_y_monitores() {
        let m = Mock::default();
        let (status, v) = call(&m, &req("GET", "/estado", ""));
        assert_eq!(status, 200);
        assert_eq!(v["data"]["paused"], false);
        assert_eq!(v["data"]["rule"], "noche");
        assert_eq!(v["data"]["monitors"][0]["alias"], "principal");
        assert_eq!(m.requests(), vec![IpcRequest::Status, IpcRequest::List]);
    }

    #[test]
    fn monitores_lista_alias_id_y_brillo() {
        let m = Mock::default();
        let (status, v) = call(&m, &req("GET", "/monitores", ""));
        assert_eq!(status, 200);
        assert_eq!(v["data"][0]["id"], "SAM-1-DP1");
        assert_eq!(v["data"][0]["brightness"], 70);
        assert_eq!(m.requests(), vec![IpcRequest::List]);
    }

    #[test]
    fn brillo_valor_y_multiples_destinos() {
        let m = Mock::default();
        let (status, _) = call(&m, &req("POST", "/brillo", r#"{"valor": 40}"#));
        assert_eq!(status, 200);
        let (status, _) = call(
            &m,
            &req("POST", "/brillo", r#"{"todos": "-10", "principal": 30}"#),
        );
        assert_eq!(status, 200);
        let seen = m.requests();
        let IpcRequest::Set { actions } = &seen[0] else {
            panic!("se esperaba set");
        };
        assert_eq!(actions[0].target, Target::All);
        assert_eq!(actions[0].level, Lvl::Abs(40));
        let IpcRequest::Set { actions } = &seen[1] else {
            panic!("se esperaba set");
        };
        assert_eq!(actions.len(), 2);
        let todos = actions.iter().find(|a| a.target == Target::All).unwrap();
        assert_eq!(todos.level, Lvl::Rel(-10));
        let prin = actions
            .iter()
            .find(|a| a.target == Target::Alias("principal".into()))
            .unwrap();
        assert_eq!(prin.level, Lvl::Abs(30));
    }

    #[test]
    fn brillo_invalido_da_400_sin_llegar_al_motor() {
        let m = Mock::default();
        for body in [
            "",
            "no es json",
            "[1,2]",
            "{}",
            r#"{"valor": 101}"#,
            r#"{"valor": "abc"}"#,
            r#"{"valor": 1.5}"#,
            r#"{"valor": null}"#,
            r#"{"valor": true}"#,
        ] {
            let (status, v) = call(&m, &req("POST", "/brillo", body));
            assert_eq!(status, 400, "{body:?}");
            assert_eq!(
                (v["ok"].clone(), v["code"].clone()),
                (json!(false), json!(1))
            );
            assert!(v["error"].is_string());
        }
        assert!(m.requests().is_empty());
    }

    #[test]
    fn monitor_inexistente_da_404_con_codigo_2() {
        let (status, v) = call(
            &Mock::default(),
            &req("POST", "/brillo", r#"{"fantasma": 10}"#),
        );
        assert_eq!(status, 404);
        assert_eq!(v["code"], 2);
    }

    #[test]
    fn pausar_reanudar_aplicar() {
        let m = Mock::default();
        for path in ["/pausar", "/reanudar", "/aplicar"] {
            let (status, v) = call(&m, &req("POST", path, ""));
            assert_eq!((status, v["ok"].clone()), (200, json!(true)), "{path}");
        }
        assert_eq!(
            m.requests(),
            vec![IpcRequest::Pause, IpcRequest::Resume, IpcRequest::Apply]
        );
    }

    #[test]
    fn regla_y_perfil_por_nombre() {
        let m = Mock::default();
        assert_eq!(
            call(&m, &req("POST", "/regla", r#"{"nombre":"noche"}"#)).0,
            200
        );
        assert_eq!(
            call(&m, &req("POST", "/perfil", r#"{"nombre":" cine "}"#)).0,
            200
        );
        assert_eq!(
            m.requests(),
            vec![
                IpcRequest::Rule {
                    name: "noche".into()
                },
                IpcRequest::Rule {
                    name: "cine".into()
                },
            ]
        );
        for body in ["", "{}", r#"{"nombre":""}"#, r#"{"nombre":3}"#] {
            assert_eq!(call(&m, &req("POST", "/regla", body)).0, 400, "{body:?}");
        }
        // Nombre que el motor no conoce → error de uso del motor.
        let (status, v) = call(&m, &req("POST", "/perfil", r#"{"nombre":"nada"}"#));
        assert_eq!((status, v["code"].clone()), (400, json!(1)));
    }

    #[test]
    fn ruta_desconocida_da_404() {
        let m = Mock::default();
        for (method, path) in [
            ("GET", "/nada"),
            ("GET", "/"),
            ("POST", "/estado/x"),
            ("GET", "/SALUD"),
            ("DELETE", "/cualquiera"),
        ] {
            let (status, v) = call(&m, &req(method, path, ""));
            assert_eq!(status, 404, "{method} {path}");
            assert_eq!(v["ok"], false);
        }
        assert!(m.requests().is_empty());
    }

    #[test]
    fn metodo_incorrecto_da_405() {
        let m = Mock::default();
        assert_eq!(call(&m, &req("POST", "/salud", "")).0, 405);
        assert_eq!(call(&m, &req("GET", "/brillo", "")).0, 405);
        assert_eq!(call(&m, &req("GET", "/pausar", "")).0, 405);
        assert!(m.requests().is_empty());
    }

    #[test]
    fn rechaza_origin_y_host_ajenos() {
        let m = Mock::default();
        let mut r = req("POST", "/pausar", "");
        r.headers
            .push(("origin".into(), "https://malo.example".into()));
        assert_eq!(call(&m, &r).0, 403);
        let mut r = req("POST", "/pausar", "");
        r.headers.push(("host".into(), "malo.example:8765".into()));
        assert_eq!(call(&m, &r).0, 403);
        for host in ["127.0.0.1:8765", "localhost", "[::1]:8765"] {
            let mut r = req("POST", "/pausar", "");
            r.headers.push(("host".into(), host.into()));
            assert_eq!(call(&m, &r).0, 200, "{host}");
        }
        assert_eq!(m.requests(), vec![IpcRequest::Pause; 3]);
    }

    #[test]
    fn codigos_del_motor_se_traducen_a_http() {
        let status = |code| status_for_code(&IpcResponse::error(code, "x"));
        assert_eq!(status(CODE_USAGE), 400);
        assert_eq!(status(CODE_MONITOR_NOT_FOUND), 404);
        assert_eq!(status(CODE_DDC_FAILURE), 502);
        assert_eq!(status(CODE_CONFIG_ERROR), 500);
        assert_eq!(status(CODE_NO_RESPONSE), 503);
        assert_eq!(status_for_code(&IpcResponse::ok(Value::Null)), 200);
    }

    #[test]
    fn respuesta_http_bien_formada() {
        let bytes = HttpResponse::from_ipc(&IpcResponse::ok(json!("hola"))).to_bytes();
        let text = String::from_utf8(bytes).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(head.contains(&format!("Content-Length: {}", body.len())));
        assert!(head.contains("application/json"));
        let v: Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["data"], "hola");
    }

    // --- servidor con sockets reales (solo loopback) ---

    const TEST_KEY: &str = "clave-de-prueba";

    /// Petición con la clave buena: la inserta tras la línea de petición.
    fn http(port: u16, raw: &[u8]) -> String {
        let text = String::from_utf8_lossy(raw);
        let authed = match text.split_once("\r\n") {
            Some((first, rest)) => format!("{first}\r\nX-Api-Key: {TEST_KEY}\r\n{rest}"),
            None => text.into_owned(),
        };
        http_raw(port, authed.as_bytes())
    }

    /// Petición tal cual, sin tocar cabeceras.
    fn http_raw(port: u16, raw: &[u8]) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(raw).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    fn start_mock(puerto: u16, m: &Mock) -> ApiServer {
        let cfg = Api {
            habilitada: true,
            puerto,
        };
        ApiServer::start_with_key(&cfg, m.dispatch(), null_sink(), Some(TEST_KEY.into())).unwrap()
    }

    // --- clave de la API (T21) ---

    fn with_header(mut r: HttpRequest, name: &str, value: &str) -> HttpRequest {
        r.headers.push((name.into(), value.into()));
        r
    }

    #[test]
    fn autoriza_con_x_api_key_o_bearer() {
        let base = req("GET", "/estado", "");
        assert!(authorize(&with_header(base.clone(), "x-api-key", "k1"), Some("k1")).is_none());
        assert!(authorize(
            &with_header(base.clone(), "authorization", "Bearer k1"),
            Some("k1")
        )
        .is_none());
        assert!(authorize(
            &with_header(base, "authorization", "bearer  k1 "),
            Some("k1")
        )
        .is_none());
    }

    #[test]
    fn sin_clave_o_mala_da_401_con_el_cuerpo_de_la_spec() {
        let base = req("GET", "/estado", "");
        let casos = [
            base.clone(),
            with_header(base.clone(), "x-api-key", ""),
            with_header(base.clone(), "x-api-key", "otra"),
            with_header(base.clone(), "authorization", "Bearer otra"),
            with_header(base.clone(), "authorization", "Basic k1"),
            with_header(base, "authorization", "k1"),
        ];
        for r in casos {
            let resp = authorize(&r, Some("k1")).expect("debe rechazar");
            assert_eq!(resp.status, 401);
            let v: Value = serde_json::from_str(&resp.body).unwrap();
            assert_eq!(v["ok"], false);
            assert_eq!(v["code"], 3);
            assert_eq!(v["error"], "falta o no coincide MBRIGHTNESS_API_KEY");
        }
    }

    #[test]
    fn sin_clave_configurada_la_api_esta_cerrada() {
        // Ni siquiera una clave vacía coincide.
        let r = with_header(req("GET", "/salud", ""), "x-api-key", "");
        assert_eq!(authorize(&r, None).unwrap().status, 401);
        assert_eq!(authorize(&r, Some("")).unwrap().status, 401);
        let r = with_header(req("GET", "/salud", ""), "x-api-key", "cualquiera");
        assert_eq!(authorize(&r, None).unwrap().status, 401);
    }

    #[test]
    fn servidor_401_sin_clave_401_mala_y_200_buena() {
        let m = Mock::default();
        let server = start_mock(0, &m);
        let port = server.port();
        let out = http_raw(port, b"POST /pausar HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(out.starts_with("HTTP/1.1 401 Unauthorized"), "{out}");
        assert!(
            out.contains("falta o no coincide MBRIGHTNESS_API_KEY"),
            "{out}"
        );
        let out = http_raw(
            port,
            b"POST /pausar HTTP/1.1\r\nAuthorization: Bearer mala\r\n\r\n",
        );
        assert!(out.starts_with("HTTP/1.1 401"), "{out}");
        // Incluso rutas inexistentes: sin clave no se revela nada.
        assert!(http_raw(port, b"GET /nada HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 401"));
        assert!(m.requests().is_empty(), "el motor no debe ver nada");
        let out = http_raw(
            port,
            format!("POST /pausar HTTP/1.1\r\nAuthorization: Bearer {TEST_KEY}\r\n\r\n").as_bytes(),
        );
        assert!(out.starts_with("HTTP/1.1 200 OK"), "{out}");
        assert_eq!(m.requests(), vec![IpcRequest::Pause]);
    }

    #[test]
    fn servidor_sin_clave_configurada_rechaza_todo_y_avisa_una_vez() {
        let logs: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink: LogSink = {
            let logs = Arc::clone(&logs);
            Arc::new(move |_, msg: &str| logs.lock().unwrap().push(msg.to_string()))
        };
        let cfg = Api {
            habilitada: true,
            puerto: 0,
        };
        let m = Mock::default();
        let server = ApiServer::start_with_key(&cfg, m.dispatch(), sink, None).unwrap();
        for _ in 0..3 {
            let out = http(server.port(), b"GET /salud HTTP/1.1\r\n\r\n");
            assert!(out.starts_with("HTTP/1.1 401"), "{out}");
        }
        let avisos = logs
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains("MBRIGHTNESS_API_KEY"))
            .count();
        assert_eq!(avisos, 1);
        assert!(m.requests().is_empty());
    }

    #[test]
    fn servidor_atiende_y_se_detiene() {
        let m = Mock::default();
        let server = start_mock(0, &m);
        let port = server.port();
        let out = http(port, b"GET /salud HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(out.starts_with("HTTP/1.1 200 OK"), "{out}");
        let out = http(
            port,
            b"POST /brillo HTTP/1.1\r\nContent-Length: 12\r\n\r\n{\"valor\":40}",
        );
        assert!(out.starts_with("HTTP/1.1 200 OK"), "{out}");
        assert_eq!(m.requests().len(), 1);
        let out = http(port, b"GET /nada HTTP/1.1\r\n\r\n");
        assert!(out.starts_with("HTTP/1.1 404 Not Found"), "{out}");
        let out = http(port, b"basura sin sentido\r\n\r\n");
        assert!(out.starts_with("HTTP/1.1 400"), "{out}");
        let too_big = format!(
            "POST /brillo HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY + 1
        );
        assert!(http(port, too_big.as_bytes()).starts_with("HTTP/1.1 413"));
        // Tras los errores sigue sirviendo.
        assert!(http(port, b"GET /salud HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200"));
        server.stop();
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
    }

    #[test]
    fn puerto_ocupado_prueba_el_siguiente() {
        let ocupado = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let p = ocupado.local_addr().unwrap().port();
        let server = start_mock(p, &Mock::default());
        assert_ne!(server.port(), p);
        assert!(server.port() > p && server.port() < p.saturating_add(PORT_ATTEMPTS));
        assert!(http(server.port(), b"GET /salud HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200"));
    }

    #[test]
    fn sin_puertos_libres_la_api_queda_apagada() {
        let mut ocupados = Vec::new();
        let mut base = 0;
        // Busca 5 puertos consecutivos libres y los ocupa todos.
        'buscar: for _ in 0..50 {
            ocupados.clear();
            let first = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            base = first.local_addr().unwrap().port();
            ocupados.push(first);
            for i in 1..PORT_ATTEMPTS {
                match TcpListener::bind((Ipv4Addr::LOCALHOST, base.saturating_add(i))) {
                    Ok(l) => ocupados.push(l),
                    Err(_) => continue 'buscar,
                }
            }
            break;
        }
        if ocupados.len() == usize::from(PORT_ATTEMPTS) {
            let cfg = Api {
                habilitada: true,
                puerto: base,
            };
            assert!(ApiServer::start_with(&cfg, Mock::default().dispatch(), null_sink()).is_none());
        }
    }

    #[test]
    fn deshabilitada_no_abre_nada() {
        let cfg = Api {
            habilitada: false,
            puerto: 0,
        };
        assert!(ApiServer::start_with(&cfg, Mock::default().dispatch(), null_sink()).is_none());
    }

    #[test]
    fn cliente_que_no_termina_la_peticion_no_bloquea_a_los_demas() {
        let server = start_mock(0, &Mock::default());
        let port = server.port();
        let mut lento = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        lento.write_all(b"GET /sal").unwrap();
        // Otro cliente se atiende mientras el primero sigue colgado.
        assert!(http(port, b"GET /salud HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200"));
        drop(lento);
    }
}
