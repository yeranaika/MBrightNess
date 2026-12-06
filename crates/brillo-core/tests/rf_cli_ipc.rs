//! Aceptación T9 — protocolo IPC y semántica de la CLI: RF-17, RF-18, RF-19.
//!
//! La interpretación de argumentos (`cli::parse`) y el render viven en el
//! crate `brillotray` y las prueba T6 allí; aquí se verifica el contrato que
//! comparten CLI, pipe y motor (`brillo_core::ipc`) de punta a punta.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::channel;
use std::time::Duration;

use brillo_core::backend::{BackendError, BrightnessBackend};
use brillo_core::clock::SystemClock;
use brillo_core::config::{parse, ManualOverride};
use brillo_core::engine::{run_with, Command, Env, Event};
use brillo_core::ipc::{
    call_stream, decode_request, decode_response, dispatch_to_engine, encode_request,
    encode_response, handle_direct, parse_assignments, serve_stream, ChannelError, IpcRequest,
    IpcResponse, CODE_CONFIG_ERROR, CODE_DDC_FAILURE, CODE_MONITOR_NOT_FOUND, CODE_NO_RESPONSE,
    CODE_OK, CODE_USAGE,
};
use brillo_core::mock::{MockBackend, MockOp};
use brillo_core::model::{Level, MonitorId, Target};
use common::*;
use serde_json::Value;

fn aliases() -> HashMap<String, MonitorId> {
    HashMap::from([
        ("principal".to_owned(), id(P)),
        ("secundario".to_owned(), id(S)),
    ])
}

fn todas_las_ordenes() -> Vec<(&'static str, IpcRequest)> {
    vec![
        ("list", IpcRequest::List),
        (
            "get",
            IpcRequest::Get {
                target: Target::All,
            },
        ),
        (
            "set",
            IpcRequest::Set {
                actions: parse_assignments(&["principal=40", "todos=-10", "2=+5"]).unwrap(),
            },
        ),
        ("apply", IpcRequest::Apply),
        ("pause", IpcRequest::Pause),
        ("resume", IpcRequest::Resume),
        ("reload", IpcRequest::Reload),
        ("status", IpcRequest::Status),
        (
            "rule",
            IpcRequest::Rule {
                name: "noche".into(),
            },
        ),
    ]
}

/// Flujo en memoria: lee de `entrada` y acumula lo escrito en `salida`.
struct Duplex {
    entrada: Cursor<Vec<u8>>,
    salida: Vec<u8>,
}

impl Duplex {
    fn nuevo(entrada: &str) -> Self {
        Duplex {
            entrada: Cursor::new(entrada.as_bytes().to_vec()),
            salida: Vec::new(),
        }
    }
}

impl Read for Duplex {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.entrada.read(buf)
    }
}

impl Write for Duplex {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.salida.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Motor real en su hilo (bloqueado en `recv`), sin hardware.
fn motor_en_hilo() -> (
    std::sync::mpsc::Sender<Event>,
    std::sync::mpsc::Receiver<Command>,
    std::thread::JoinHandle<()>,
) {
    let (tx_ev, rx_ev) = channel();
    let (tx_cmd, rx_cmd) = channel();
    let config = cfg(vec![], ManualOverride::Nunca);
    let env = Env::new(MockBackend::two_monitors());
    let hilo = std::thread::spawn(move || run_with(rx_ev, tx_cmd, SystemClock, config, env));
    (tx_ev, rx_cmd, hilo)
}

// ------------------------------------------------------------------- RF-17

#[test]
fn rf_17_cada_orden_va_y_vuelve_por_el_protocolo_json_con_version() {
    for (op, req) in todas_las_ordenes() {
        let linea = encode_request(&req);
        assert!(!linea.contains('\n'), "una línea por mensaje");
        let v: Value = serde_json::from_str(&linea).unwrap();
        assert_eq!(v["op"], op, "{linea}");
        assert_eq!(v["v"], 1, "versión en cada mensaje: {linea}");
        assert_eq!(decode_request(&linea).unwrap(), req);
    }
    let resp = IpcResponse::ok(serde_json::json!([1, 2]));
    let v: Value = serde_json::from_str(&encode_response(&resp)).unwrap();
    for clave in ["ok", "code", "data", "error", "v"] {
        assert!(v.get(clave).is_some(), "falta {clave}");
    }
    assert_eq!(decode_response(&encode_response(&resp)).unwrap(), resp);
}

#[test]
fn rf_17_la_app_atiende_las_9_ordenes() {
    let c = cfg(
        vec![a_las("noche", 22, 30, vec![abs("principal", 25, 0)])],
        ManualOverride::HastaSiguienteRegla,
    );
    let mut h = harness(c);
    for (op, req) in todas_las_ordenes() {
        let resp = h.ipc(req);
        assert!(resp.ok, "{op}: {resp:?}");
        assert_eq!(resp.exit_code(), 0);
    }
    // `rule` con un nombre inexistente es uso incorrecto.
    let r = h.ipc(IpcRequest::Rule {
        name: "no-existe".into(),
    });
    assert_eq!(r.code, CODE_USAGE);
}

#[test]
fn rf_17_list_get_y_status_devuelven_datos_para_los_scripts() {
    let mut h = harness(cfg(vec![], ManualOverride::Nunca));
    let lista = h.ipc(IpcRequest::List);
    assert_eq!(lista.data.as_array().unwrap().len(), 2);
    let get = h.ipc(IpcRequest::Get {
        target: Target::Alias("principal".into()),
    });
    assert_eq!(get.data[0]["brightness"], 70);
    h.ipc(IpcRequest::Pause);
    let estado = h.ipc(IpcRequest::Status);
    assert_eq!(estado.data["paused"], true);
    h.ipc(IpcRequest::Resume);
    assert_eq!(h.ipc(IpcRequest::Status).data["paused"], false);
}

#[test]
fn rf_17_set_acepta_destino_igual_valor_absoluto_y_relativo() {
    let acciones = parse_assignments(&["principal=40", "todos=-10", "2=+5"]).unwrap();
    assert_eq!(acciones.len(), 3);
    assert_eq!(acciones[0].target, Target::Alias("principal".into()));
    assert_eq!(acciones[0].level, Level::Abs(40));
    assert_eq!(acciones[1].target, Target::All);
    assert_eq!(acciones[1].level, Level::Rel(-10));
    assert_eq!(acciones[2].target, Target::Index(2));
    assert_eq!(acciones[2].level, Level::Rel(5));
}

// ------------------------------------------------------------------- RF-18

#[test]
fn rf_18_con_la_app_corriendo_la_peticion_pasa_por_el_motor() {
    let (tx_ev, rx_cmd, hilo) = motor_en_hilo();
    let espera = Duration::from_secs(2);
    let set = IpcRequest::Set {
        actions: parse_assignments(&["principal=40"]).unwrap(),
    };
    let resp = dispatch_to_engine(&tx_ev, set, espera);
    assert!(resp.ok, "{resp:?}");
    let cmd = rx_cmd.recv_timeout(espera).unwrap();
    assert_eq!(
        cmd,
        Command::Set { id: id(P), pct: 40 },
        "el motor ordena el cambio al trabajador DDC"
    );
    let lista = dispatch_to_engine(&tx_ev, IpcRequest::List, espera);
    assert_eq!(lista.data.as_array().unwrap().len(), 2);
    tx_ev.send(Event::Quit).unwrap();
    hilo.join().unwrap();
}

#[test]
fn rf_18_sin_la_app_la_cli_actua_directo_sobre_los_monitores() {
    let mut mock = MockBackend::two_monitors();
    let set = IpcRequest::Set {
        actions: parse_assignments(&["principal=40"]).unwrap(),
    };
    let resp = handle_direct(&mut mock, &aliases(), &set);
    assert!(resp.ok, "{resp:?}");
    assert_eq!(mock.brightness_of(&id(P)), Some(40));
    assert_eq!(mock.brightness_of(&id(S)), Some(60));
    let estado = handle_direct(&mut mock, &aliases(), &IpcRequest::Status);
    assert_eq!(estado.data["running"], false, "no hay app");
}

#[test]
fn rf_18_ambas_rutas_dan_la_misma_lista_de_monitores() {
    let (tx_ev, _rx_cmd, hilo) = motor_en_hilo();
    let por_app = dispatch_to_engine(&tx_ev, IpcRequest::List, Duration::from_secs(2));
    let mut mock = MockBackend::two_monitors();
    let directo = handle_direct(&mut mock, &aliases(), &IpcRequest::List);
    let ids = |r: &IpcResponse| -> Vec<String> {
        r.data
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(ids(&por_app), ids(&directo));
    tx_ev.send(Event::Quit).unwrap();
    hilo.join().unwrap();
}

#[test]
fn rf_18_el_protocolo_funciona_sobre_un_flujo_real_cliente_servidor() {
    // Mismo código que usa la named pipe (`call_stream`/`serve_stream`),
    // aquí sobre un socket local porque la pipe real es solo Windows.
    let escucha = TcpListener::bind("127.0.0.1:0").unwrap();
    let direccion = escucha.local_addr().unwrap();
    let mut mock = MockBackend::two_monitors();
    let servidor = std::thread::spawn(move || {
        let (mut conexion, _) = escucha.accept().unwrap();
        serve_stream(&mut conexion, |req| {
            handle_direct(&mut mock, &aliases(), &req)
        })
        .unwrap();
    });
    let mut cliente = TcpStream::connect(direccion).unwrap();
    cliente
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let resp = call_stream(&mut cliente, &IpcRequest::List).unwrap();
    assert!(resp.ok);
    assert_eq!(resp.data.as_array().unwrap().len(), 2);
    servidor.join().unwrap();
}

// ------------------------------------------------------------------- RF-19

#[test]
fn rf_19_los_codigos_de_salida_son_0_1_2_3_4_5() {
    assert_eq!(
        [
            CODE_OK,
            CODE_USAGE,
            CODE_MONITOR_NOT_FOUND,
            CODE_DDC_FAILURE,
            CODE_CONFIG_ERROR,
            CODE_NO_RESPONSE
        ],
        [0, 1, 2, 3, 4, 5]
    );
}

#[test]
fn rf_19_codigo_0_ok() {
    let mut mock = MockBackend::two_monitors();
    let resp = handle_direct(&mut mock, &aliases(), &IpcRequest::List);
    assert_eq!(resp.exit_code(), 0);
}

#[test]
fn rf_19_codigo_1_uso_incorrecto() {
    // Mensaje inválido por la pipe: la respuesta es código 1 y no llega al motor.
    let mut flujo = Duplex::nuevo("esto no es json\n");
    serve_stream(&mut flujo, |_| panic!("no debe llamar al manejador")).unwrap();
    let resp = decode_response(&String::from_utf8(flujo.salida).unwrap()).unwrap();
    assert_eq!(resp.exit_code(), 1);
    // `destino=valor` mal formado y valores fuera de rango.
    assert!(parse_assignments(&["principal"]).is_err());
    assert!(parse_assignments(&["principal=101"]).is_err());
    // Un nombre de regla inexistente también es uso incorrecto.
    let mut h = harness(cfg(vec![], ManualOverride::Nunca));
    let r = h.ipc(IpcRequest::Rule {
        name: "nada".into(),
    });
    assert_eq!(r.exit_code(), 1);
    // Y una respuesta de error nunca sale con 0.
    assert_ne!(IpcResponse::error(0, "x").exit_code(), 0);
}

#[test]
fn rf_19_codigo_2_monitor_no_encontrado() {
    let mut mock = MockBackend::two_monitors();
    let get = IpcRequest::Get {
        target: Target::Alias("fantasma".into()),
    };
    assert_eq!(handle_direct(&mut mock, &aliases(), &get).exit_code(), 2);
    let set = IpcRequest::Set {
        actions: parse_assignments(&["7=50"]).unwrap(),
    };
    assert_eq!(handle_direct(&mut mock, &aliases(), &set).exit_code(), 2);
    // También por la ruta de la app.
    let mut h = harness(cfg(vec![], ManualOverride::Nunca));
    assert_eq!(h.ipc(get).exit_code(), 2);
}

#[test]
fn rf_19_codigo_3_fallo_ddc() {
    let mut mock = MockBackend::two_monitors();
    mock.fail_next(MockOp::Set, Some(id(P)), BackendError::Io("DDC".into()));
    let set = IpcRequest::Set {
        actions: parse_assignments(&["principal=40"]).unwrap(),
    };
    assert_eq!(handle_direct(&mut mock, &aliases(), &set).exit_code(), 3);
    // Monitor con DDC/CI desactivado.
    mock.set_ddc(&id(S), false);
    let set = IpcRequest::Set {
        actions: parse_assignments(&["secundario=40"]).unwrap(),
    };
    assert_eq!(handle_direct(&mut mock, &aliases(), &set).exit_code(), 3);
    assert_eq!(mock.set(&id(P), 10), Ok(()), "el fallo era de una sola vez");
}

#[test]
fn rf_19_codigo_4_error_de_config() {
    let malo = "[[regla]]\nnombre = \"x\"\ncuando = \"99:99\"\nbrillo = { todos = 5 }\n";
    let mut h = harness_with(
        cfg(vec![], ManualOverride::Nunca),
        MockBackend::two_monitors(),
        move |e| e.with_loader(move || parse(malo)),
    );
    let resp = h.ipc(IpcRequest::Reload);
    assert_eq!(resp.exit_code(), 4);
    assert!(resp.error.unwrap().contains("línea 3"));
}

#[test]
fn rf_19_codigo_5_app_no_responde() {
    // Motor desaparecido.
    let (tx, rx) = channel::<Event>();
    drop(rx);
    let resp = dispatch_to_engine(&tx, IpcRequest::List, Duration::from_millis(100));
    assert_eq!(resp.exit_code(), 5);
    // Motor vivo pero que no contesta a tiempo.
    let (tx, _rx) = channel::<Event>();
    let resp = dispatch_to_engine(&tx, IpcRequest::List, Duration::from_millis(50));
    assert_eq!(resp.exit_code(), 5);
    // Conexión cerrada sin respuesta.
    let mut vacio = Duplex::nuevo("");
    assert!(matches!(
        call_stream(&mut vacio, &IpcRequest::List),
        Err(ChannelError::NoResponse(_))
    ));
    // Órdenes que necesitan la app, sin app.
    let mut mock = MockBackend::two_monitors();
    for req in [IpcRequest::Apply, IpcRequest::Pause, IpcRequest::Reload] {
        assert_eq!(handle_direct(&mut mock, &aliases(), &req).exit_code(), 5);
    }
}
