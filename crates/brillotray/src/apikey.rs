//! Clave de la API (T21): búsqueda de `MBRIGHTNESS_API_KEY` y comparación.
//!
//! Módulo compartido por la API REST ([`crate::api`]) y por cualquier cliente
//! que deba mandar la clave. Orden de búsqueda (gana la primera coincidencia no
//! vacía):
//!
//! 1. variable de entorno `MBRIGHTNESS_API_KEY`;
//! 2. archivo indicado por `MBRIGHTNESS_ENV` (si está definida);
//! 3. `.env` junto al ejecutable;
//! 4. `%APPDATA%\BrilloTray\.env`.
//!
//! Formato del archivo: `CLAVE=valor` por línea, `#` comenta, comillas simples
//! o dobles opcionales y espacios alrededor de `=` ignorados.

use std::path::{Path, PathBuf};

/// Nombre de la variable (y de la clave dentro del `.env`).
pub const KEY_VAR: &str = "MBRIGHTNESS_API_KEY";
/// Variable opcional con la ruta explícita de un archivo `.env`.
pub const ENV_FILE_VAR: &str = "MBRIGHTNESS_ENV";

/// Extrae `name` del contenido de un `.env`; la última aparición gana.
/// Devuelve `None` si no está o su valor queda vacío.
pub fn parse_env(content: &str, name: &str) -> Option<String> {
    let mut found = None;
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == name {
            found = Some(unquote(value.trim()).to_string());
        }
    }
    found.filter(|v| !v.is_empty())
}

/// Quita un par de comillas (`"` o `'`) que rodee el valor.
fn unquote(value: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(inner) = value.strip_prefix(q).and_then(|rest| rest.strip_suffix(q)) {
            return inner;
        }
    }
    value
}

/// Busca la clave con fuentes inyectadas (pruebas): `getenv` lee variables y
/// `read` devuelve el contenido de un archivo si existe.
pub fn resolve_with(
    getenv: &dyn Fn(&str) -> Option<String>,
    read: &dyn Fn(&Path) -> Option<String>,
    exe_dir: Option<&Path>,
    appdata: Option<&Path>,
) -> Option<String> {
    if let Some(v) = getenv(KEY_VAR).map(|v| v.trim().to_string()) {
        if !v.is_empty() {
            return Some(v);
        }
    }
    let mut files: Vec<PathBuf> = Vec::new();
    if let Some(explicit) = getenv(ENV_FILE_VAR).filter(|p| !p.trim().is_empty()) {
        files.push(PathBuf::from(explicit.trim()));
    }
    if let Some(dir) = exe_dir {
        files.push(dir.join(".env"));
    }
    if let Some(dir) = appdata {
        files.push(dir.join("BrilloTray").join(".env"));
    }
    files
        .iter()
        .filter_map(|p| read(p))
        .find_map(|content| parse_env(&content, KEY_VAR))
}

/// Busca la clave en el entorno real del proceso.
pub fn find_api_key() -> Option<String> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    resolve_with(
        &|name| std::env::var(name).ok(),
        &|path| std::fs::read_to_string(path).ok(),
        exe_dir.as_deref(),
        appdata.as_deref(),
    )
}

/// Compara la clave esperada con la recibida: longitud primero y luego bytes
/// acumulando diferencias sin cortar al primer fallo. Sin `subtle` disponible
/// esto basta: la API solo escucha en `127.0.0.1` (un atacante remoto no puede
/// medir tiempos) y la clave nunca está vacía.
pub fn keys_match(expected: &str, given: &str) -> bool {
    let (a, b) = (expected.as_bytes(), given.as_bytes());
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn parsea_comentarios_comillas_y_espacios() {
        let env = "# comentario\n\n  OTRA = x\nMBRIGHTNESS_API_KEY = \"abc 123\"  \n";
        assert_eq!(parse_env(env, KEY_VAR).as_deref(), Some("abc 123"));
        assert_eq!(
            parse_env("MBRIGHTNESS_API_KEY='k'", KEY_VAR).as_deref(),
            Some("k")
        );
        assert_eq!(
            parse_env("MBRIGHTNESS_API_KEY=plano", KEY_VAR).as_deref(),
            Some("plano")
        );
        assert_eq!(
            parse_env("MBRIGHTNESS_API_KEY=a=b", KEY_VAR).as_deref(),
            Some("a=b")
        );
        // Comentada, vacía, ausente o con otro nombre: sin clave.
        assert_eq!(parse_env("# MBRIGHTNESS_API_KEY=x", KEY_VAR), None);
        assert_eq!(parse_env("MBRIGHTNESS_API_KEY=", KEY_VAR), None);
        assert_eq!(parse_env("MBRIGHTNESS_API_KEY=\"\"", KEY_VAR), None);
        assert_eq!(parse_env("XMBRIGHTNESS_API_KEY=x", KEY_VAR), None);
        assert_eq!(parse_env("sin igual", KEY_VAR), None);
        // CRLF de Windows.
        assert_eq!(
            parse_env("MBRIGHTNESS_API_KEY=w\r\n", KEY_VAR).as_deref(),
            Some("w")
        );
    }

    fn resolve(
        vars: &[(&str, &str)],
        files: &[(&str, &str)],
        exe: Option<&str>,
        appdata: Option<&str>,
    ) -> Option<String> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        let files: HashMap<PathBuf, String> = files
            .iter()
            .map(|(k, v)| (PathBuf::from(k), (*v).into()))
            .collect();
        resolve_with(
            &|n| vars.get(n).cloned(),
            &|p| files.get(p).cloned(),
            exe.map(Path::new),
            appdata.map(Path::new),
        )
    }

    #[test]
    fn orden_de_busqueda_variable_exe_appdata() {
        let exe_env = ("/app/.env", "MBRIGHTNESS_API_KEY=del-exe");
        let ad_env = ("/ad/BrilloTray/.env", "MBRIGHTNESS_API_KEY=de-appdata");
        // 1. La variable de entorno gana a todo.
        assert_eq!(
            resolve(
                &[(KEY_VAR, "de-var")],
                &[exe_env, ad_env],
                Some("/app"),
                Some("/ad")
            )
            .as_deref(),
            Some("de-var")
        );
        // 2. Sin variable, gana el `.env` junto al exe.
        assert_eq!(
            resolve(&[], &[exe_env, ad_env], Some("/app"), Some("/ad")).as_deref(),
            Some("del-exe")
        );
        // 3. Sin los anteriores, el de %APPDATA%.
        assert_eq!(
            resolve(&[], &[ad_env], Some("/app"), Some("/ad")).as_deref(),
            Some("de-appdata")
        );
        // Un `.env` del exe sin la clave deja pasar al siguiente.
        assert_eq!(
            resolve(
                &[],
                &[("/app/.env", "# nada"), ad_env],
                Some("/app"),
                Some("/ad")
            )
            .as_deref(),
            Some("de-appdata")
        );
        // Variable vacía = no definida.
        assert_eq!(
            resolve(&[(KEY_VAR, "  ")], &[exe_env], Some("/app"), None).as_deref(),
            Some("del-exe")
        );
        // MBRIGHTNESS_ENV apunta a un archivo explícito, antes que el del exe.
        assert_eq!(
            resolve(
                &[(ENV_FILE_VAR, "/otro/.env")],
                &[("/otro/.env", "MBRIGHTNESS_API_KEY=explicito"), exe_env],
                Some("/app"),
                None
            )
            .as_deref(),
            Some("explicito")
        );
        // Nada en ningún sitio.
        assert_eq!(resolve(&[], &[], Some("/app"), Some("/ad")), None);
    }

    #[test]
    fn comparacion_de_claves() {
        assert!(keys_match("secreta", "secreta"));
        assert!(!keys_match("secreta", "secretb"));
        assert!(!keys_match("secreta", "secret"));
        assert!(!keys_match("secreta", ""));
        assert!(!keys_match("", ""));
    }
}
