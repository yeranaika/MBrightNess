//! Vigilancia de `config.toml` (RF-13, T5).
//!
//! `ReadDirectoryChangesW` sobre la carpeta de la config; los avisos se
//! agrupan con una espera de 500 ms ([`Debouncer`]): guardar 3 veces seguidas
//! produce UNA sola recarga. La lógica de espera y el análisis del búfer de
//! notificaciones son puros y se prueban en Linux; el hilo vigilante es solo
//! Windows.

use std::time::{Duration, Instant};

/// Espera de silencio antes de recargar (RF-13).
pub const DEBOUNCE: Duration = Duration::from_millis(500);

/// Agrupa ráfagas de avisos: dispara una sola vez cuando pasó `quiet` sin avisos nuevos.
#[derive(Clone, Debug)]
pub struct Debouncer {
    quiet: Duration,
    last: Option<Instant>,
}

impl Debouncer {
    /// Crea un agrupador con la espera dada.
    pub fn new(quiet: Duration) -> Self {
        Debouncer { quiet, last: None }
    }

    /// Registra un aviso en `now`; reinicia la espera.
    pub fn notify(&mut self, now: Instant) {
        self.last = Some(now);
    }

    /// Cuánto falta para disparar (`None` si no hay nada pendiente).
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.last
            .map(|l| (l + self.quiet).saturating_duration_since(now))
    }

    /// `true` (una sola vez por ráfaga) si ya pasó la espera desde el último aviso.
    pub fn poll(&mut self, now: Instant) -> bool {
        match self.remaining(now) {
            Some(d) if d.is_zero() => {
                self.last = None;
                true
            }
            _ => false,
        }
    }
}

/// Nombres de archivo contenidos en un búfer de `FILE_NOTIFY_INFORMATION`
/// (`NextEntryOffset u32, Action u32, FileNameLength u32, FileName UTF-16`).
/// Entradas truncadas o mal formadas se ignoran.
pub fn parse_notify_buffer(buf: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while let Some(head) = buf.get(off..off + 12) {
        let rd = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
        let next = rd(0) as usize;
        let name_len = rd(8) as usize;
        let start = off + 12;
        let Some(raw) = buf.get(start..start + name_len) else {
            break;
        };
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        out.push(String::from_utf16_lossy(&units));
        if next == 0 {
            break;
        }
        off += next;
    }
    out
}

/// ¿Alguno de los `names` notificados es el archivo vigilado? (sin distinguir
/// mayúsculas; Windows es insensible a ellas).
pub fn affects_file(names: &[String], file_name: &str) -> bool {
    names.iter().any(|n| n.eq_ignore_ascii_case(file_name))
}

#[cfg(windows)]
pub use win::ConfigWatcher;

#[cfg(windows)]
mod win {
    use super::*;
    use std::io;
    use std::path::Path;
    use std::thread::{self, JoinHandle};

    use windows::core::{Owned, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
        FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

    /// Vigilante de un archivo de config. Al soltarlo (o con [`ConfigWatcher::stop`]) el hilo termina.
    pub struct ConfigWatcher {
        stop: Owned<HANDLE>,
        thread: Option<JoinHandle<()>>,
    }

    // SAFETY: el HANDLE de evento solo se usa para `SetEvent`, válido desde cualquier hilo.
    unsafe impl Send for ConfigWatcher {}

    /// Handles de la E/S que viajan al hilo vigilante.
    struct Handles {
        dir: Owned<HANDLE>,
        io_event: Owned<HANDLE>,
    }

    // SAFETY: los handles de kernel se pueden usar desde cualquier hilo; aquí se mueven
    // enteros al hilo vigilante, que pasa a ser su único usuario.
    unsafe impl Send for Handles {}

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    impl ConfigWatcher {
        /// Vigila `config_path`; `on_change` se llama (en el hilo vigilante)
        /// una vez por ráfaga de guardados, tras [`DEBOUNCE`] de silencio.
        pub fn start(
            config_path: &Path,
            on_change: impl FnMut() + Send + 'static,
        ) -> io::Result<ConfigWatcher> {
            Self::start_with(config_path, DEBOUNCE, on_change)
        }

        /// Igual que [`ConfigWatcher::start`] con espera configurable.
        pub fn start_with(
            config_path: &Path,
            quiet: Duration,
            mut on_change: impl FnMut() + Send + 'static,
        ) -> io::Result<ConfigWatcher> {
            let dir = config_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let file_name = config_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "ruta sin archivo"))?;
            let wdir = wide(dir.as_os_str());
            // SAFETY: `wdir` termina en NUL y vive durante la llamada.
            let dir_handle = unsafe {
                CreateFileW(
                    PCWSTR(wdir.as_ptr()),
                    FILE_LIST_DIRECTORY.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                    None,
                )
            }
            .map_err(io::Error::other)?;
            // SAFETY: CreateFileW devolvió un handle válido que ahora nos pertenece.
            let dir_handle = unsafe { Owned::new(dir_handle) };
            // SAFETY: eventos anónimos de reinicio manual.
            let io_event = unsafe { CreateEventW(None, true, false, None) }
                .map_err(io::Error::other)
                .map(|h| unsafe { Owned::new(h) })?;
            let stop = unsafe { CreateEventW(None, true, false, None) }
                .map_err(io::Error::other)
                .map(|h| unsafe { Owned::new(h) })?;
            let stop_raw = stop.0 as usize;
            let handles = Handles {
                dir: dir_handle,
                io_event,
            };
            let handle = thread::Builder::new()
                .name("brillo-config-watch".into())
                .spawn(move || {
                    // SAFETY: `stop` vive hasta que este hilo termina (Drop hace join antes de cerrarlo).
                    let stop_h = HANDLE(stop_raw as *mut _);
                    let handles = handles;
                    watch_loop(
                        &handles.dir,
                        &handles.io_event,
                        stop_h,
                        &file_name,
                        quiet,
                        &mut on_change,
                    );
                })?;
            Ok(ConfigWatcher {
                stop,
                thread: Some(handle),
            })
        }

        /// Detiene el hilo y espera a que termine.
        pub fn stop(mut self) {
            self.shutdown();
        }

        fn shutdown(&mut self) {
            if let Some(t) = self.thread.take() {
                // SAFETY: evento válido propiedad de `self`.
                let _ = unsafe { SetEvent(*self.stop) };
                let _ = t.join();
            }
        }
    }

    impl Drop for ConfigWatcher {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    fn watch_loop(
        dir: &Owned<HANDLE>,
        io_event: &Owned<HANDLE>,
        stop: HANDLE,
        file_name: &str,
        quiet: Duration,
        on_change: &mut dyn FnMut(),
    ) {
        // Búfer alineado a 4 bytes (DWORD) como exige ReadDirectoryChangesW.
        let mut buf = vec![0u32; 4096 / 4];
        let mut deb = Debouncer::new(quiet);
        let mut ov = OVERLAPPED {
            hEvent: **io_event,
            ..Default::default()
        };
        let waits = [**io_event, stop];
        let mut pending = false;
        loop {
            if !pending {
                // SAFETY: `buf` y `ov` viven hasta que la operación termina o se
                // cancela y se espera más abajo (ver CancelIoEx + GetOverlappedResult).
                let r = unsafe {
                    ReadDirectoryChangesW(
                        **dir,
                        buf.as_mut_ptr().cast(),
                        (buf.len() * 4) as u32,
                        false,
                        FILE_NOTIFY_CHANGE_FILE_NAME
                            | FILE_NOTIFY_CHANGE_LAST_WRITE
                            | FILE_NOTIFY_CHANGE_SIZE,
                        None,
                        Some(&mut ov),
                        None,
                    )
                };
                if r.is_err() {
                    return;
                }
                pending = true;
            }
            let timeout = deb.remaining(Instant::now()).map_or(INFINITE, |d| {
                d.as_millis().min(u128::from(u32::MAX - 1)) as u32
            });
            // SAFETY: handles válidos durante todo el bucle.
            let w = unsafe { WaitForMultipleObjects(&waits, false, timeout) };
            if w == WAIT_OBJECT_0 {
                let mut bytes = 0u32;
                // SAFETY: la operación señalada es la nuestra.
                let ok = unsafe { GetOverlappedResult(**dir, &ov, &mut bytes, false) };
                pending = false;
                // SAFETY: restablece el evento de reinicio manual.
                let _ = unsafe { windows::Win32::System::Threading::ResetEvent(**io_event) };
                if ok.is_err() {
                    continue;
                }
                if bytes == 0 {
                    // Desbordamiento del búfer: no sabemos qué cambió, recargar por si acaso.
                    deb.notify(Instant::now());
                } else {
                    let raw: Vec<u8> = buf
                        .iter()
                        .flat_map(|w| w.to_le_bytes())
                        .take(bytes as usize)
                        .collect();
                    if affects_file(&parse_notify_buffer(&raw), file_name) {
                        deb.notify(Instant::now());
                    }
                }
            } else if w.0 == WAIT_OBJECT_0.0 + 1 {
                // SAFETY: cancela y espera la E/S pendiente antes de soltar `buf`/`ov`.
                unsafe {
                    let _ = CancelIoEx(**dir, Some(&ov));
                    let mut bytes = 0u32;
                    let _ = GetOverlappedResult(**dir, &ov, &mut bytes, true);
                }
                return;
            } else if w == WAIT_TIMEOUT {
                if deb.poll(Instant::now()) {
                    on_change();
                }
            } else {
                // Fallo inesperado de la espera: cancelar y salir.
                // SAFETY: igual que arriba.
                unsafe {
                    let _ = CancelIoEx(**dir, Some(&ov));
                    let mut bytes = 0u32;
                    let _ = GetOverlappedResult(**dir, &ov, &mut bytes, true);
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, next: u32) -> Vec<u8> {
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut v = Vec::new();
        v.extend_from_slice(&next.to_le_bytes());
        v.extend_from_slice(&3u32.to_le_bytes()); // FILE_ACTION_MODIFIED
        v.extend_from_slice(&(units.len() as u32).to_le_bytes());
        v.extend_from_slice(&units);
        v
    }

    #[test]
    fn tres_guardados_seguidos_son_una_recarga() {
        let t0 = Instant::now();
        let mut d = Debouncer::new(DEBOUNCE);
        let mut disparos = 0;
        // Tres avisos separados por 100 ms; se consulta cada 50 ms.
        for ms in (0..=1200u64).step_by(50) {
            let now = t0 + Duration::from_millis(ms);
            if ms == 0 || ms == 100 || ms == 200 {
                d.notify(now);
            }
            if d.poll(now) {
                disparos += 1;
            }
        }
        assert_eq!(disparos, 1);
    }

    #[test]
    fn no_dispara_antes_de_los_500_ms() {
        let t0 = Instant::now();
        let mut d = Debouncer::new(DEBOUNCE);
        d.notify(t0);
        assert!(!d.poll(t0 + Duration::from_millis(499)));
        assert!(d.poll(t0 + Duration::from_millis(500)));
        assert!(!d.poll(t0 + Duration::from_millis(900)), "una sola vez");
    }

    #[test]
    fn un_aviso_reinicia_la_espera() {
        let t0 = Instant::now();
        let mut d = Debouncer::new(DEBOUNCE);
        d.notify(t0);
        d.notify(t0 + Duration::from_millis(400));
        assert!(!d.poll(t0 + Duration::from_millis(700)));
        assert!(d.poll(t0 + Duration::from_millis(900)));
    }

    #[test]
    fn dos_rafagas_separadas_son_dos_recargas() {
        let t0 = Instant::now();
        let mut d = Debouncer::new(DEBOUNCE);
        d.notify(t0);
        assert!(d.poll(t0 + Duration::from_millis(600)));
        d.notify(t0 + Duration::from_secs(10));
        assert!(d.poll(t0 + Duration::from_secs(11)));
    }

    #[test]
    fn remaining_sin_pendientes_es_none() {
        let mut d = Debouncer::new(DEBOUNCE);
        let t0 = Instant::now();
        assert_eq!(d.remaining(t0), None);
        d.notify(t0);
        assert_eq!(
            d.remaining(t0 + Duration::from_millis(200)),
            Some(Duration::from_millis(300))
        );
    }

    #[test]
    fn parsea_varias_entradas() {
        let mut a = entry("config.toml", 0);
        // relleno a múltiplo de 4 como hace el sistema
        while !a.len().is_multiple_of(4) {
            a.push(0);
        }
        let padded = a.len() as u32;
        a[0..4].copy_from_slice(&padded.to_le_bytes());
        a.extend(entry("otro.txt", 0));
        let names = parse_notify_buffer(&a);
        assert_eq!(
            names,
            vec!["config.toml".to_string(), "otro.txt".to_string()]
        );
    }

    #[test]
    fn buffer_vacio_o_truncado_no_entra_en_panico() {
        assert!(parse_notify_buffer(&[]).is_empty());
        assert!(parse_notify_buffer(&[1, 2, 3]).is_empty());
        let mut e = entry("config.toml", 0);
        e.truncate(e.len() - 4);
        assert!(parse_notify_buffer(&e).is_empty());
    }

    #[test]
    fn filtra_por_nombre_sin_distinguir_mayusculas() {
        let n = vec!["Config.TOML".to_string()];
        assert!(affects_file(&n, "config.toml"));
        assert!(!affects_file(&n, "otro.toml"));
        assert!(!affects_file(&[], "config.toml"));
    }
}
