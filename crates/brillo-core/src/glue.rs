//! Pegamento de la integración (T10): leer y validar `config.toml` desde
//! disco y convertir sus errores en el texto del globo (RF-13).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::config::{self, Config, ConfigError};
use crate::paths;

/// Máximo de caracteres que cabe en un globo de la bandeja (`szInfo` = 256 con NUL).
pub const BALLOON_MAX_CHARS: usize = 250;

fn io_error(path: &Path, what: &str, e: std::io::Error) -> Vec<ConfigError> {
    vec![ConfigError {
        linea: 1,
        columna: 1,
        mensaje: format!("{what} {}: {e}", path.display()),
    }]
}

/// Lee y valida `config.toml` (RF-13). No crea nada: sirve para recargar, y
/// un editor que guarda borrando y renombrando no debe provocar que se
/// recree el ejemplo.
///
/// Un error de E/S se devuelve como un único [`ConfigError`] en la línea 1.
pub fn load_config(path: &Path) -> Result<Config, Vec<ConfigError>> {
    let text = std::fs::read_to_string(path).map_err(|e| io_error(path, "no se pudo leer", e))?;
    config::parse(&text)
}

/// Como [`load_config`], pero primero crea la config de ejemplo si falta
/// (primera ejecución, RNF-14).
pub fn load_or_create_config(path: &Path) -> Result<Config, Vec<ConfigError>> {
    paths::ensure_config(path).map_err(|e| io_error(path, "no se pudo crear", e))?;
    load_config(path)
}

/// Nombre del archivo con las reglas que el usuario apagó desde el panel (T13).
/// Nunca se escribe en `config.toml`.
pub const DISABLED_FILE: &str = "reglas-deshabilitadas.json";

/// Ruta de `reglas-deshabilitadas.json`: junto a `config.toml`, es decir en
/// `%APPDATA%\BrilloTray\` (o junto al .exe en modo portable).
pub fn disabled_path(config_path: &Path) -> PathBuf {
    config_path.with_file_name(DISABLED_FILE)
}

/// Lee los nombres de reglas deshabilitadas. Un archivo ausente o corrupto
/// equivale a "ninguna deshabilitada": nunca impide arrancar.
pub fn load_disabled(path: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .map(|v| v.into_iter().collect())
        .unwrap_or_default()
}

/// Guarda los nombres de reglas deshabilitadas como arreglo JSON, creando la
/// carpeta si falta. Con el conjunto vacío borra el archivo.
pub fn save_disabled(path: &Path, names: &BTreeSet<String>) -> std::io::Result<()> {
    if names.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let list: Vec<&String> = names.iter().collect();
    let text = serde_json::to_string_pretty(&list).map_err(std::io::Error::other)?;
    std::fs::write(path, text)
}

/// Quita de `cfg.reglas` las reglas cuyo nombre está en `disabled`. Los
/// perfiles y el resto de la config no cambian.
pub fn exclude_disabled(mut cfg: Config, disabled: &BTreeSet<String>) -> Config {
    if !disabled.is_empty() {
        cfg.reglas.retain(|r| !disabled.contains(&r.name));
    }
    cfg
}

/// Como [`load_config`], pero excluye las reglas del archivo `disabled_file`
/// (T13). Es lo que usa la recarga de la app.
pub fn load_config_filtered(
    path: &Path,
    disabled_file: &Path,
) -> Result<(Config, Config), Vec<ConfigError>> {
    let full = load_config(path)?;
    let filtered = exclude_disabled(full.clone(), &load_disabled(disabled_file));
    Ok((full, filtered))
}

/// Texto del globo para una config con errores: `línea N: motivo` por error,
/// recortado para que quepa en el globo.
pub fn describe_errors(errors: &[ConfigError]) -> String {
    let mut text = String::from("config.toml con errores (se mantiene la anterior). ");
    let lines: Vec<String> = errors
        .iter()
        .map(|e| format!("línea {}: {}", e.linea, e.mensaje))
        .collect();
    text.push_str(&lines.join("; "));
    if text.chars().count() > BALLOON_MAX_CHARS {
        text = text.chars().take(BALLOON_MAX_CHARS - 1).collect();
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(linea: usize, mensaje: &str) -> ConfigError {
        ConfigError {
            linea,
            columna: 1,
            mensaje: mensaje.to_owned(),
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "brillotray-glue-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn disabled_path_queda_junto_a_la_config() {
        let p = disabled_path(Path::new("/x/BrilloTray/config.toml"));
        assert_eq!(p, PathBuf::from("/x/BrilloTray/reglas-deshabilitadas.json"));
    }

    #[test]
    fn deshabilitadas_guardar_y_cargar_ida_y_vuelta() {
        let dir = temp_dir("dis1");
        let path = dir.join("sub").join(DISABLED_FILE);
        assert!(load_disabled(&path).is_empty(), "sin archivo = ninguna");
        let names = set(&["noche", "mañana"]);
        assert!(save_disabled(&path, &names).is_ok());
        assert_eq!(load_disabled(&path), names);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(text.contains("\"noche\"") && text.trim_start().starts_with('['));
        // Vaciar el conjunto borra el archivo; borrar dos veces no falla.
        assert!(save_disabled(&path, &BTreeSet::new()).is_ok());
        assert!(!path.exists());
        assert!(save_disabled(&path, &BTreeSet::new()).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn archivo_corrupto_equivale_a_ninguna_deshabilitada() {
        let dir = temp_dir("dis2");
        let path = dir.join(DISABLED_FILE);
        let _ = std::fs::write(&path, "esto no es json {");
        assert!(load_disabled(&path).is_empty());
        let _ = std::fs::write(&path, "{\"a\": 1}");
        assert!(load_disabled(&path).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exclude_disabled_quita_solo_las_reglas_apagadas() {
        let cfg = config::parse(config::default_config()).unwrap_or_default();
        let total = cfg.reglas.len();
        assert!(total >= 3);
        let filtrada = exclude_disabled(cfg.clone(), &set(&["noche", "no-existe"]));
        assert_eq!(filtrada.reglas.len(), total - 1);
        assert!(filtrada.reglas.iter().all(|r| r.name != "noche"));
        assert_eq!(filtrada.perfiles, cfg.perfiles);
        assert_eq!(exclude_disabled(cfg.clone(), &BTreeSet::new()), cfg);
    }

    #[test]
    fn load_config_filtered_devuelve_completa_y_filtrada_sin_tocar_el_toml() {
        let dir = temp_dir("dis3");
        let path = dir.join("config.toml");
        let dis = disabled_path(&path);
        assert!(load_or_create_config(&path).is_ok());
        let original = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(save_disabled(&dis, &set(&["mañana"])).is_ok());
        let (full, filtered) = load_config_filtered(&path, &dis).unwrap_or_default();
        assert!(full.reglas.iter().any(|r| r.name == "mañana"));
        assert!(filtered.reglas.iter().all(|r| r.name != "mañana"));
        assert_eq!(filtered.reglas.len() + 1, full.reglas.len());
        assert_eq!(std::fs::read_to_string(&path).unwrap_or_default(), original);
        // Una config inválida sigue dando error (la anterior se conserva).
        let _ = std::fs::write(&path, "[[regla]]\nnombre = \"x\"\ncuando = \"25:99\"\n");
        assert!(load_config_filtered(&path, &dis).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn el_globo_lleva_linea_y_motivo() {
        let t = describe_errors(&[err(12, "hora inválida"), err(30, "alias desconocido")]);
        assert!(t.contains("línea 12: hora inválida"));
        assert!(t.contains("línea 30: alias desconocido"));
    }

    #[test]
    fn el_globo_se_recorta() {
        let t = describe_errors(&[err(1, &"x".repeat(1000))]);
        assert_eq!(t.chars().count(), BALLOON_MAX_CHARS);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn load_config_crea_el_ejemplo_y_lo_parsea() {
        let dir = std::env::temp_dir().join(format!("brillotray-glue-{}", std::process::id()));
        let path = dir.join("config.toml");
        assert!(load_config(&path).is_err(), "recargar no crea el archivo");
        assert!(load_or_create_config(&path).is_ok());
        assert!(load_config(&path).is_ok());
        let _ = std::fs::write(&path, "[[regla]]\nnombre = \"x\"\ncuando = \"25:99\"\n");
        let errs = load_config(&path).err().unwrap_or_default();
        assert!(!errs.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
