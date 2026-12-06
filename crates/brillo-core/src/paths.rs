//! Rutas de la config (RNF-14, T10): `%APPDATA%\BrilloTray\config.toml`, o
//! `config.toml` junto al ejecutable si existe (modo portable).

use std::io;
use std::path::{Path, PathBuf};

use crate::config::default_config;

/// Nombre del archivo de configuración.
pub const CONFIG_FILE: &str = "config.toml";

/// Carpeta que cuelga de `%APPDATA%`.
pub const APP_DIR: &str = "BrilloTray";

/// Elige la ruta de la config.
///
/// 1. Si existe `config.toml` junto al ejecutable (`exe_dir`), se usa ese (portable).
/// 2. Si no, `%APPDATA%\BrilloTray\config.toml` (`appdata`).
/// 3. Sin `%APPDATA%`, `config.toml` junto al ejecutable.
///
/// Devuelve `None` solo si no se conoce ninguna de las dos carpetas.
pub fn config_path(exe_dir: Option<&Path>, appdata: Option<&Path>) -> Option<PathBuf> {
    let portable = exe_dir.map(|d| d.join(CONFIG_FILE));
    if let Some(p) = portable.as_ref().filter(|p| p.is_file()) {
        return Some(p.clone());
    }
    match appdata {
        Some(base) => Some(base.join(APP_DIR).join(CONFIG_FILE)),
        None => portable,
    }
}

/// [`config_path`] con la carpeta del ejecutable actual y la variable `APPDATA`.
pub fn default_config_path() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    config_path(exe_dir.as_deref(), appdata.as_deref())
}

/// Crea la config de ejemplo si el archivo aún no existe (primera ejecución).
///
/// Devuelve `true` si la creó.
pub fn ensure_config(path: &Path) -> io::Result<bool> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, default_config())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(nombre: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "brillotray-paths-{nombre}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn sin_archivo_junto_al_exe_se_usa_appdata() {
        let exe = temp("exe1");
        let appdata = temp("ad1");
        let p = config_path(Some(&exe), Some(&appdata));
        assert_eq!(p, Some(appdata.join("BrilloTray").join("config.toml")));
    }

    #[test]
    fn con_archivo_junto_al_exe_es_modo_portable() {
        let exe = temp("exe2");
        let appdata = temp("ad2");
        let _ = std::fs::write(exe.join("config.toml"), "");
        let p = config_path(Some(&exe), Some(&appdata));
        assert_eq!(p, Some(exe.join("config.toml")));
    }

    #[test]
    fn sin_appdata_cae_junto_al_exe() {
        let exe = temp("exe3");
        assert_eq!(config_path(Some(&exe), None), Some(exe.join("config.toml")));
        assert_eq!(config_path(None, None), None);
    }

    #[test]
    fn ensure_config_crea_el_ejemplo_una_sola_vez() {
        let base = temp("ens");
        let path = base.join("sub").join("config.toml");
        assert!(matches!(ensure_config(&path), Ok(true)));
        assert!(matches!(ensure_config(&path), Ok(false)));
        let texto = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(texto, default_config());
        assert!(crate::config::parse(&texto).is_ok());
    }
}
