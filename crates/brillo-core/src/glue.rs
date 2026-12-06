//! Pegamento de la integración (T10): leer y validar `config.toml` desde
//! disco y convertir sus errores en el texto del globo (RF-13).

use std::path::Path;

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
