//! Aceptación T9 — monitores y brillo: RF-01, RF-02, RF-03, RF-05, RNF-09.
//!
//! Solo contratos + `MockBackend` + `FakeClock`. Lo que necesita hardware vive
//! en `pendientes.rs`.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;

use brillo_core::backend::{BackendError, BrightnessBackend};
use brillo_core::engine::Event;
use brillo_core::ipc::{handle_direct, parse_level, IpcRequest, CODE_DDC_FAILURE};
use brillo_core::mock::{monitor, MockBackend, MockOp};
use brillo_core::model::{Action, Level, MonitorId, Target};
use common::*;

fn aliases() -> HashMap<String, MonitorId> {
    HashMap::from([
        ("principal".to_owned(), id(P)),
        ("secundario".to_owned(), id(S)),
    ])
}

fn set_id(mon: &str, v: u8) -> IpcRequest {
    IpcRequest::Set {
        actions: vec![Action {
            target: Target::Id(id(mon)),
            level: Level::Abs(v),
            fade_ms: 0,
        }],
    }
}

// ------------------------------------------------------------------- RF-01

#[test]
fn rf_01_list_muestra_numero_alias_nombre_id_y_ddc() {
    let mut mock = MockBackend::two_monitors();
    let lista = mock.list().unwrap();
    assert_eq!(lista.len(), 2);
    let indices: Vec<u8> = lista.iter().map(|m| m.index).collect();
    assert_eq!(indices, vec![1, 2], "numeración 1..n");
    assert_eq!(lista[0].alias.as_deref(), Some("principal"));
    assert_eq!(lista[0].name, "Samsung");
    assert_eq!(lista[0].id, id(P));
    assert!(lista[0].ddc);
    assert_eq!(lista[1].alias.as_deref(), Some("secundario"));
    assert_eq!(lista[1].id, id(S));

    // Lo que imprime `brillotray list --json` sin la app: mismos campos.
    let resp = handle_direct(&mut mock, &HashMap::new(), &IpcRequest::List);
    assert!(resp.ok);
    let filas = resp.data.as_array().unwrap();
    assert_eq!(filas.len(), 2);
    for fila in filas {
        for clave in ["index", "id", "alias", "name", "ddc"] {
            assert!(fila.get(clave).is_some(), "falta '{clave}' en {fila}");
        }
    }
}

#[test]
fn rf_01_un_monitor_sin_alias_se_lista_con_alias_nulo() {
    let mut mock = MockBackend::new(vec![monitor(1, P, None, "Samsung", true, 70)]);
    let resp = handle_direct(&mut mock, &HashMap::new(), &IpcRequest::List);
    assert!(resp.data[0]["alias"].is_null());
}

// ------------------------------------------------------------------- RF-02

#[test]
fn rf_02_el_id_es_fabricante_producto_y_conector() {
    let mut mock = MockBackend::two_monitors();
    for m in mock.list().unwrap() {
        let partes: Vec<&str> = m.id.0.split('-').collect();
        assert_eq!(partes.len(), 3, "FAB-PROD-CONECTOR: {}", m.id);
        assert_eq!(partes[0].len(), 3);
        assert!(partes[0].chars().all(|c| c.is_ascii_uppercase()));
        assert_eq!(partes[1].len(), 4);
        assert!(partes[1].chars().all(|c| c.is_ascii_hexdigit()));
        assert!(!partes[2].is_empty());
    }
}

#[test]
fn rf_02_el_alias_sigue_al_monitor_aunque_cambie_el_orden_de_enumeracion() {
    // Cambiar el monitor principal en Windows reordena la enumeración: el
    // índice cambia, el ID estable (y por tanto el alias) no.
    let mock = MockBackend::two_monitors();
    let antes = vec![
        monitor(1, P, None, "Samsung", true, 70),
        monitor(2, S, None, "LG", true, 60),
    ];
    let despues = vec![
        monitor(1, S, None, "LG", true, 60),
        monitor(2, P, None, "Samsung", true, 70),
    ];
    for lista in [antes, despues] {
        mock.set_monitors(lista.clone());
        let hallados = brillo_core::ipc::resolve_target(
            &Target::Alias("principal".into()),
            &lista,
            &aliases(),
        );
        assert_eq!(hallados.len(), 1);
        assert_eq!(hallados[0].id, id(P));
    }
}

// ------------------------------------------------------------------- RF-03

#[test]
fn rf_03_fija_0_50_y_100_en_cada_monitor_por_separado() {
    for (objetivo, otro) in [(P, S), (S, P)] {
        for v in [0u8, 50, 100] {
            let mut mock = MockBackend::two_monitors();
            let intacto = mock.brightness_of(&id(otro));
            let resp = handle_direct(&mut mock, &aliases(), &set_id(objetivo, v));
            assert!(resp.ok, "{resp:?}");
            assert_eq!(mock.brightness_of(&id(objetivo)), Some(v));
            assert_eq!(mock.get(&id(objetivo)).unwrap(), v, "get lee lo fijado");
            assert_eq!(mock.brightness_of(&id(otro)), intacto, "el otro no se toca");
        }
    }
}

#[test]
fn rf_03_el_porcentaje_se_acota_a_0_100() {
    let mut mock = MockBackend::two_monitors();
    let resp = handle_direct(&mut mock, &aliases(), &set_id(P, 250));
    assert!(resp.ok);
    assert_eq!(mock.brightness_of(&id(P)), Some(100));
    assert!(parse_level("101").is_err());
    assert_eq!(parse_level("0"), Ok(Level::Abs(0)));
    assert_eq!(parse_level("100"), Ok(Level::Abs(100)));
}

// ------------------------------------------------------------------- RF-05

#[test]
fn rf_05_monitor_sin_ddc_figura_deshabilitado_y_el_otro_sigue() {
    let mut mock = MockBackend::two_monitors();
    assert!(mock.set_ddc(&id(S), false));
    let lista = mock.list().unwrap();
    assert!(!lista[1].ddc);
    assert_eq!(lista[1].brightness, None);
    assert!(lista[0].ddc);

    assert_eq!(mock.set(&id(S), 10), Err(BackendError::NoDdc(id(S))));
    assert_eq!(mock.set(&id(P), 10), Ok(()));

    // Por la ruta directa, `set todos=30` aplica al sano y reporta el fallo DDC.
    let resp = handle_direct(
        &mut mock,
        &aliases(),
        &IpcRequest::Set {
            actions: vec![todos(Level::Abs(30))],
        },
    );
    assert_eq!(mock.brightness_of(&id(P)), Some(30));
    assert_eq!(resp.code, CODE_DDC_FAILURE);
}

#[test]
fn rf_05_el_motor_no_manda_nada_al_monitor_sin_ddc() {
    let mock = MockBackend::two_monitors();
    mock.set_ddc(&id(S), false);
    let mut h = harness_con(
        cfg(vec![], brillo_core::config::ManualOverride::Nunca),
        mock,
    );
    h.send(Event::Manual {
        actions: vec![todos(Level::Abs(25))],
    });
    assert_eq!(h.b(P), 25);
    assert!(h.escrituras(S).is_empty(), "sin DDC no se escribe");
}

// ------------------------------------------------------------------ RNF-09

#[test]
fn rnf_09_un_monitor_que_falla_no_detiene_a_los_otros() {
    let mut mock = MockBackend::two_monitors();
    mock.fail_next(MockOp::Set, Some(id(P)), BackendError::Io("DDC".into()));
    let resp = handle_direct(
        &mut mock,
        &aliases(),
        &IpcRequest::Set {
            actions: vec![todos(Level::Abs(40))],
        },
    );
    assert!(!resp.ok);
    assert_eq!(resp.code, CODE_DDC_FAILURE);
    assert_eq!(
        mock.brightness_of(&id(S)),
        Some(40),
        "el otro se aplicó igual"
    );
    assert_eq!(
        mock.brightness_of(&id(P)),
        Some(70),
        "el que falló no cambió"
    );
}

#[test]
fn rnf_09_el_workspace_prohibe_unwrap_y_expect_fuera_de_pruebas() {
    // La medición real es `cargo clippy -- -D clippy::unwrap_used -D clippy::expect_used`;
    // aquí se comprueba que la política queda declarada para todos los crates.
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let texto = std::fs::read_to_string(raiz).unwrap();
    assert!(texto.contains("unwrap_used = \"deny\""));
    assert!(texto.contains("expect_used = \"deny\""));
    let crate_toml = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"),
    )
    .unwrap();
    assert!(crate_toml.contains("[lints]\nworkspace = true"));
}
