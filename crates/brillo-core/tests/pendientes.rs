//! Aceptación T9 — pruebas que dependen de hardware, de la UI de Windows o de
//! código que aún no existe (T4, T5, T7, T8, T10, T11).
//!
//! Todas van `#[ignore = "espera Tn"]` y fallan con `todo!` al quitarles el
//! ignore hasta que la tarea indicada las complete. La matriz está en
//! `docs/TRAZABILIDAD.md`. Cuando se pueda, el cuerpo ya prepara el escenario
//! con `MockBackend`.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use brillo_core::backend::BackendError;
use brillo_core::mock::{MockBackend, MockOp};
use common::*;

// ------------------------------------------------------------------- RF-02

#[test]
#[ignore = "espera T4"]
fn rf_02_el_id_se_arma_con_edid_y_no_cambia_al_reiniciar_ni_al_cambiar_el_principal() {
    todo!("T4/T11: DdcBackend::list devuelve el mismo MonitorId tras reiniciar y tras cambiar el monitor principal");
}

// ------------------------------------------------------------------- RF-03

#[test]
#[ignore = "espera T4"]
fn rf_03_el_porcentaje_se_convierte_al_rango_min_max_que_reporta_el_monitor() {
    todo!("T4: DdcBackend convierte 0..=100 al rango mín/máx de GetMonitorBrightness y de vuelta");
}

// ------------------------------------------------------------------- RF-04

#[test]
#[ignore = "espera T4"]
fn rf_04_caso_09_set_falla_2_veces_y_acierta_a_la_tercera_con_vcp_0x10() {
    let mock = MockBackend::two_monitors();
    mock.fail_times(MockOp::Set, Some(id(P)), BackendError::Io("DDC".into()), 2);
    assert_eq!(mock.pending_failures().len(), 2);
    todo!("T4: DdcBackend::set reintenta con SetVCPFeature(0x10), hasta 3 intentos con 50 ms de espera; el valor queda aplicado");
}

#[test]
#[ignore = "espera T10"]
fn rf_04_caso_09_si_fallan_los_3_intentos_se_registra_en_el_log_y_el_otro_monitor_se_aplica() {
    let mock = MockBackend::two_monitors();
    mock.fail_times(MockOp::Set, Some(id(P)), BackendError::Io("DDC".into()), 3);
    assert_eq!(mock.pending_failures().len(), 3);
    todo!("T10: el trabajador DDC registra el error en el log (RF-22) y sigue con el otro monitor");
}

// ------------------------------------------------------------------- RF-06

#[test]
#[ignore = "espera T7"]
fn rf_06_clic_izquierdo_abre_el_panel_con_un_slider_por_monitor_y_se_cierra_con_esc() {
    todo!("T7: panel con trackbar por monitor, porcentaje, casilla 'Mover juntos'; se cierra al perder el foco o con Esc");
}

// ------------------------------------------------------------------- RF-07

#[test]
#[ignore = "espera T10"]
fn rf_07_caso_12_arrastre_de_200_eventos_en_2_s_escribe_a_lo_sumo_20_veces_y_deja_el_ultimo() {
    let mock = MockBackend::two_monitors();
    assert!(mock.sets().is_empty());
    todo!("T10: el trabajador DDC agrupa Command::Set por monitor (último valor, 100 ms) y respeta 50 ms entre escrituras: ≤ 20 sets y el último valor es el del último evento");
}

// ------------------------------------------------------------------- RF-08

#[test]
#[ignore = "espera T7"]
fn rf_08_clic_derecho_abre_el_menu_con_los_7_items() {
    todo!("T7: menú: Abrir panel, Pausar automatización, Aplicar reglas ahora, Editar reglas, Abrir carpeta de logs, Iniciar con Windows, Salir");
}

// ------------------------------------------------------------------- RF-13

#[test]
#[ignore = "espera T5"]
fn rf_13_guardar_el_archivo_3_veces_seguidas_produce_una_sola_recarga_tras_500_ms() {
    todo!("T5: watch.rs (ReadDirectoryChangesW) con espera de 500 ms y globo con línea y motivo si hay error");
}

// ------------------------------------------------------------------- RF-15

#[test]
#[ignore = "espera T5"]
fn rf_15_un_atajo_ya_tomado_avisa_y_la_app_sigue() {
    todo!("T5: RegisterHotKey falla → aviso; el resto de atajos y la app siguen funcionando; parser de 'Ctrl+Alt+Up' con error claro");
}

// ------------------------------------------------------------------- RF-16

#[test]
#[ignore = "espera T5"]
fn rf_16_ejecutar_corre_un_bat_sin_ventana_con_timeout_de_30_s_y_salida_al_log() {
    todo!("T5: run.rs con CreateProcessW + CREATE_NO_WINDOW; .bat/.cmd vía cmd; timeout 30 s; stdout/stderr al log");
}

// ------------------------------------------------------------------- RF-20

#[test]
#[ignore = "espera T5"]
fn rf_20_iniciar_con_windows_escribe_la_clave_run_de_hkcu_sin_administrador() {
    todo!("T5: autostart.rs sobre HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run");
}

// ------------------------------------------------------------------- RF-21

#[test]
#[ignore = "espera T5"]
fn rf_21_una_sola_instancia_y_el_segundo_exe_muestra_el_panel_de_la_primera() {
    todo!("T5: single.rs (mutex con nombre + mensaje registrado) y T10 lo conecta al panel");
}

// ------------------------------------------------------------------- RF-22

#[test]
#[ignore = "espera T10"]
fn rf_22_el_log_registra_reglas_aplicadas_errores_ddc_y_eventos_del_sistema() {
    todo!("T10: la app escribe con brillo_core::log las reglas aplicadas, los errores DDC y los eventos del sistema");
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
#[ignore = "espera T7"]
fn rnf_06_el_panel_abre_en_menos_de_150_ms_desde_el_clic() {
    todo!("T7/T11: log con marca de tiempo entre el clic y el panel visible");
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
#[ignore = "espera T7"]
fn rnf_11_el_panel_se_ve_nitido_a_100_125_y_150_por_ciento_de_escala() {
    todo!("T7/T8/T11: manifest PerMonitorV2 + prueba manual a 100/125/150 %");
}

// ------------------------------------------------------------------ RNF-12

#[test]
#[ignore = "espera T7"]
fn rnf_12_el_panel_sigue_el_modo_claro_u_oscuro_de_windows() {
    todo!("T7: lee AppsUseLightTheme del registro y lo aplica al panel");
}

// ------------------------------------------------------------------ RNF-13

#[test]
#[ignore = "espera T8"]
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
#[ignore = "espera T10"]
fn rnf_14_la_config_va_en_appdata_o_junto_al_exe_en_modo_portable() {
    todo!("T10: resolución de ruta: %APPDATA%\\BrilloTray\\config.toml, o config.toml junto al .exe si existe");
}
