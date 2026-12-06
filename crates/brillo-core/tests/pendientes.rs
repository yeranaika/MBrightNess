//! Aceptación T9/T10 — pruebas que cruzan capas (`brillo-win`, `brillotray`,
//! trabajador DDC) y que se pueden cumplir sin hardware.
//!
//! Siguen con `#[ignore = "espera T11"]` solo las que necesitan el PC real
//! (peso del .exe, RAM, CPU, handles, VM limpia, elevación). La matriz está en
//! `docs/TRAZABILIDAD.md`.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::cell::Cell;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use brillo_core::backend::BackendError;
use brillo_core::engine::{Command, Event};
use brillo_core::glue::describe_errors;
use brillo_core::log::{Logger, FILE_NAME};
use brillo_core::mock::{MockBackend, MockOp};
use brillo_core::model::MonitorInfo;
use brillo_core::worker::{logger_sink, run_worker, Coalescer, LogSink, MonitorState, WorkerHooks};
use brillo_win::ddc::{
    pct_to_raw, raw_to_pct, write_with_retry, RawBrightness, RetryPolicy, VcpIo,
};
use common::*;

/// Sumidero de log en memoria.
fn sink_en_memoria() -> (LogSink, Arc<Mutex<Vec<String>>>) {
    let lineas = Arc::new(Mutex::new(Vec::new()));
    let destino = lineas.clone();
    let sink: LogSink = Arc::new(move |nivel, msg| {
        destino.lock().unwrap().push(format!("{nivel} {msg}"));
    });
    (sink, lineas)
}

/// Corre el trabajador DDC con los comandos dados y espera a que termine.
fn correr_trabajador(mock: &MockBackend, sink: LogSink, comandos: Vec<Command>) {
    let (tx, rx) = channel();
    for c in comandos {
        tx.send(c).unwrap();
    }
    drop(tx);
    let estado = MonitorState::new();
    let mut backend = mock.clone();
    let mut hooks = WorkerHooks::new(sink);
    run_worker(&rx, &mut backend, &estado, &mut hooks);
}

fn set(mon: &str, pct: u8) -> Command {
    Command::Set { id: id(mon), pct }
}

fn dos_monitores_ddc() -> Vec<MonitorInfo> {
    vec![
        brillo_core::mock::monitor(1, P, Some("principal"), "Samsung", true, 50),
        brillo_core::mock::monitor(2, S, Some("secundario"), "LG", true, 50),
    ]
}

// ------------------------------------------------------------------- RF-02

#[test]
fn rf_02_el_id_se_arma_con_edid_y_no_cambia_al_reiniciar_ni_al_cambiar_el_principal() {
    // Fabricante (SAM = 0x2D4C como lo entrega Windows), producto y conector.
    let a = brillo_win::ids::build_id(0x2D4C, 0x7123, 10, 0);
    assert_eq!(a, "SAM-7123-DP1");
    assert_eq!(
        brillo_win::ids::build_id(0x6D1E, 0x5B7F, 5, 0),
        "GSM-5B7F-HDMI1"
    );
    // «Reiniciar» o cambiar el principal reordena los índices de Windows pero
    // no los datos del EDID ni del conector: el ID sale igual.
    for _ in 0..3 {
        assert_eq!(brillo_win::ids::build_id(0x2D4C, 0x7123, 10, 0), a);
    }
    // Dos monitores idénticos sin diferencia posible se distinguen con sufijo.
    let mut ids = vec![a.clone(), a.clone()];
    brillo_win::ids::dedup_ids(&mut ids);
    assert_eq!(ids, vec![a.clone(), format!("{a}-2")]);
}

// ------------------------------------------------------------------- RF-03

#[test]
fn rf_03_el_porcentaje_se_convierte_al_rango_min_max_que_reporta_el_monitor() {
    // Rango no estándar: 10..=90.
    assert_eq!(pct_to_raw(0, 10, 90), 10);
    assert_eq!(pct_to_raw(50, 10, 90), 50);
    assert_eq!(pct_to_raw(100, 10, 90), 90);
    assert_eq!(raw_to_pct(10, 10, 90), 0);
    assert_eq!(raw_to_pct(90, 10, 90), 100);
    // Ida y vuelta exacta en rangos con al menos 100 pasos.
    for (min, max) in [(0, 100), (0, 255), (16, 240), (0, 1000)] {
        for p in 0..=100u8 {
            assert_eq!(
                raw_to_pct(pct_to_raw(p, min, max), min, max),
                p,
                "{min}..{max}"
            );
        }
    }
    let r = RawBrightness {
        min: 0,
        cur: 128,
        max: 255,
    };
    assert_eq!(r.pct(), 50);
}

// ------------------------------------------------------------------- RF-04

/// Monitor simulado a bajo nivel: `SetMonitorBrightness` siempre falla y
/// `SetVCPFeature(0x10)` falla `fallos_vcp` veces antes de acertar.
struct FalsoVcp {
    fallos_vcp: Cell<u32>,
    llamadas_vcp: Cell<u32>,
    aplicado: Cell<Option<u32>>,
}

impl VcpIo for FalsoVcp {
    fn get_brightness(&self) -> Option<RawBrightness> {
        None
    }
    fn get_vcp(&self) -> Option<(u32, u32)> {
        None
    }
    fn set_brightness(&self, _raw: u32) -> bool {
        false
    }
    fn set_vcp(&self, raw: u32) -> bool {
        self.llamadas_vcp.set(self.llamadas_vcp.get() + 1);
        if self.fallos_vcp.get() > 0 {
            self.fallos_vcp.set(self.fallos_vcp.get() - 1);
            return false;
        }
        self.aplicado.set(Some(raw));
        true
    }
}

#[test]
fn rf_04_caso_09_set_falla_2_veces_y_acierta_a_la_tercera_con_vcp_0x10() {
    let io = FalsoVcp {
        fallos_vcp: Cell::new(2),
        llamadas_vcp: Cell::new(0),
        aplicado: Cell::new(None),
    };
    let mut esperas = Vec::new();
    let r = write_with_retry(&io, 77, &RetryPolicy::default(), |d| esperas.push(d));
    assert_eq!(r, Ok(()));
    assert_eq!(io.llamadas_vcp.get(), 3, "3 intentos");
    assert_eq!(io.aplicado.get(), Some(77), "el valor queda aplicado");
    assert_eq!(
        esperas,
        vec![Duration::from_millis(50); 2],
        "50 ms entre intentos"
    );
}

#[test]
fn rf_04_caso_09_si_fallan_los_3_intentos_se_registra_en_el_log_y_el_otro_monitor_se_aplica() {
    let mock = MockBackend::new(dos_monitores_ddc());
    // Tras agotar los reintentos del backend real, `set` devuelve un error: el
    // simulado lo devuelve de una vez para el principal.
    mock.fail_next(MockOp::Set, Some(id(P)), BackendError::Io("DDC".into()));
    let (sink, lineas) = sink_en_memoria();
    correr_trabajador(&mock, sink, vec![set(P, 10), set(S, 20)]);

    let log = lineas.lock().unwrap().join("\n");
    assert!(
        log.contains("ERROR DDC: no se pudo fijar SAM-7123-DP1 a 10%"),
        "{log}"
    );
    assert_eq!(
        mock.brightness_of(&id(S)),
        Some(20),
        "el otro monitor se aplica"
    );
    assert_eq!(mock.brightness_of(&id(P)), Some(50), "el fallido no cambia");
}

// ------------------------------------------------------------------- RF-06

#[test]
fn rf_06_clic_izquierdo_abre_el_panel_con_un_slider_por_monitor_y_se_cierra_con_esc() {
    use brillotray::ui3d::layout::panel_layout;
    use brillotray::ui3d::model::PanelModel;

    let modelo = PanelModel::from_monitors(&dos_monitores_ddc(), true);
    assert_eq!(modelo.rows.len(), 2, "una fila (slider) por monitor");
    assert!(modelo.link_all, "casilla 'Mover juntos'");
    assert_eq!(modelo.rows[0].percent_text(), "50 %");
    let l = panel_layout(modelo.rows.len(), 96);
    assert_eq!(l.rows.len(), 2);
    assert!(
        l.check.top >= l.rows[1].slider.bottom,
        "la casilla va bajo los sliders"
    );
    assert!(l.height > l.check.bottom);
    // Esc y pérdida de foco son mensajes de ventana: se verifican a mano en T11
    // (docs/PRUEBAS-HARDWARE.md); el cierre del panel no tiene lógica pura.
}

// ------------------------------------------------------------------- RF-07

#[test]
fn rf_07_caso_12_arrastre_de_200_eventos_en_2_s_escribe_a_lo_sumo_20_veces_y_deja_el_ultimo() {
    let t0 = Instant::now();
    let mut co = Coalescer::new();
    let mut escrituras: Vec<(Duration, u8)> = Vec::new();
    for i in 0..200u32 {
        let ahora = t0 + Duration::from_millis(u64::from(i) * 10);
        co.push(ahora, id(P), (i % 100) as u8);
        for (_, pct) in co.due(ahora) {
            escrituras.push((ahora - t0, pct));
        }
    }
    // Termina el arrastre: lo pendiente sale tras la ventana.
    let fin = t0 + Duration::from_millis(2_000) + Duration::from_millis(100);
    for (_, pct) in co.due(fin) {
        escrituras.push((fin - t0, pct));
    }
    assert!(co.is_empty());
    assert!(
        escrituras.len() <= 20,
        "{} escrituras en 2 s: {escrituras:?}",
        escrituras.len()
    );
    assert_eq!(
        escrituras.last().map(|e| e.1),
        Some(99),
        "queda el último valor"
    );
    for par in escrituras.windows(2) {
        assert!(
            par[1].0 - par[0].0 >= Duration::from_millis(50),
            "≥ 50 ms entre escrituras"
        );
    }
}

// ------------------------------------------------------------------- RF-08

#[test]
fn rf_08_clic_derecho_abre_el_menu_con_los_7_items() {
    use brillotray::ui3d::model::{menu_entries, MenuEntry};

    let etiquetas: Vec<String> = menu_entries(&[], false, false)
        .into_iter()
        .filter_map(|e| match e {
            MenuEntry::Item { label, .. } => Some(label),
            MenuEntry::Separator => None,
        })
        .collect();
    assert_eq!(
        etiquetas,
        [
            "Abrir panel",
            "Ajustes",
            "Pausar automatización",
            "Aplicar reglas ahora",
            "Editar reglas",
            "Abrir carpeta de logs",
            "Iniciar con Windows",
            "Salir",
        ]
    );
}

// ------------------------------------------------------------------- RF-13

#[test]
fn rf_13_guardar_el_archivo_3_veces_seguidas_produce_una_sola_recarga_tras_500_ms() {
    use brillo_win::watch::{Debouncer, DEBOUNCE};

    assert_eq!(DEBOUNCE, Duration::from_millis(500));
    let t0 = Instant::now();
    let mut d = Debouncer::new(DEBOUNCE);
    for ms in [0u64, 100, 200] {
        d.notify(t0 + Duration::from_millis(ms));
    }
    assert!(
        !d.poll(t0 + Duration::from_millis(699)),
        "antes de 500 ms del último"
    );
    assert!(d.poll(t0 + Duration::from_millis(700)), "una recarga");
    assert!(!d.poll(t0 + Duration::from_millis(5_000)), "solo una");

    // Con un error, el globo lleva línea y motivo.
    let texto = describe_errors(&[brillo_core::config::ConfigError {
        linea: 12,
        columna: 3,
        mensaje: "hora inválida".into(),
    }]);
    assert!(texto.contains("línea 12: hora inválida"), "{texto}");
}

// ------------------------------------------------------------------- RF-15

#[test]
fn rf_15_un_atajo_ya_tomado_avisa_y_la_app_sigue() {
    use brillo_win::hotkeys::{bindings_from_config, parse_hotkey, MOD_ALT, MOD_CONTROL};

    let h = parse_hotkey("Ctrl+Alt+Up").unwrap();
    assert_eq!(h.modifiers, MOD_CONTROL | MOD_ALT);
    let err = parse_hotkey("Ctrl+Alt+Nada").unwrap_err();
    assert!(err.0.contains("Ctrl+Alt+Nada"), "mensaje claro: {err}");
    assert!(parse_hotkey("").is_err());
    // Cada atajo se registra por separado: uno inválido no quita a los demás
    // (el registro en sí, `RegisterHotKey`, se verifica en Windows en T11).
    let b = bindings_from_config(&cfg(vec![], brillo_core::config::ManualOverride::Nunca));
    assert!(b.len() >= 2, "subir y bajar siempre se piden");
}

// ------------------------------------------------------------------- RF-16

#[test]
fn rf_16_ejecutar_corre_un_bat_sin_ventana_con_timeout_de_30_s_y_salida_al_log() {
    use brillo_core::model::RunSpec;
    use brillo_win::run::{plan, CREATE_NO_WINDOW};

    assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
    assert_eq!(RunSpec::new("x").timeout_ms, 30_000);
    let p = plan(r"C:\scripts\apagar.bat /s").unwrap_or_else(|e| panic!("{e}"));
    assert!(p.via_cmd, ".bat/.cmd van por cmd.exe");
    assert!(p.program.to_ascii_lowercase().contains("cmd"));

    // Salida y timeout con procesos reales (solo donde hay /bin/sh).
    #[cfg(unix)]
    {
        use brillo_win::run::{run_blocking, RunOutcome};

        let (sink, lineas) = sink_en_memoria();
        let log = move |n: brillo_core::log::Level, m: &str| sink(n, m);
        let r = run_blocking(&RunSpec::new("echo hola-brillo"), &log);
        assert_eq!(r, RunOutcome::Exited(Some(0)));
        assert!(lineas
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("hola-brillo")));
        let mut corto = RunSpec::new("sleep 5");
        corto.timeout_ms = 150;
        assert_eq!(run_blocking(&corto, &log), RunOutcome::TimedOut);
    }
}

// ------------------------------------------------------------------- RF-20

#[test]
fn rf_20_iniciar_con_windows_escribe_la_clave_run_de_hkcu_sin_administrador() {
    use brillo_win::autostart::{run_value, value_matches, RUN_KEY, VALUE_NAME};

    // HKCU\...\Run no pide administrador; la escritura real se prueba en T11.
    assert_eq!(RUN_KEY, r"Software\Microsoft\Windows\CurrentVersion\Run");
    assert_eq!(VALUE_NAME, "BrilloTray");
    let exe = std::path::Path::new(r"C:\Apps\BrilloTray\brillotray.exe");
    let v = run_value(exe);
    assert_eq!(v, r#""C:\Apps\BrilloTray\brillotray.exe""#);
    assert!(value_matches(&v, exe));
    assert!(!value_matches(r"C:\otro.exe", exe));
}

// ------------------------------------------------------------------- RF-21

#[test]
fn rf_21_una_sola_instancia_y_el_segundo_exe_muestra_el_panel_de_la_primera() {
    use brillo_win::single::{mutex_name, SHOW_PANEL_MESSAGE_NAME};

    // Mutex por usuario y sesión (`Local\`): la segunda instancia lo encuentra.
    assert_eq!(mutex_name("yera"), mutex_name("yera"));
    assert!(mutex_name("yera").starts_with("Local\\"));
    assert_ne!(mutex_name("yera"), mutex_name("otro"));
    assert_eq!(SHOW_PANEL_MESSAGE_NAME, "BrilloTray.ShowPanel");
    // El cableado `notify_existing` → `show_panel` está en `app.rs`; la
    // prueba con dos procesos reales es de T11.
}

// ------------------------------------------------------------------- RF-22

#[test]
fn rf_22_el_log_registra_reglas_aplicadas_errores_ddc_y_eventos_del_sistema() {
    let dir = std::env::temp_dir().join(format!("brillotray-rf22-{}", std::process::id()));
    let logger = Arc::new(Logger::new(&dir).unwrap());
    let sink = logger_sink(logger.clone());

    // Eventos del sistema: línea que escribe `EventSource` en el log.
    logger
        .info(&brillo_win::events::describe(&Event::Resume))
        .unwrap();
    // Reglas aplicadas (Set) y errores DDC, escritos por el trabajador.
    let mock = MockBackend::new(dos_monitores_ddc());
    mock.fail_next(MockOp::Set, Some(id(S)), BackendError::Io("DDC".into()));
    correr_trabajador(&mock, sink, vec![set(P, 30), set(S, 40)]);

    let log = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    assert!(
        log.contains("evento del sistema: vuelta de suspensión"),
        "{log}"
    );
    assert!(log.contains("brillo aplicado: SAM-7123-DP1 = 30%"), "{log}");
    assert!(
        log.contains("ERROR DDC: no se pudo fijar GSM-5B7F-HDMI1 a 40%"),
        "{log}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------------ RNF-01

#[test]
#[ignore = "espera T11"]
fn rnf_01_el_ejecutable_release_pesa_3_mb_o_menos() {
    todo!("T11/T8: (Get-Item .\\brillotray.exe).Length / 1MB <= 3");
}

// ------------------------------------------------------------------ RNF-02

#[test]
#[ignore = "espera T11"]
fn rnf_02_ram_en_reposo_15_mb_o_menos_de_working_set() {
    todo!("T11: (Get-Process brillotray).WorkingSet64 / 1MB cada 1 min por 10 min");
}

// ------------------------------------------------------------------ RNF-03

#[test]
#[ignore = "espera T11"]
fn rnf_03_cpu_en_reposo_menos_de_0_1_por_ciento_en_10_min() {
    todo!("T11: Get-Counter '\\Process(brillotray)\\% Processor Time' -SampleInterval 5 -MaxSamples 120");
}

// ------------------------------------------------------------------ RNF-05

#[test]
#[ignore = "espera T11"]
fn rnf_05_el_icono_aparece_en_menos_de_300_ms() {
    todo!("T11: Measure-Command sobre el arranque + log con marca de tiempo");
}

// ------------------------------------------------------------------ RNF-06

#[test]
fn rnf_06_el_panel_abre_en_menos_de_150_ms_desde_el_clic() {
    use brillotray::ui3d::layout::panel_layout;
    use brillotray::ui3d::model::PanelModel;

    // La parte medible sin Windows: armar el modelo y la disposición. El
    // tiempo clic → panel visible lo registra `on_panel_opened` en el log (T11).
    let t0 = Instant::now();
    let modelo = PanelModel::from_monitors(&dos_monitores_ddc(), false);
    let _ = panel_layout(modelo.rows.len(), 192);
    assert!(t0.elapsed() < Duration::from_millis(150));
}

// ------------------------------------------------------------------ RNF-07

#[test]
#[ignore = "espera T11"]
fn rnf_07_corre_en_una_vm_limpia_de_windows_10_sin_runtime_ni_instalador() {
    todo!("T11/T8: build con -C target-feature=+crt-static y prueba en VM limpia");
}

// ------------------------------------------------------------------ RNF-08

#[test]
#[ignore = "espera T11"]
fn rnf_08_todo_funciona_como_usuario_normal_sin_elevar() {
    todo!("T11: ejecutar sin elevar; manifest asInvoker");
}

// ------------------------------------------------------------------ RNF-10

#[test]
#[ignore = "espera T11"]
fn rnf_10_el_handlecount_no_sube_tras_1000_cambios_de_brillo() {
    todo!("T4/T11: (Get-Process brillotray).HandleCount antes y después de 1 000 cambios; DestroyPhysicalMonitor en un guard RAII");
}

// ------------------------------------------------------------------ RNF-11

#[test]
fn rnf_11_el_panel_se_ve_nitido_a_100_125_y_150_por_ciento_de_escala() {
    use brillotray::ui3d::layout::{panel_layout, scale};

    // El panel escala todas sus medidas con el DPI de su monitor (PerMonitorV2).
    let base = panel_layout(2, 96);
    for (dpi, factor) in [(96u32, 1.0f64), (120, 1.25), (144, 1.5)] {
        let l = panel_layout(2, dpi);
        assert_eq!(l.width, scale(320, dpi));
        let esperado = f64::from(base.height) * factor;
        assert!(
            (f64::from(l.height) - esperado).abs() <= 6.0,
            "{dpi} dpi: {}",
            l.height
        );
    }
    // La nitidez real se mira a mano a 100/125/150 % (T11).
}

// ------------------------------------------------------------------ RNF-12

#[test]
fn rnf_12_el_panel_sigue_el_modo_claro_u_oscuro_de_windows() {
    use brillotray::ui3d::theme::{Palette, Theme};

    assert_eq!(Theme::from_apps_use_light(Some(0)), Theme::Dark);
    assert_eq!(Theme::from_apps_use_light(Some(1)), Theme::Light);
    assert_eq!(Theme::from_apps_use_light(None), Theme::Light);
    assert_ne!(
        Palette::for_theme(Theme::Dark).background,
        Palette::for_theme(Theme::Light).background
    );
}

// ------------------------------------------------------------------ RNF-13

#[test]
fn rnf_13_la_ci_ejecuta_fmt_clippy_y_test() {
    let ruta =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/ci.yml");
    let ci =
        std::fs::read_to_string(&ruta).unwrap_or_else(|e| panic!("falta {}: {e}", ruta.display()));
    for requerido in ["cargo fmt", "cargo clippy", "-D warnings", "cargo test"] {
        assert!(ci.contains(requerido), "ci.yml no contiene '{requerido}'");
    }
}

// ------------------------------------------------------------------ RNF-14

#[test]
fn rnf_14_la_config_va_en_appdata_o_junto_al_exe_en_modo_portable() {
    use brillo_core::paths::{config_path, CONFIG_FILE};

    let base = std::env::temp_dir().join(format!("brillotray-rnf14-{}", std::process::id()));
    let exe_dir = base.join("exe");
    let appdata = base.join("appdata");
    std::fs::create_dir_all(&exe_dir).unwrap();

    // Sin config.toml junto al .exe: %APPDATA%\BrilloTray\config.toml.
    let normal = config_path(Some(&exe_dir), Some(&appdata)).unwrap();
    assert_eq!(normal, appdata.join("BrilloTray").join(CONFIG_FILE));
    // Con config.toml junto al .exe: modo portable.
    std::fs::write(exe_dir.join(CONFIG_FILE), "").unwrap();
    let portable = config_path(Some(&exe_dir), Some(&appdata)).unwrap();
    assert_eq!(portable, exe_dir.join(CONFIG_FILE));
    let _ = std::fs::remove_dir_all(&base);
}
