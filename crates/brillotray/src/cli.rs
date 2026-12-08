//! CLI de MBrightNess (RF-17, RF-18, RF-19): `list`, `get`, `set`, `apply`,
//! `pause`, `resume`, `reload`, `status` y `rule <nombre>`, con `--json`.
//!
//! [`run`] intenta hablar con la instancia en ejecución por la named pipe
//! ([`IpcChannel`]); si no hay ninguna, actúa directo sobre los monitores
//! mediante el cierre `direct`. El código de salida sigue RF-19.

use std::ffi::OsString;
use std::io::Write;

use brillo_core::ipc::{
    parse_assignments, parse_target, ChannelError, IpcChannel, IpcRequest, IpcResponse,
    CODE_NO_RESPONSE, CODE_USAGE,
};
use brillo_core::model::Target;
use serde_json::Value;

/// Texto de ayuda de la CLI.
pub const USAGE: &str = "\
Uso: MBrightNess [--json] <comando> [argumentos]

Comandos:
  list                    lista los monitores
  get [destino]           brillo actual (por defecto, todos)
  set destino=valor ...   fija el brillo; valor: 0-100, +N o -N
  apply                   aplica ahora las reglas vigentes
  pause | resume          pausa o reanuda la automatización
  reload                  recarga config.toml
  status                  estado de la app
  rule <nombre>           ejecuta una regla

Destino: todos, un número (1..n) o un alias.  Ejemplo: MBrightNess set principal=40
Códigos de salida: 0 ok, 1 uso incorrecto, 2 monitor no encontrado,
  3 fallo DDC, 4 error de config, 5 app no responde.
";

/// Resultado de interpretar la línea de comandos.
#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    /// Se pidió la ayuda (`-h`/`--help`).
    Help,
    /// Un comando a ejecutar.
    Run {
        /// Petición equivalente al comando.
        request: IpcRequest,
        /// `true` si se pidió salida JSON.
        json: bool,
    },
}

/// Interpreta los argumentos (sin el nombre del programa).
///
/// El error es un mensaje de uso incorrecto (código de salida 1).
pub fn parse(args: Vec<OsString>) -> Result<Parsed, String> {
    let mut pargs = pico_args::Arguments::from_vec(args);
    if pargs.contains(["-h", "--help"]) {
        return Ok(Parsed::Help);
    }
    let json = pargs.contains("--json");
    let command: Option<String> = pargs.opt_free_from_str().map_err(|e| e.to_string())?;
    let rest: Vec<String> = pargs
        .finish()
        .into_iter()
        .map(|a| {
            a.into_string()
                .map_err(|_| "argumento con caracteres no válidos".to_string())
        })
        .collect::<Result<_, _>>()?;
    if let Some(opt) = rest.iter().find(|a| a.starts_with("--")) {
        return Err(format!("opción desconocida: {opt}"));
    }
    let command = command.ok_or("falta el comando")?;
    let no_args = |req: IpcRequest| {
        if rest.is_empty() {
            Ok(req)
        } else {
            Err(format!("'{command}' no recibe argumentos"))
        }
    };
    let request = match command.as_str() {
        "list" => no_args(IpcRequest::List)?,
        "apply" => no_args(IpcRequest::Apply)?,
        "pause" => no_args(IpcRequest::Pause)?,
        "resume" => no_args(IpcRequest::Resume)?,
        "reload" => no_args(IpcRequest::Reload)?,
        "status" => no_args(IpcRequest::Status)?,
        "get" => match rest.as_slice() {
            [] => IpcRequest::Get {
                target: Target::All,
            },
            [one] => IpcRequest::Get {
                target: parse_target(one),
            },
            _ => return Err("'get' recibe un solo destino".into()),
        },
        "set" => {
            if rest.is_empty() {
                return Err("'set' necesita al menos destino=valor".into());
            }
            IpcRequest::Set {
                actions: parse_assignments(&rest)?,
            }
        }
        "rule" => match rest.as_slice() {
            [name] => IpcRequest::Rule { name: name.clone() },
            _ => return Err("'rule' necesita exactamente un nombre".into()),
        },
        other => return Err(format!("comando desconocido: {other}")),
    };
    Ok(Parsed::Run { request, json })
}

/// Ejecuta la CLI y devuelve el código de salida del proceso (RF-19).
///
/// `app` es el canal a la instancia en ejecución; si responde
/// [`ChannelError::NotRunning`] se llama a `direct` (RF-18). Escribe el
/// resultado en `out` y los errores legibles en `err`.
pub fn run(
    args: Vec<OsString>,
    app: &mut dyn IpcChannel,
    direct: &mut dyn FnMut(&IpcRequest) -> IpcResponse,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let (request, json) = match parse(args) {
        Ok(Parsed::Help) => {
            let _ = out.write_all(USAGE.as_bytes());
            return 0;
        }
        Ok(Parsed::Run { request, json }) => (request, json),
        Err(msg) => {
            let resp = IpcResponse::error(CODE_USAGE, msg);
            render(&resp, false, true, out, err);
            return resp.exit_code();
        }
    };
    let (resp, json) = match app.send(&request) {
        Ok(resp) => (resp, json),
        Err(ChannelError::NotRunning) => (direct(&request), json),
        Err(ChannelError::NoResponse(why)) => (
            IpcResponse::error(CODE_NO_RESPONSE, format!("la app no responde: {why}")),
            json,
        ),
    };
    render(&resp, json, false, out, err);
    resp.exit_code()
}

fn render(resp: &IpcResponse, json: bool, usage: bool, out: &mut dyn Write, err: &mut dyn Write) {
    if json {
        let line = serde_json::to_string(resp).unwrap_or_default();
        let _ = writeln!(out, "{line}");
        return;
    }
    let text = human(&resp.data);
    if !text.is_empty() {
        let _ = writeln!(out, "{text}");
    }
    match (&resp.error, resp.ok) {
        (Some(msg), _) => {
            let _ = writeln!(err, "error: {msg}");
            if usage {
                let _ = writeln!(err, "Use 'MBrightNess --help' para ver los comandos.");
            }
        }
        (None, true) if text.is_empty() => {
            let _ = writeln!(out, "ok");
        }
        _ => {}
    }
}

/// Formato legible de los datos de una respuesta.
fn human(data: &Value) -> String {
    match data {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(human_row).collect::<Vec<_>>().join("\n"),
        Value::Object(map) => match map.get("monitors") {
            Some(Value::Array(_)) => {
                let mut lines: Vec<String> = map
                    .iter()
                    .filter(|(k, _)| k.as_str() != "monitors")
                    .map(|(k, v)| format!("{k}: {}", scalar(v)))
                    .collect();
                lines.push(human(&map["monitors"]));
                lines.join("\n")
            }
            _ => serde_json::to_string_pretty(data).unwrap_or_default(),
        },
        other => other.to_string(),
    }
}

fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn human_row(item: &Value) -> String {
    let Some(map) = item.as_object() else {
        return scalar(item);
    };
    let field = |k: &str| map.get(k).filter(|v| !v.is_null());
    let mut parts = Vec::new();
    if let Some(i) = field("index") {
        parts.push(scalar(i));
    }
    if let Some(a) = field("alias") {
        parts.push(scalar(a));
    }
    if let Some(id) = field("id") {
        parts.push(scalar(id));
    }
    if let Some(n) = field("name") {
        parts.push(scalar(n));
    }
    if map.get("ddc") == Some(&Value::Bool(false)) {
        parts.push("sin DDC/CI".into());
    }
    if let Some(b) = field("brightness") {
        parts.push(format!("{}%", scalar(b)));
    }
    parts.join("  ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    use brillo_core::backend::BackendError;
    use brillo_core::ipc::{
        handle_direct, CODE_CONFIG_ERROR, CODE_DDC_FAILURE, CODE_MONITOR_NOT_FOUND,
    };
    use brillo_core::mock::{MockBackend, MockOp};
    use brillo_core::model::{Level, MonitorId};
    use serde_json::json;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    /// Canal que simula que la app no está corriendo.
    struct NoApp;
    impl IpcChannel for NoApp {
        fn send(&mut self, _: &IpcRequest) -> Result<IpcResponse, ChannelError> {
            Err(ChannelError::NotRunning)
        }
    }

    /// Canal que simula la app respondiendo siempre `resp`.
    struct App(IpcResponse, Vec<IpcRequest>);
    impl IpcChannel for App {
        fn send(&mut self, r: &IpcRequest) -> Result<IpcResponse, ChannelError> {
            self.1.push(r.clone());
            Ok(self.0.clone())
        }
    }

    /// Canal que simula una app colgada.
    struct Hung;
    impl IpcChannel for Hung {
        fn send(&mut self, _: &IpcRequest) -> Result<IpcResponse, ChannelError> {
            Err(ChannelError::NoResponse("timeout de 2 s".into()))
        }
    }

    fn principal() -> MonitorId {
        MonitorId("SAM-7123-DP1".into())
    }

    /// Ejecuta la CLI sin app, con el mock como backend directo.
    fn run_direct(backend: &mut MockBackend, items: &[&str]) -> (i32, String, String) {
        let aliases = HashMap::from([("principal".to_string(), principal())]);
        let mut direct = |req: &IpcRequest| handle_direct(backend, &aliases, req);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(args(items), &mut NoApp, &mut direct, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    fn run_app(app: &mut dyn IpcChannel, items: &[&str]) -> (i32, String, String) {
        let mut direct = |_: &IpcRequest| IpcResponse::error(CODE_USAGE, "no debe usarse");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(args(items), app, &mut direct, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    // --- parseo ---

    #[test]
    fn parsea_todos_los_comandos() {
        let run = |items: &[&str]| match parse(args(items)).unwrap() {
            Parsed::Run { request, json } => (request, json),
            Parsed::Help => panic!("ayuda inesperada"),
        };
        assert_eq!(run(&["list"]).0, IpcRequest::List);
        assert_eq!(run(&["apply"]).0, IpcRequest::Apply);
        assert_eq!(run(&["pause"]).0, IpcRequest::Pause);
        assert_eq!(run(&["resume"]).0, IpcRequest::Resume);
        assert_eq!(run(&["reload"]).0, IpcRequest::Reload);
        assert_eq!(run(&["status"]).0, IpcRequest::Status);
        assert_eq!(
            run(&["get"]).0,
            IpcRequest::Get {
                target: Target::All
            }
        );
        assert_eq!(
            run(&["get", "2"]).0,
            IpcRequest::Get {
                target: Target::Index(2)
            }
        );
        assert_eq!(
            run(&["rule", "noche"]).0,
            IpcRequest::Rule {
                name: "noche".into()
            }
        );
        let (req, json) = run(&["set", "principal=40", "todos=-10", "--json"]);
        assert!(json);
        let IpcRequest::Set { actions } = req else {
            panic!("se esperaba set");
        };
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[1].level, Level::Rel(-10));
        // --json antes del comando también vale.
        assert!(run(&["--json", "list"]).1);
    }

    #[test]
    fn parseo_rechaza_uso_incorrecto() {
        for bad in [
            &[][..],
            &["explotar"],
            &["list", "extra"],
            &["set"],
            &["set", "principal"],
            &["set", "principal=101"],
            &["get", "1", "2"],
            &["rule"],
            &["rule", "a", "b"],
            &["list", "--nada"],
        ] {
            assert!(parse(args(bad)).is_err(), "{bad:?} debe fallar");
        }
        assert_eq!(parse(args(&["--help"])), Ok(Parsed::Help));
    }

    // --- códigos de salida RF-19 ---

    #[test]
    fn codigo_0_ok_directo_set_en_el_mock() {
        let mut b = MockBackend::two_monitors();
        let (code, out, _) = run_direct(&mut b, &["set", "principal=40"]);
        assert_eq!(code, 0, "{out}");
        assert_eq!(b.brightness_of(&principal()), Some(40));
    }

    #[test]
    fn codigo_0_ok_con_la_app_corriendo() {
        let mut app = App(IpcResponse::ok(json!([])), Vec::new());
        let (code, out, _) = run_app(&mut app, &["set", "principal=40"]);
        assert_eq!(code, 0);
        assert_eq!(out.trim(), "ok");
        let IpcRequest::Set { actions } = &app.1[0] else {
            panic!("la app debía recibir un set");
        };
        assert_eq!(actions[0].target, Target::Alias("principal".into()));
        assert_eq!(actions[0].level, Level::Abs(40));
    }

    #[test]
    fn codigo_1_uso_incorrecto() {
        let mut b = MockBackend::two_monitors();
        let (code, out, err) = run_direct(&mut b, &["set", "principal=abc"]);
        assert_eq!(code, 1);
        assert!(out.is_empty());
        assert!(err.contains("error:"), "{err}");
        let (code, ..) = run_direct(&mut b, &[]);
        assert_eq!(code, 1);
    }

    #[test]
    fn codigo_2_monitor_no_encontrado() {
        let mut b = MockBackend::two_monitors();
        let (code, _, err) = run_direct(&mut b, &["set", "9=10"]);
        assert_eq!(code, 2);
        assert!(err.contains("monitor no encontrado"), "{err}");
        let (code, ..) = run_direct(&mut b, &["get", "fantasma"]);
        assert_eq!(code, i32::from(CODE_MONITOR_NOT_FOUND));
    }

    #[test]
    fn codigo_3_fallo_ddc() {
        let mut b = MockBackend::two_monitors();
        b.fail_next(MockOp::Set, Some(principal()), BackendError::Io("x".into()));
        let (code, ..) = run_direct(&mut b, &["set", "principal=10"]);
        assert_eq!(code, i32::from(CODE_DDC_FAILURE));
        // Con la app: la respuesta de la app manda.
        let mut app = App(IpcResponse::error(CODE_DDC_FAILURE, "ddc"), Vec::new());
        assert_eq!(run_app(&mut app, &["set", "1=10"]).0, 3);
    }

    #[test]
    fn codigo_4_error_de_config() {
        let mut app = App(
            IpcResponse::error(CODE_CONFIG_ERROR, "línea 12: hora inválida"),
            Vec::new(),
        );
        let (code, _, err) = run_app(&mut app, &["reload"]);
        assert_eq!(code, 4);
        assert!(err.contains("línea 12"), "{err}");
    }

    #[test]
    fn codigo_5_app_no_responde() {
        let (code, _, err) = run_app(&mut Hung, &["status"]);
        assert_eq!(code, 5);
        assert!(err.contains("no responde"), "{err}");
        // Sin app, los comandos que la requieren también dan 5.
        let mut b = MockBackend::two_monitors();
        assert_eq!(run_direct(&mut b, &["pause"]).0, 5);
    }

    // --- salida ---

    #[test]
    fn salida_json_es_una_linea_valida() {
        let mut b = MockBackend::two_monitors();
        let (code, out, _) = run_direct(&mut b, &["--json", "list"]);
        assert_eq!(code, 0);
        assert_eq!(out.lines().count(), 1);
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["data"][0]["id"], "SAM-7123-DP1");
        assert_eq!(v["data"][0]["alias"], "principal");
    }

    #[test]
    fn salida_json_de_errores_va_a_stdout_con_su_codigo() {
        let mut b = MockBackend::two_monitors();
        let (code, out, err) = run_direct(&mut b, &["--json", "get", "fantasma"]);
        assert_eq!(code, 2);
        assert!(err.is_empty());
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            (v["ok"].clone(), v["code"].clone()),
            (json!(false), json!(2))
        );
    }

    #[test]
    fn salida_legible_de_list() {
        let mut b = MockBackend::two_monitors();
        let (_, out, _) = run_direct(&mut b, &["list"]);
        assert!(
            out.contains("1  principal  SAM-7123-DP1  Samsung  70%"),
            "{out}"
        );
        assert!(out.contains("2  secundario"), "{out}");
    }

    #[test]
    fn ayuda_sale_con_codigo_0() {
        let mut b = MockBackend::two_monitors();
        let (code, out, _) = run_direct(&mut b, &["--help"]);
        assert_eq!(code, 0);
        assert!(out.contains("Códigos de salida"));
    }
}
