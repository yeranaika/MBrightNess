//! Logger mínimo a archivo con rotación (RF-22), sin `tracing`.
//!
//! Escribe en `<dir>/brillotray.log`. Cuando la próxima línea haría pasar el
//! archivo de `max_bytes` (1 MB por defecto), rota:
//! `brillotray.log.1` → `brillotray.log.2`, `brillotray.log` → `brillotray.log.1`
//! y abre uno nuevo. Con `max_files = 3` nunca hay más de 3 archivos.
//!
//! [`Logger`] es `Send + Sync`: se comparte entre hilos con `Arc<Logger>`.
//! Nunca hace pánico; los errores de E/S se devuelven al llamador.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use chrono::Local;

/// Tamaño máximo por archivo de log: 1 MB (RF-22).
pub const MAX_BYTES: u64 = 1024 * 1024;
/// Cantidad máxima de archivos de log, contando el actual (RF-22).
pub const MAX_FILES: usize = 3;
/// Nombre del archivo de log actual.
pub const FILE_NAME: &str = "brillotray.log";

/// Nivel de un mensaje de log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Error.
    Error,
    /// Advertencia.
    Warn,
    /// Información (reglas aplicadas, eventos del sistema).
    Info,
    /// Detalle para depuración.
    Debug,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // `pad` respeta el ancho pedido (`{:<5}`).
        f.pad(match self {
            Level::Error => "ERROR",
            Level::Warn => "WARN",
            Level::Info => "INFO",
            Level::Debug => "DEBUG",
        })
    }
}

/// Carpeta de logs por defecto: `%LOCALAPPDATA%\BrilloTray\logs` (RF-22).
///
/// Devuelve `None` si `LOCALAPPDATA` no está definida (por ejemplo en Linux).
pub fn default_log_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("BrilloTray").join("logs"))
}

struct State {
    /// `None` solo si una rotación falló a medias; se reabre al escribir.
    file: Option<File>,
    size: u64,
}

/// Logger a archivo con rotación por tamaño.
pub struct Logger {
    dir: PathBuf,
    max_bytes: u64,
    max_files: usize,
    state: Mutex<State>,
}

impl fmt::Debug for Logger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Logger")
            .field("dir", &self.dir)
            .field("max_bytes", &self.max_bytes)
            .field("max_files", &self.max_files)
            .finish()
    }
}

impl Logger {
    /// Abre (o crea) el log en `dir` con los límites de RF-22 (1 MB × 3).
    pub fn new(dir: impl Into<PathBuf>) -> io::Result<Logger> {
        Self::with_limits(dir, MAX_BYTES, MAX_FILES)
    }

    /// Abre (o crea) el log en `dir` con límites propios (útil en pruebas).
    /// `max_files` se fuerza a un mínimo de 1.
    pub fn with_limits(
        dir: impl Into<PathBuf>,
        max_bytes: u64,
        max_files: usize,
    ) -> io::Result<Logger> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        let (file, size) = open_append(&dir.join(FILE_NAME))?;
        Ok(Logger {
            dir,
            max_bytes,
            max_files: max_files.max(1),
            state: Mutex::new(State {
                file: Some(file),
                size,
            }),
        })
    }

    /// Carpeta donde se escriben los logs.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Ruta del archivo de log actual.
    pub fn path(&self) -> PathBuf {
        self.dir.join(FILE_NAME)
    }

    /// Escribe una línea `AAAA-MM-DD HH:MM:SS.mmm NIVEL mensaje`, rotando antes
    /// si hace falta.
    pub fn log(&self, level: Level, msg: &str) -> io::Result<()> {
        let line = format!(
            "{} {:<5} {}\n",
            Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            level,
            msg
        );
        let len = line.len() as u64;
        let mut state = self.lock();
        if state.file.is_none() {
            let (file, size) = open_append(&self.path())?;
            state.file = Some(file);
            state.size = size;
        }
        if state.size > 0 && state.size + len > self.max_bytes {
            self.rotate(&mut state)?;
        }
        let Some(file) = state.file.as_mut() else {
            return Err(io::Error::other("archivo de log no disponible"));
        };
        file.write_all(line.as_bytes())?;
        file.flush()?;
        state.size += len;
        Ok(())
    }

    /// Atajo para [`Level::Error`].
    pub fn error(&self, msg: &str) -> io::Result<()> {
        self.log(Level::Error, msg)
    }

    /// Atajo para [`Level::Warn`].
    pub fn warn(&self, msg: &str) -> io::Result<()> {
        self.log(Level::Warn, msg)
    }

    /// Atajo para [`Level::Info`].
    pub fn info(&self, msg: &str) -> io::Result<()> {
        self.log(Level::Info, msg)
    }

    /// Atajo para [`Level::Debug`].
    pub fn debug(&self, msg: &str) -> io::Result<()> {
        self.log(Level::Debug, msg)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn rotated(&self, n: usize) -> PathBuf {
        self.dir.join(format!("{FILE_NAME}.{n}"))
    }

    fn rotate(&self, state: &mut State) -> io::Result<()> {
        let current = self.path();
        // Cerrar el archivo actual antes de renombrarlo (Windows no permite
        // renombrar un archivo abierto).
        state.file = None;
        state.size = 0;
        if self.max_files == 1 {
            // Sin respaldos: se trunca el archivo actual.
            state.file = Some(File::create(&current)?);
            return Ok(());
        }
        remove_if_exists(&self.rotated(self.max_files - 1))?;
        for n in (1..self.max_files - 1).rev() {
            let from = self.rotated(n);
            if from.exists() {
                fs::rename(&from, self.rotated(n + 1))?;
            }
        }
        fs::rename(&current, self.rotated(1))?;
        let (file, size) = open_append(&current)?;
        state.file = Some(file);
        state.size = size;
        Ok(())
    }
}

fn open_append(path: &Path) -> io::Result<(File, u64)> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let size = file.metadata()?.len();
    Ok((file, size))
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carpeta(nombre: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("brillo-log-{}-{nombre}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn archivos(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn escribe_lineas_con_nivel_y_hora() {
        let dir = carpeta("basico");
        let log = Logger::new(&dir).unwrap();
        log.info("regla mañana aplicada").unwrap();
        log.error("DDC falló en SAM-7123-DP1").unwrap();
        let texto = fs::read_to_string(log.path()).unwrap();
        let lineas: Vec<&str> = texto.lines().collect();
        assert_eq!(lineas.len(), 2);
        assert!(lineas[0].contains(" INFO  regla mañana aplicada"));
        assert!(lineas[1].contains(" ERROR DDC falló en SAM-7123-DP1"));
        assert_eq!(&lineas[0][4..5], "-");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rota_y_nunca_pasa_de_tres_archivos() {
        let dir = carpeta("rotacion");
        let log = Logger::with_limits(&dir, 200, 3).unwrap();
        for i in 0..100 {
            log.info(&format!("mensaje número {i:03} con relleno"))
                .unwrap();
        }
        assert_eq!(
            archivos(&dir),
            vec!["brillotray.log", "brillotray.log.1", "brillotray.log.2"]
        );
        for f in archivos(&dir) {
            let len = fs::metadata(dir.join(&f)).unwrap().len();
            assert!(len <= 200, "{f} mide {len} bytes");
        }
        // El último mensaje está en el archivo actual y los más viejos se descartaron.
        let actual = fs::read_to_string(log.path()).unwrap();
        assert!(actual.contains("mensaje número 099"));
        let todo: String = archivos(&dir)
            .iter()
            .map(|f| fs::read_to_string(dir.join(f)).unwrap())
            .collect();
        assert!(!todo.contains("mensaje número 000"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retoma_tamano_al_reabrir() {
        let dir = carpeta("reabrir");
        {
            let log = Logger::with_limits(&dir, 120, 3).unwrap();
            log.info("primera sesión, línea larga de relleno").unwrap();
        }
        let log = Logger::with_limits(&dir, 120, 3).unwrap();
        log.info("segunda sesión, otra línea larga de relleno")
            .unwrap();
        assert_eq!(archivos(&dir), vec!["brillotray.log", "brillotray.log.1"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn limites_por_defecto_rf22() {
        assert_eq!(MAX_BYTES, 1_048_576);
        assert_eq!(MAX_FILES, 3);
        let dir = carpeta("mb");
        let log = Logger::new(&dir).unwrap();
        let relleno = "x".repeat(1000);
        // ~3,1 MB de mensajes: deben quedar exactamente 3 archivos de ≤ 1 MB.
        for _ in 0..3200 {
            log.debug(&relleno).unwrap();
        }
        let lista = archivos(&dir);
        assert_eq!(lista.len(), 3);
        for f in lista {
            assert!(fs::metadata(dir.join(&f)).unwrap().len() <= MAX_BYTES);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
