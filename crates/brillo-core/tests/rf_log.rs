//! Aceptación T9 — log rotado: RF-22 (la parte verificable sin PC).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;

use brillo_core::log::{Logger, FILE_NAME, MAX_BYTES, MAX_FILES};

fn directorio_temporal(nombre: &str) -> PathBuf {
    let unico = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "brillotray-t9-{nombre}-{}-{unico}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn rf_22_los_limites_por_defecto_son_1_mb_por_archivo_y_3_archivos() {
    assert_eq!(MAX_BYTES, 1024 * 1024);
    assert_eq!(MAX_FILES, 3);
}

#[test]
fn rf_22_el_log_rota_sin_pasar_del_limite_ni_de_3_archivos() {
    let dir = directorio_temporal("rotacion");
    let limite = 1024;
    let logger = Logger::with_limits(&dir, limite, 3).unwrap();
    for i in 0..300 {
        logger
            .info(&format!("regla aplicada n.{i} {}", "x".repeat(40)))
            .unwrap();
    }
    let existe = |n: &str| dir.join(n).exists();
    assert!(existe(FILE_NAME));
    assert!(existe(&format!("{FILE_NAME}.1")));
    assert!(existe(&format!("{FILE_NAME}.2")));
    assert!(!existe(&format!("{FILE_NAME}.3")), "máximo 3 archivos");
    for entrada in fs::read_dir(&dir).unwrap() {
        let tam = entrada.unwrap().metadata().unwrap().len();
        assert!(tam <= limite, "archivo de {tam} bytes pasa de {limite}");
    }
    // Lo más reciente queda en el archivo activo.
    let activo = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    assert!(activo.contains("regla aplicada n.299"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rf_22_cada_linea_lleva_marca_de_tiempo_y_nivel() {
    let dir = directorio_temporal("formato");
    let logger = Logger::new(&dir).unwrap();
    logger.error("DDC falló en SAM-7123-DP1").unwrap();
    let texto = fs::read_to_string(logger.path()).unwrap();
    let linea = texto.lines().next().unwrap();
    // AAAA-MM-DD HH:MM:SS.mmm NIVEL mensaje
    assert!(
        linea.as_bytes()[4] == b'-' && linea.as_bytes()[13] == b':',
        "{linea}"
    );
    assert!(linea.contains("ERROR"));
    assert!(linea.ends_with("DDC falló en SAM-7123-DP1"));
    let _ = fs::remove_dir_all(&dir);
}
