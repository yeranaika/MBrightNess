//! Named pipe `\\.\pipe\brillotray-<usuario>` (RF-17, RF-18, T6).
//!
//! - Servidor ([`PipeServer`]): un hilo acepta conexiones y cada una se atiende
//!   en otro hilo con el protocolo de `brillo_core::ipc` (JSON por línea,
//!   `"v":1`). Las peticiones se entregan al motor como `Event::Ipc`.
//! - Seguridad: `PIPE_REJECT_REMOTE_CLIENTS` y una DACL que solo concede acceso
//!   al SID del usuario actual.
//! - Timeout de cliente de 2 s en ambos extremos; si el cliente no envía su
//!   línea a tiempo, el servidor cancela la lectura pendiente.
//! - Cliente ([`PipeClient`]): implementa `IpcChannel`; si no hay servidor
//!   devuelve `NotRunning` para que la CLI actúe directo.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use brillo_core::engine::Event;
use brillo_core::ipc::{
    call_stream, dispatch_to_engine, serve_stream, ChannelError, IpcChannel, IpcRequest,
    IpcResponse, CLIENT_TIMEOUT,
};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    LocalFree, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    FlushFileBuffers, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::System::IO::CancelIoEx;

/// `ERROR_PIPE_BUSY`: todas las instancias de la pipe están ocupadas.
const ERROR_PIPE_BUSY_CODE: i32 = 231;
/// Máximo de conexiones atendidas a la vez (el resto se descarta).
const MAX_CONNECTIONS: usize = 8;
/// Margen que el servidor deja al motor antes de que venza el timeout del cliente.
const ENGINE_WAIT: Duration = Duration::from_millis(1800);

/// Nombre de la pipe de este usuario: `\\.\pipe\brillotray-<usuario>`.
pub fn pipe_name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    let safe: String = user
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!(r"\\.\pipe\brillotray-{safe}")
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn win_err(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

/// SID (en texto) del usuario del proceso actual.
fn current_user_sid() -> io::Result<String> {
    // SAFETY: todas las llamadas reciben punteros a variables locales válidas;
    // el handle del token se cierra siempre (`File` lo posee al terminar) y la
    // cadena devuelta por ConvertSidToStringSidW se libera con LocalFree.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(win_err)?;
        let _token_guard = File::from_raw_handle(token.0 as RawHandle);
        let mut needed = 0u32;
        // La primera llamada falla a propósito y solo informa el tamaño.
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        // u64 para alinear el buffer a 8 bytes (TOKEN_USER contiene punteros).
        let mut buf = vec![0u64; (needed as usize).div_ceil(8).max(1)];
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
        .map_err(win_err)?;
        let user = &*(buf.as_ptr().cast::<TOKEN_USER>());
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).map_err(win_err)?;
        let sid = text
            .to_string()
            .map_err(|e| io::Error::other(e.to_string()));
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        sid
    }
}

/// Descriptor de seguridad que solo concede acceso total al usuario actual.
struct UserOnlyDescriptor(PSECURITY_DESCRIPTOR);

// SAFETY: el descriptor es memoria propia del proceso (LocalAlloc), de solo
// lectura tras crearse; solo lo usa el hilo que acepta conexiones.
unsafe impl Send for UserOnlyDescriptor {}

impl UserOnlyDescriptor {
    fn new() -> io::Result<Self> {
        let sddl = wide(&format!("D:P(A;;GA;;;{})", current_user_sid()?));
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `sddl` termina en NUL y `sd` es un puntero de salida válido.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(win_err)?;
        }
        Ok(UserOnlyDescriptor(sd))
    }
}

impl Drop for UserOnlyDescriptor {
    fn drop(&mut self) {
        // SAFETY: el descriptor lo asignó ConvertStringSecurityDescriptor…
        // con LocalAlloc y solo se libera aquí, una vez.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0 .0)));
        }
    }
}

/// Crea una instancia del servidor de la pipe.
fn create_instance(name: &[u16], sd: &UserOnlyDescriptor, first: bool) -> io::Result<File> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0 .0,
        bInheritHandle: false.into(),
    };
    let mut open_mode = PIPE_ACCESS_DUPLEX;
    if first {
        // Impide que otro proceso se adelante y cree la pipe con otra DACL.
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    // SAFETY: `name` termina en NUL y `sa` vive durante la llamada; el handle
    // devuelto pasa a ser propiedad de `File`, que lo cierra al soltarse.
    unsafe {
        let handle = CreateNamedPipeW(
            PCWSTR(name.as_ptr()),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            0,
            Some(ptr::addr_of!(sa)),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(handle.0 as RawHandle))
    }
}

/// Servidor de la named pipe; se detiene con [`PipeServer::stop`] o al soltarse.
pub struct PipeServer {
    stop: Arc<AtomicBool>,
    name: String,
    thread: Option<JoinHandle<()>>,
}

impl PipeServer {
    /// Crea la pipe y arranca el hilo que acepta conexiones. Falla si ya hay
    /// otra instancia sirviendo la misma pipe.
    pub fn start(engine: Sender<Event>) -> io::Result<PipeServer> {
        let name = pipe_name();
        let wname = wide(&name);
        let sd = UserOnlyDescriptor::new()?;
        let first = create_instance(&wname, &sd, true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            thread::Builder::new()
                .name("brillotray-pipe".into())
                .spawn(move || accept_loop(first, &wname, &sd, &engine, &stop))?
        };
        Ok(PipeServer {
            stop,
            name,
            thread: Some(thread),
        })
    }

    /// Detiene el servidor y espera a que termine su hilo.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            // Una conexión local despierta al hilo bloqueado en ConnectNamedPipe.
            let _ = OpenOptions::new().read(true).write(true).open(&self.name);
            let _ = thread.join();
        }
    }
}

impl Drop for PipeServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(
    mut instance: File,
    name: &[u16],
    sd: &UserOnlyDescriptor,
    engine: &Sender<Event>,
    stop: &AtomicBool,
) {
    let active = Arc::new(AtomicUsize::new(0));
    loop {
        // SAFETY: el handle pertenece a `instance`, que sigue vivo durante la llamada.
        let connected = unsafe {
            match ConnectNamedPipe(HANDLE(instance.as_raw_handle()), None) {
                Ok(()) => true,
                Err(e) => e.code() == ERROR_PIPE_CONNECTED.to_hresult(),
            }
        };
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let next = create_instance(name, sd, false);
        if connected && active.load(Ordering::SeqCst) < MAX_CONNECTIONS {
            let engine = engine.clone();
            let in_thread = Arc::clone(&active);
            active.fetch_add(1, Ordering::SeqCst);
            let conn = instance;
            let spawned = thread::Builder::new()
                .name("brillotray-pipe-conn".into())
                .spawn(move || {
                    handle_connection(conn, &engine);
                    in_thread.fetch_sub(1, Ordering::SeqCst);
                });
            if spawned.is_err() {
                // El cierre de `conn` ya ocurrió al fallar el spawn.
                active.fetch_sub(1, Ordering::SeqCst);
            }
        }
        instance = match next {
            Ok(f) => f,
            Err(_) => {
                // Sin instancia nueva no se puede seguir sirviendo; reintenta poco a poco.
                thread::sleep(Duration::from_millis(250));
                loop {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Ok(f) = create_instance(name, sd, false) {
                        break f;
                    }
                    thread::sleep(Duration::from_millis(250));
                }
            }
        };
    }
}

fn handle_connection(mut file: File, engine: &Sender<Event>) {
    let raw = file.as_raw_handle() as usize;
    let finished = Arc::new(Mutex::new(false));
    let (done_tx, done_rx) = channel::<()>();
    let watchdog_state = Arc::clone(&finished);
    let _ = thread::Builder::new()
        .name("brillotray-pipe-watchdog".into())
        .spawn(move || {
            if done_rx.recv_timeout(CLIENT_TIMEOUT) == Err(RecvTimeoutError::Timeout) {
                let done = watchdog_state.lock().unwrap_or_else(|p| p.into_inner());
                if !*done {
                    // SAFETY: mientras `finished` sea false el handle sigue abierto
                    // (se cierra solo después de marcarlo, bajo este mismo cerrojo).
                    unsafe {
                        let _ = CancelIoEx(HANDLE(raw as RawHandle), None);
                    }
                }
            }
        });
    let _ = serve_stream(&mut file, |req| {
        dispatch_to_engine(engine, req, ENGINE_WAIT)
    });
    let mut done = finished.lock().unwrap_or_else(|p| p.into_inner());
    // SAFETY: el handle sigue abierto (lo posee `file`); se vacía el búfer para
    // que el cliente reciba la respuesta antes de desconectar.
    unsafe {
        let handle = HANDLE(file.as_raw_handle());
        let _ = FlushFileBuffers(handle);
        let _ = DisconnectNamedPipe(handle);
    }
    *done = true;
    drop(file);
    drop(done);
    drop(done_tx);
}

/// Cliente de la named pipe; implementa [`IpcChannel`] para la CLI.
#[derive(Clone, Debug)]
pub struct PipeClient {
    name: String,
}

impl PipeClient {
    /// Cliente hacia la pipe del usuario actual.
    pub fn new() -> Self {
        PipeClient { name: pipe_name() }
    }

    fn open(&self) -> Result<File, ChannelError> {
        let deadline = Instant::now() + CLIENT_TIMEOUT;
        loop {
            match OpenOptions::new().read(true).write(true).open(&self.name) {
                Ok(f) => return Ok(f),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return Err(ChannelError::NotRunning)
                }
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY_CODE) => {
                    if Instant::now() >= deadline {
                        return Err(ChannelError::NoResponse("la pipe está ocupada".into()));
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                Err(e) => return Err(ChannelError::NoResponse(e.to_string())),
            }
        }
    }
}

impl Default for PipeClient {
    fn default() -> Self {
        Self::new()
    }
}

impl IpcChannel for PipeClient {
    fn send(&mut self, req: &IpcRequest) -> Result<IpcResponse, ChannelError> {
        let mut file = self.open()?;
        let req = req.clone();
        let (tx, rx) = channel();
        // La E/S de la pipe no tiene timeout propio: se hace en un hilo y se
        // espera como máximo 2 s. Si vence, el hilo muere con el proceso de la CLI.
        thread::Builder::new()
            .name("brillotray-pipe-client".into())
            .spawn(move || {
                let _ = tx.send(call_stream(&mut file, &req));
            })
            .map_err(|e| ChannelError::NoResponse(e.to_string()))?;
        match rx.recv_timeout(CLIENT_TIMEOUT) {
            Ok(result) => result,
            Err(_) => Err(ChannelError::NoResponse(
                "tiempo de espera agotado (2 s)".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brillo_core::ipc::CODE_NO_RESPONSE;
    use serde_json::json;

    #[test]
    fn nombre_de_la_pipe_lleva_el_usuario() {
        assert!(pipe_name().starts_with(r"\\.\pipe\brillotray-"));
    }

    #[test]
    fn cliente_servidor_de_ida_y_vuelta_con_motor_simulado() {
        let (tx, rx) = channel::<Event>();
        let engine = thread::spawn(move || {
            while let Ok(ev) = rx.recv() {
                if let Event::Ipc(IpcRequest::Pause, reply) = ev {
                    let _ = reply.send(IpcResponse::ok(json!("pausado")));
                    return;
                }
            }
        });
        let server = PipeServer::start(tx).expect("crear la pipe");
        let resp = PipeClient::new()
            .send(&IpcRequest::Pause)
            .expect("respuesta");
        assert!(resp.ok);
        assert_eq!(resp.data, json!("pausado"));
        server.stop();
        engine.join().expect("hilo motor");
        // Sin servidor: la CLI debe poder actuar directo.
        assert_eq!(
            PipeClient::new().send(&IpcRequest::List),
            Err(ChannelError::NotRunning)
        );
    }

    #[test]
    fn motor_mudo_da_codigo_5() {
        let (tx, _rx) = channel::<Event>();
        let server = PipeServer::start(tx).expect("crear la pipe");
        let resp = PipeClient::new()
            .send(&IpcRequest::Status)
            .expect("respuesta");
        assert_eq!(resp.code, CODE_NO_RESPONSE);
        server.stop();
    }
}
