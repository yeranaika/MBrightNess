//! Ejecutar programas de `ejecutar` (RF-16, semántica 9, T5).
//!
//! - Sin ventana (`CREATE_NO_WINDOW`), sin pasar por `cmd` salvo `.bat`/`.cmd`.
//! - Timeout (30 s por defecto, `RunSpec::timeout_ms`): al vencer se mata el proceso.
//! - stdout y stderr línea a línea al log.
//!
//! `std::process::Command` usa `CreateProcessW` por debajo. La interpretación
//! de la línea de comando ([`plan`]) es pura y se prueba en Linux.

use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use brillo_core::log::Level;
use brillo_core::model::RunSpec;

/// `CREATE_NO_WINDOW`.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Cómo se lanzará una línea de comando.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Programa a lanzar (`cmd.exe` si el destino es `.bat`/`.cmd`).
    pub program: String,
    /// Argumentos en crudo, tal como irán en la línea de comando.
    pub raw_args: String,
    /// `true` si va por `cmd.exe /d /c` porque el destino es `.bat`/`.cmd`.
    pub via_cmd: bool,
}

/// Interpreta `ejecutar`: `"C:\ruta con espacios\x.exe" arg1 arg2` o
/// `C:\scripts\x.bat arg`. Sin comillas, el programa llega hasta el primer espacio.
pub fn plan(command: &str) -> Result<Plan, String> {
    let cmd = command.trim();
    if cmd.is_empty() {
        return Err("comando vacío".into());
    }
    let (program, rest) = if let Some(after) = cmd.strip_prefix('"') {
        match after.find('"') {
            Some(end) => (&after[..end], after[end + 1..].trim_start()),
            None => return Err(format!("comillas sin cerrar en '{cmd}'")),
        }
    } else {
        match cmd.find(char::is_whitespace) {
            Some(i) => (&cmd[..i], cmd[i..].trim_start()),
            None => (cmd, ""),
        }
    };
    if program.is_empty() {
        return Err(format!("falta el programa en '{cmd}'"));
    }
    let lower = program.to_ascii_lowercase();
    if lower.ends_with(".bat") || lower.ends_with(".cmd") {
        let inner = if rest.is_empty() {
            format!("\"{program}\"")
        } else {
            format!("\"{program}\" {rest}")
        };
        Ok(Plan {
            program: "cmd.exe".into(),
            raw_args: format!("/d /c \"{inner}\""),
            via_cmd: true,
        })
    } else {
        Ok(Plan {
            program: program.to_owned(),
            raw_args: rest.to_owned(),
            via_cmd: false,
        })
    }
}

/// Resultado de una ejecución.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    /// Terminó con este código de salida (`None` si lo mató una señal).
    Exited(Option<i32>),
    /// Superó el timeout y fue terminado.
    TimedOut,
    /// No se pudo lanzar.
    SpawnFailed(String),
}

fn build(plan: &Plan) -> Command {
    let mut c = Command::new(&plan.program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(CREATE_NO_WINDOW);
        if !plan.raw_args.is_empty() {
            c.raw_arg(&plan.raw_args);
        }
    }
    #[cfg(not(windows))]
    {
        c.args(plan.raw_args.split_whitespace());
    }
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

fn pump<R: Read + Send + 'static>(r: R, tag: &'static str, tx: mpsc::Sender<String>) {
    thread::spawn(move || {
        for line in BufReader::new(r).lines().map_while(Result::ok) {
            if tx.send(format!("[{tag}] {line}")).is_err() {
                break;
            }
        }
    });
}

/// Ejecuta `spec` y bloquea hasta que termina o vence el timeout. Cada línea
/// de stdout/stderr y el resultado se pasan a `log`.
pub fn run_blocking(spec: &RunSpec, log: &dyn Fn(Level, &str)) -> RunOutcome {
    let plan = match plan(&spec.command) {
        Ok(p) => p,
        Err(e) => {
            log(Level::Error, &format!("ejecutar: {e}"));
            return RunOutcome::SpawnFailed(e);
        }
    };
    let mut child = match build(&plan).spawn() {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("no se pudo ejecutar '{}': {e}", spec.command);
            log(Level::Error, &msg);
            return RunOutcome::SpawnFailed(msg);
        }
    };
    log(Level::Info, &format!("ejecutar: '{}'", spec.command));
    let (tx, rx) = mpsc::channel::<String>();
    if let Some(o) = child.stdout.take() {
        pump(o, "stdout", tx.clone());
    }
    if let Some(e) = child.stderr.take() {
        pump(e, "stderr", tx.clone());
    }
    drop(tx);

    let timeout = Duration::from_millis(u64::from(spec.timeout_ms));
    let start = Instant::now();
    let outcome = loop {
        // Vacía la salida disponible mientras espera.
        while let Ok(line) = rx.try_recv() {
            log(Level::Info, &line);
        }
        match child.try_wait() {
            Ok(Some(status)) => break RunOutcome::Exited(status.code()),
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let msg = format!("error esperando '{}': {e}", spec.command);
                log(Level::Error, &msg);
                break RunOutcome::SpawnFailed(msg);
            }
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            log(
                Level::Error,
                &format!(
                    "ejecutar: '{}' superó el timeout de {} ms y fue terminado",
                    spec.command, spec.timeout_ms
                ),
            );
            break RunOutcome::TimedOut;
        }
        thread::sleep(Duration::from_millis(20));
    };
    // Salida restante (gracia corta: un nieto puede mantener la tubería abierta).
    let grace = Instant::now();
    while grace.elapsed() < Duration::from_millis(300) {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => log(Level::Info, &line),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if let RunOutcome::Exited(code) = &outcome {
        let msg = match code {
            Some(c) => format!("ejecutar: '{}' terminó con código {c}", spec.command),
            None => format!("ejecutar: '{}' terminó sin código", spec.command),
        };
        log(
            if matches!(code, Some(0)) {
                Level::Info
            } else {
                Level::Warn
            },
            &msg,
        );
    }
    outcome
}

/// Lanza [`run_blocking`] en un hilo aparte (no bloquea al motor ni al trabajador).
pub fn spawn(
    spec: RunSpec,
    log: impl Fn(Level, &str) + Send + 'static,
) -> std::io::Result<thread::JoinHandle<RunOutcome>> {
    thread::Builder::new()
        .name("brillo-run".into())
        .spawn(move || run_blocking(&spec, &log))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn exe_simple_con_argumentos() {
        let p = plan("notepad.exe a b").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            p,
            Plan {
                program: "notepad.exe".into(),
                raw_args: "a b".into(),
                via_cmd: false
            }
        );
    }

    #[test]
    fn ruta_con_comillas_y_espacios() {
        let p =
            plan(r#""C:\Program Files\x\y.exe" --flag "a b""#).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.program, r"C:\Program Files\x\y.exe");
        assert_eq!(p.raw_args, r#"--flag "a b""#);
        assert!(!p.via_cmd);
    }

    #[test]
    fn bat_y_cmd_van_por_cmd() {
        for ext in ["bat", "BAT", "cmd", "Cmd"] {
            let p = plan(&format!(r"C:\scripts\avisar.{ext}")).unwrap_or_else(|e| panic!("{e}"));
            assert!(p.via_cmd, "{ext}");
            assert_eq!(p.program, "cmd.exe");
            assert_eq!(p.raw_args, format!(r#"/d /c ""C:\scripts\avisar.{ext}"""#));
        }
    }

    #[test]
    fn bat_con_comillas_y_argumentos() {
        let p = plan(r#""C:\mis scripts\a.bat" uno dos"#).unwrap_or_else(|e| panic!("{e}"));
        assert!(p.via_cmd);
        assert_eq!(p.raw_args, r#"/d /c ""C:\mis scripts\a.bat" uno dos""#);
    }

    #[test]
    fn un_exe_no_pasa_por_cmd() {
        let p = plan("powershell.exe -File x.ps1").unwrap_or_else(|e| panic!("{e}"));
        assert!(!p.via_cmd);
        assert_eq!(p.program, "powershell.exe");
    }

    #[test]
    fn errores_de_comando() {
        assert!(plan("").is_err());
        assert!(plan("   ").is_err());
        assert!(plan(r#""C:\sin cerrar"#).is_err());
        assert!(plan(r#""" arg"#).is_err());
    }

    type Lines = Arc<Mutex<Vec<String>>>;

    fn collect() -> (Lines, impl Fn(Level, &str) + Send + 'static) {
        let store = Arc::new(Mutex::new(Vec::new()));
        let s2 = Arc::clone(&store);
        (store, move |_l: Level, m: &str| {
            if let Ok(mut v) = s2.lock() {
                v.push(m.to_owned());
            }
        })
    }

    #[cfg(unix)]
    #[test]
    fn captura_stdout_y_stderr() {
        let (store, log) = collect();
        let out = run_blocking(&RunSpec::new("sh -c echo_hola"), &log);
        // `sh -c echo_hola` falla (comando inexistente): sale con código != 0 y escribe a stderr.
        assert!(
            matches!(out, RunOutcome::Exited(Some(c)) if c != 0),
            "{out:?}"
        );
        let lines = store.lock().map(|v| v.clone()).unwrap_or_default();
        assert!(lines.iter().any(|l| l.starts_with("[stderr]")), "{lines:?}");
    }

    #[cfg(unix)]
    #[test]
    fn stdout_va_al_log() {
        let (store, log) = collect();
        let out = run_blocking(&RunSpec::new("printf hola"), &log);
        assert_eq!(out, RunOutcome::Exited(Some(0)));
        let lines = store.lock().map(|v| v.clone()).unwrap_or_default();
        assert!(lines.iter().any(|l| l == "[stdout] hola"), "{lines:?}");
    }

    #[cfg(unix)]
    #[test]
    fn timeout_mata_el_proceso() {
        let (store, log) = collect();
        let spec = RunSpec {
            command: "sleep 10".into(),
            timeout_ms: 200,
        };
        let t0 = Instant::now();
        let out = run_blocking(&spec, &log);
        assert_eq!(out, RunOutcome::TimedOut);
        assert!(t0.elapsed() < Duration::from_secs(5));
        let lines = store.lock().map(|v| v.clone()).unwrap_or_default();
        assert!(lines.iter().any(|l| l.contains("timeout")), "{lines:?}");
    }

    #[test]
    fn programa_inexistente_no_entra_en_panico() {
        let (store, log) = collect();
        let out = run_blocking(&RunSpec::new("brillotray-no-existe-xyz"), &log);
        assert!(matches!(out, RunOutcome::SpawnFailed(_)));
        assert!(store.lock().map(|v| !v.is_empty()).unwrap_or(false));
    }

    #[test]
    fn timeout_por_defecto_es_30_s() {
        assert_eq!(RunSpec::new("x").timeout_ms, 30_000);
    }
}
