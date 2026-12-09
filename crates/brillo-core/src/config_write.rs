//! Escritura de reglas nuevas en `config.toml` (T15).
//!
//! Lógica pura y testeable en Linux. Convierte el formulario "Nueva regla"
//! (un intervalo de horario) en 1 o 2 bloques `[[regla]]`, los **agrega al
//! final** del texto del usuario sin reformatear nada de lo anterior y valida
//! el resultado con el parser de [`crate::config`].
//!
//! * [`agregar_regla`]: inserta un bloque ya escrito; si el resultado no
//!   parsea devuelve el error con su línea y el texto original no se toca.
//! * [`agregar_intervalo`]: formulario → bloques → [`agregar_regla`].
//! * [`guardar_intervalo`]: lo anterior sobre un archivo, con respaldo
//!   `config.toml.bak` y reversión si lo escrito no vuelve a parsear.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use chrono::NaiveTime;

use crate::config::{formatear_color, parse, Config, ConfigError, Tema};

/// Datos crudos del formulario "Nueva regla" (los textos tal como se escriben).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormularioRegla<'a> {
    /// Nombre de la regla (obligatorio, único).
    pub nombre: &'a str,
    /// Inicio del intervalo, `HH:MM`.
    pub desde: &'a str,
    /// Fin del intervalo, `HH:MM`.
    pub hasta: &'a str,
    /// Brillo dentro del intervalo, 0–100.
    pub brillo: &'a str,
    /// Brillo fuera del intervalo, 0–100; vacío = solo la regla de inicio.
    pub fuera: &'a str,
    /// `todos` | `lun-vie` | `sab-dom` | `lun,mie,vie`; vacío = `todos`.
    pub dias: &'a str,
}

/// Une los errores del parser en un solo texto con sus números de línea.
fn describir(errores: &[ConfigError]) -> String {
    errores
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// Parsea `HH:MM` (también `H:MM`) y devuelve la hora normalizada `HH:MM`.
fn hora(texto: &str, campo: &str) -> Result<String, String> {
    let t = texto.trim();
    let mal =
        || format!("'{campo}' debe ser una hora HH:MM entre 00:00 y 23:59 (se escribió '{t}')");
    let (h, m) = t.split_once(':').ok_or_else(mal)?;
    let digitos = |s: &str, max: usize| {
        !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit())
    };
    if !digitos(h, 2) || !digitos(m, 2) || m.len() != 2 {
        return Err(mal());
    }
    let (h, m): (u32, u32) = (h.parse().map_err(|_| mal())?, m.parse().map_err(|_| mal())?);
    NaiveTime::from_hms_opt(h, m, 0).ok_or_else(mal)?;
    Ok(format!("{h:02}:{m:02}"))
}

/// Parsea un brillo 0–100 (acepta un `%` final).
fn porcentaje(texto: &str, campo: &str) -> Result<u8, String> {
    let t = texto.trim().trim_end_matches('%').trim();
    match t.parse::<u8>() {
        Ok(v) if v <= 100 => Ok(v),
        _ => Err(format!(
            "'{campo}' debe ser un número entre 0 y 100 (se escribió '{}')",
            texto.trim()
        )),
    }
}

/// Texto TOML entre comillas dobles, con escapes.
fn cadena_toml(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Un bloque `[[regla]]` de estado a la hora `cuando`.
fn bloque(nombre: &str, cuando: &str, dias: &str, brillo: u8) -> String {
    let mut b = format!(
        "[[regla]]\nnombre = {}\ncuando = \"{cuando}\"\n",
        cadena_toml(nombre)
    );
    if dias != "todos" {
        let _ = writeln!(b, "dias = {}", cadena_toml(dias));
    }
    let _ = writeln!(b, "brillo = {{ todos = {brillo} }}");
    b
}

/// Genera los bloques `[[regla]]` del formulario (1 o 2) como texto TOML.
///
/// Con brillo exterior son dos reglas: `nombre` en `desde` y
/// `"nombre (fuera)"` en `hasta`. Valida nombre, horas y porcentajes; los días
/// los valida el parser al agregar el bloque.
pub fn generar_bloques(f: &FormularioRegla<'_>) -> Result<Vec<(String, String)>, String> {
    let nombre = f.nombre.trim();
    if nombre.is_empty() {
        return Err("el nombre es obligatorio".to_owned());
    }
    if nombre.chars().any(char::is_control) {
        return Err("el nombre no puede tener saltos de línea ni caracteres de control".to_owned());
    }
    let desde = hora(f.desde, "desde")?;
    let hasta = hora(f.hasta, "hasta")?;
    if desde == hasta {
        return Err("'desde' y 'hasta' no pueden ser la misma hora".to_owned());
    }
    let dentro = porcentaje(f.brillo, "brillo")?;
    let dias = match f.dias.trim() {
        "" => "todos".to_owned(),
        d => d.to_lowercase(),
    };
    if dias.chars().any(char::is_control) {
        return Err("los días no pueden tener caracteres de control".to_owned());
    }
    let mut out = vec![(nombre.to_owned(), bloque(nombre, &desde, &dias, dentro))];
    if !f.fuera.trim().is_empty() {
        let fuera = porcentaje(f.fuera, "brillo fuera")?;
        let n2 = format!("{nombre} (fuera)");
        let b2 = bloque(&n2, &hasta, &dias, fuera);
        out.push((n2, b2));
    }
    Ok(out)
}

/// Inserta `bloque` (uno o más `[[regla]]`) al final de `toml_actual` sin tocar
/// el resto del texto y devuelve el texto nuevo.
///
/// Si el resultado no parsea con [`parse`], devuelve el error con su número de
/// línea; `toml_actual` nunca se modifica (es solo lectura).
pub fn agregar_regla(toml_actual: &str, bloque: &str) -> Result<String, String> {
    let crlf = toml_actual.contains("\r\n");
    let mut nuevo = String::with_capacity(toml_actual.len() + bloque.len() + 4);
    nuevo.push_str(toml_actual);
    let eol = if crlf { "\r\n" } else { "\n" };
    if !nuevo.is_empty() {
        if !nuevo.ends_with('\n') {
            nuevo.push_str(eol);
        }
        nuevo.push_str(eol);
    }
    let bloque = bloque.trim_end_matches(['\r', '\n']);
    if crlf {
        nuevo.push_str(&bloque.replace("\r\n", "\n").replace('\n', "\r\n"));
    } else {
        nuevo.push_str(bloque);
    }
    nuevo.push_str(eol);
    match parse(&nuevo) {
        Ok(_) => Ok(nuevo),
        Err(e) => Err(describir(&e)),
    }
}

/// Formulario → texto nuevo de `config.toml`. Rechaza nombres que ya existen.
pub fn agregar_intervalo(toml_actual: &str, f: &FormularioRegla<'_>) -> Result<String, String> {
    let existentes = parse(toml_actual)
        .map_err(|e| format!("config.toml actual no es válida: {}", describir(&e)))?;
    let bloques = generar_bloques(f)?;
    for (nombre, _) in &bloques {
        if existentes.reglas.iter().any(|r| &r.name == nombre) {
            return Err(format!("ya existe una regla llamada '{nombre}'"));
        }
    }
    let texto: String = bloques
        .iter()
        .map(|(_, b)| b.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    agregar_regla(toml_actual, &texto)
}

/// Ruta del respaldo: `config.toml` → `config.toml.bak`.
pub fn ruta_respaldo(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".bak");
    PathBuf::from(s)
}

/// Quita de `toml_actual` el bloque `[[regla]]` llamado `nombre` y devuelve el
/// texto nuevo.
///
/// El bloque va desde su línea `[[regla]]` hasta la última línea de contenido
/// antes del siguiente encabezado `[...]` (o EOF); los comentarios y líneas en
/// blanco que lo separan del siguiente bloque se conservan. El resto del texto
/// no se reformatea. Si `nombre` no existe, o el resultado no parsea, devuelve
/// error; `toml_actual` nunca se modifica.
pub fn eliminar_regla(toml_actual: &str, nombre: &str) -> Result<String, String> {
    let actual = parse(toml_actual)
        .map_err(|e| format!("config.toml actual no es válida: {}", describir(&e)))?;
    let lineas: Vec<&str> = toml_actual.split_inclusive('\n').collect();
    let es_encabezado = |l: &str| l.trim_start().starts_with('[');
    let es_regla = |l: &str| l.trim_start().starts_with("[[regla]]");
    if lineas.iter().filter(|l| es_regla(l)).count() != actual.reglas.len() {
        return Err("no se pudo ubicar cada bloque [[regla]] en config.toml".to_owned());
    }
    // El k-ésimo `[[regla]]` del texto es `actual.reglas[k]`.
    let mut k = 0;
    let mut i = 0;
    while i < lineas.len() {
        if !es_regla(lineas[i]) {
            i += 1;
            continue;
        }
        // Fin del bloque: siguiente encabezado o EOF.
        let mut fin = i + 1;
        while fin < lineas.len() && !es_encabezado(lineas[fin]) {
            fin += 1;
        }
        // Los comentarios/blancos finales pertenecen a lo que sigue.
        let mut ultimo = fin;
        while ultimo > i + 1 {
            let t = lineas[ultimo - 1].trim();
            if t.is_empty() || t.starts_with('#') {
                ultimo -= 1;
            } else {
                break;
            }
        }
        if actual.reglas.get(k).is_some_and(|r| r.name == nombre) {
            let mut nuevo = String::with_capacity(toml_actual.len());
            for l in lineas[..i].iter().chain(lineas[ultimo..].iter()) {
                nuevo.push_str(l);
            }
            return match parse(&nuevo) {
                Ok(_) => Ok(nuevo),
                Err(e) => Err(describir(&e)),
            };
        }
        k += 1;
        i = fin;
    }
    Err(format!("no existe una regla llamada '{nombre}'"))
}

/// Escribe `nuevo` en `path` con respaldo del `original` en `config.toml.bak`.
///
/// Si lo escrito no vuelve a parsear, restaura el original. Devuelve la config
/// ya validada.
fn escribir_con_respaldo(path: &Path, original: &str, nuevo: &str) -> Result<Config, String> {
    let bak = ruta_respaldo(path);
    std::fs::write(&bak, original)
        .map_err(|e| format!("no se pudo crear el respaldo {}: {e}", bak.display()))?;
    let restaurar = |motivo: String| -> String {
        match std::fs::write(path, original) {
            Ok(()) => format!("{motivo} (se restauró config.toml)"),
            Err(e) => format!("{motivo}; además falló restaurar config.toml: {e}"),
        }
    };
    if let Err(e) = std::fs::write(path, nuevo) {
        return Err(restaurar(format!(
            "no se pudo escribir {}: {e}",
            path.display()
        )));
    }
    let leido = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => return Err(restaurar(format!("no se pudo releer config.toml: {e}"))),
    };
    match parse(&leido) {
        Ok(cfg) => Ok(cfg),
        Err(e) => Err(restaurar(describir(&e))),
    }
}

/// Agrega el intervalo del formulario al archivo `path`.
///
/// Orden: leer → validar (si falla, el archivo no se toca) → guardar
/// `config.toml.bak` → escribir → releer y parsear; si lo escrito no parsea,
/// se restaura el respaldo. Devuelve la config ya validada.
pub fn guardar_intervalo(path: &Path, f: &FormularioRegla<'_>) -> Result<Config, String> {
    let original = std::fs::read_to_string(path)
        .map_err(|e| format!("no se pudo leer {}: {e}", path.display()))?;
    let nuevo = agregar_intervalo(&original, f)?;
    escribir_con_respaldo(path, &original, &nuevo)
}

/// Elimina la regla `nombre` del archivo `path` (misma mecánica que
/// [`guardar_intervalo`]: respaldo `.bak`, validación y reversión).
pub fn borrar_regla(path: &Path, nombre: &str) -> Result<Config, String> {
    let original = std::fs::read_to_string(path)
        .map_err(|e| format!("no se pudo leer {}: {e}", path.display()))?;
    let nuevo = eliminar_regla(&original, nombre)?;
    escribir_con_respaldo(path, &original, &nuevo)
}

/// Bloque `[tema]` con solo los colores definidos (vacío si no hay ninguno).
fn bloque_tema(tema: &Tema, eol: &str) -> String {
    if tema.es_vacio() {
        return String::new();
    }
    let mut b = String::from("[tema]");
    b.push_str(eol);
    for (clave, valor) in Tema::CLAVES.iter().zip(tema.valores()) {
        if let Some(c) = valor {
            let _ = write!(b, "{clave} = \"{}\"{eol}", formatear_color(c));
        }
    }
    b
}

/// Reescribe **solo** el bloque `[tema]` de `toml_actual` (T20) y devuelve el
/// texto nuevo; el resto no se reformatea.
///
/// * Con colores: reemplaza el bloque existente en su sitio o lo agrega al
///   final.
/// * Sin colores (`Tema::default()`): quita el bloque, así la app vuelve a los
///   colores de siempre.
///
/// Si el resultado no parsea o no reproduce `tema`, devuelve error y
/// `toml_actual` no se modifica.
pub fn reemplazar_tema(toml_actual: &str, tema: &Tema) -> Result<String, String> {
    parse(toml_actual)
        .map_err(|e| format!("config.toml actual no es válida: {}", describir(&e)))?;
    let eol = if toml_actual.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let lineas: Vec<&str> = toml_actual.split_inclusive('\n').collect();
    let es_encabezado = |l: &str| l.trim_start().starts_with('[');
    let es_tema = |l: &str| {
        let t = l.trim();
        t == "[tema]"
            || (t.starts_with("[tema]") && t["[tema]".len()..].trim_start().starts_with('#'))
    };
    let bloque = bloque_tema(tema, eol);
    let nuevo = match lineas.iter().position(|l| es_tema(l)) {
        Some(i) => {
            let mut fin = i + 1;
            while fin < lineas.len() && !es_encabezado(lineas[fin]) {
                fin += 1;
            }
            // Los comentarios/blancos finales pertenecen a lo que sigue.
            let mut ultimo = fin;
            while ultimo > i + 1 {
                let t = lineas[ultimo - 1].trim();
                if t.is_empty() || t.starts_with('#') {
                    ultimo -= 1;
                } else {
                    break;
                }
            }
            // Al quitar el bloque se va también la línea en blanco que lo separaba.
            let desde = if bloque.is_empty() && i > 0 && lineas[i - 1].trim().is_empty() {
                i - 1
            } else {
                i
            };
            let mut n = String::with_capacity(toml_actual.len() + bloque.len());
            lineas[..desde].iter().for_each(|l| n.push_str(l));
            n.push_str(&bloque);
            lineas[ultimo..].iter().for_each(|l| n.push_str(l));
            n
        }
        None if bloque.is_empty() => toml_actual.to_owned(),
        None => {
            let mut n = String::from(toml_actual);
            if !n.is_empty() {
                if !n.ends_with('\n') {
                    n.push_str(eol);
                }
                n.push_str(eol);
            }
            n.push_str(&bloque);
            n
        }
    };
    match parse(&nuevo) {
        Ok(c) if c.tema == *tema => Ok(nuevo),
        Ok(_) => Err("no se pudo ubicar el bloque [tema] en config.toml".to_owned()),
        Err(e) => Err(describir(&e)),
    }
}

/// Guarda `tema` en el archivo `path` (misma mecánica que
/// [`guardar_intervalo`]: respaldo `.bak`, validación y reversión).
pub fn guardar_tema(path: &Path, tema: &Tema) -> Result<Config, String> {
    let original = std::fs::read_to_string(path)
        .map_err(|e| format!("no se pudo leer {}: {e}", path.display()))?;
    let nuevo = reemplazar_tema(&original, tema)?;
    if nuevo == original {
        return parse(&original).map_err(|e| describir(&e));
    }
    escribir_con_respaldo(path, &original, &nuevo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    const BASE: &str = "[general]\nfade_ms = 500\n\n# mis cosas\n[[regla]]\nnombre = \"dia\"\ncuando = \"08:00\"\nbrillo = { todos = 90 }\n";

    fn form<'a>(nombre: &'a str, desde: &'a str, hasta: &'a str) -> FormularioRegla<'a> {
        FormularioRegla {
            nombre,
            desde,
            hasta,
            brillo: "30",
            fuera: "",
            dias: "",
        }
    }

    fn temp_dir() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "brillo-cw-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn un_intervalo_sin_brillo_exterior_genera_dos_reglas_en_total() {
        let nuevo = agregar_intervalo(BASE, &form("noche", "22:00", "06:00")).unwrap();
        let cfg = parse(&nuevo).unwrap();
        assert_eq!(cfg.reglas.len(), 2);
        assert_eq!(cfg.reglas[1].name, "noche");
        assert!(nuevo.starts_with(BASE), "el texto previo no cambia");
    }

    #[test]
    fn dos_intervalos_con_brillo_exterior_dan_cuatro_reglas() {
        let mut f1 = form("tarde", "18:00", "21:00");
        f1.fuera = "70";
        let t1 = agregar_intervalo("", &f1).unwrap();
        let mut f2 = form("noche", "22:00", "23:30");
        f2.fuera = "10";
        f2.dias = "lun-vie";
        let t2 = agregar_intervalo(&t1, &f2).unwrap();
        let cfg = parse(&t2).unwrap();
        assert_eq!(cfg.reglas.len(), 4);
        let nombres: Vec<_> = cfg.reglas.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            nombres,
            ["tarde", "tarde (fuera)", "noche", "noche (fuera)"]
        );
        assert!(t2.starts_with(&t1));
    }

    #[test]
    fn sobre_la_config_de_ejemplo_suma_las_reglas_al_final() {
        let base = crate::config::default_config();
        let antes = parse(base).unwrap().reglas.len();
        let mut f = form("cine", "20:00", "23:00");
        f.fuera = "60";
        f.dias = "sab-dom";
        let nuevo = agregar_intervalo(base, &f).unwrap();
        assert_eq!(parse(&nuevo).unwrap().reglas.len(), antes + 2);
        assert!(nuevo.starts_with(base));
    }

    #[test]
    fn nombre_duplicado_es_error_y_no_modifica_el_texto() {
        let copia = BASE.to_owned();
        let e = agregar_intervalo(&copia, &form("dia", "22:00", "06:00")).unwrap_err();
        assert!(e.contains("ya existe"), "{e}");
        assert_eq!(copia, BASE);
        // También el nombre derivado "(fuera)".
        let mut f = form("x", "10:00", "11:00");
        f.fuera = "50";
        let t = agregar_intervalo(BASE, &f).unwrap();
        let e = agregar_intervalo(&t, &f).unwrap_err();
        assert!(e.contains("ya existe"), "{e}");
    }

    #[test]
    fn horas_y_porcentajes_invalidos_son_error() {
        for (d, h) in [
            ("25:00", "06:00"),
            ("22:60", "06:00"),
            ("22", "06:00"),
            ("22:00", "ab:cd"),
            ("22:00", ""),
            ("22:00", "22:00"),
            ("22:5", "06:00"),
            ("-1:00", "06:00"),
        ] {
            let r = agregar_intervalo(BASE, &form("n", d, h));
            assert!(r.is_err(), "{d}-{h} debía fallar");
        }
        let mut f = form("n", "22:00", "06:00");
        f.brillo = "101";
        assert!(agregar_intervalo(BASE, &f).is_err());
        f.brillo = "abc";
        assert!(agregar_intervalo(BASE, &f).is_err());
        f.brillo = "50";
        f.fuera = "-3";
        assert!(agregar_intervalo(BASE, &f).is_err());
        assert!(agregar_intervalo(BASE, &form("  ", "22:00", "06:00")).is_err());
    }

    #[test]
    fn dias_invalidos_devuelven_error_con_numero_de_linea() {
        let mut f = form("n", "22:00", "06:00");
        f.dias = "funes";
        let e = agregar_intervalo(BASE, &f).unwrap_err();
        assert!(e.contains("línea"), "{e}");
    }

    #[test]
    fn nombre_con_comillas_se_escapa_y_parsea() {
        let nuevo =
            agregar_intervalo(BASE, &form("la \"buena\" \\ noche", "22:00", "06:00")).unwrap();
        let cfg = parse(&nuevo).unwrap();
        assert_eq!(cfg.reglas[1].name, "la \"buena\" \\ noche");
    }

    #[test]
    fn respeta_fin_de_linea_crlf_y_falta_de_salto_final() {
        let crlf = BASE.replace('\n', "\r\n");
        let nuevo = agregar_intervalo(&crlf, &form("n", "22:00", "06:00")).unwrap();
        assert!(!nuevo.replace("\r\n", "").contains('\n'), "solo CRLF");
        let sin_salto = BASE.trim_end();
        let nuevo = agregar_intervalo(sin_salto, &form("n", "22:00", "06:00")).unwrap();
        assert_eq!(parse(&nuevo).unwrap().reglas.len(), 2);
    }

    #[test]
    fn agregar_regla_con_bloque_roto_da_error_y_no_toca_el_original() {
        let e = agregar_regla(BASE, "[[regla]]\nnombre = \"x\"\ncuando = \"99:99\"\n").unwrap_err();
        assert!(e.contains("línea"), "{e}");
    }

    #[test]
    fn guardar_escribe_respaldo_y_devuelve_la_config() {
        let dir = temp_dir();
        let path = dir.join("config.toml");
        std::fs::write(&path, BASE).unwrap();
        let cfg = guardar_intervalo(&path, &form("noche", "22:00", "06:00")).unwrap();
        assert_eq!(cfg.reglas.len(), 2);
        assert_eq!(std::fs::read_to_string(ruta_respaldo(&path)).unwrap(), BASE);
        assert!(std::fs::read_to_string(&path).unwrap().starts_with(BASE));
    }

    #[test]
    fn guardar_con_error_deja_el_archivo_intacto() {
        let dir = temp_dir();
        let path = dir.join("config.toml");
        std::fs::write(&path, BASE).unwrap();
        for f in [
            form("dia", "22:00", "06:00"),
            form("n", "25:00", "06:00"),
            form("", "22:00", "06:00"),
        ] {
            assert!(guardar_intervalo(&path, &f).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), BASE);
        }
        assert!(
            !ruta_respaldo(&path).exists(),
            "sin escribir no hay respaldo"
        );
    }

    #[test]
    fn guardar_sin_archivo_es_error() {
        let dir = temp_dir();
        let e = guardar_intervalo(&dir.join("no-existe.toml"), &form("n", "22:00", "06:00"));
        assert!(e.is_err());
    }

    #[test]
    fn config_actual_invalida_no_se_toca() {
        let roto = "[general\nfade_ms = 1\n";
        assert!(agregar_intervalo(roto, &form("n", "22:00", "06:00")).is_err());
    }

    const TRES: &str = "[general]\nfade_ms = 500\n\n[[regla]]\nnombre = \"a\"\ncuando = \"08:00\"\nbrillo = { todos = 90 }\n\n# la b\n[[regla]]\nnombre = \"b\"\ncuando = \"12:00\"\nbrillo = { todos = 50 }\n\n[[regla]]\nnombre = \"c\"\ncuando = \"22:00\"\nbrillo = { todos = 10 }\n";

    fn nombres(t: &str) -> Vec<String> {
        parse(t)
            .unwrap()
            .reglas
            .into_iter()
            .map(|r| r.name)
            .collect()
    }

    #[test]
    fn eliminar_quita_solo_la_regla_indicada() {
        let nuevo = eliminar_regla(TRES, "b").unwrap();
        assert_eq!(nombres(&nuevo), ["a", "c"]);
        assert!(nuevo.starts_with("[general]\nfade_ms = 500\n"));
        assert!(nuevo.contains("# la b\n"), "el comentario se conserva");
        assert!(!nuevo.contains("12:00"));
    }

    #[test]
    fn eliminar_respeta_las_demas_reglas_sin_reformatear() {
        let nuevo = eliminar_regla(TRES, "a").unwrap();
        assert_eq!(nombres(&nuevo), ["b", "c"]);
        assert!(nuevo.contains("nombre = \"c\"\ncuando = \"22:00\"\nbrillo = { todos = 10 }\n"));
    }

    #[test]
    fn eliminar_el_bloque_al_final_del_archivo() {
        let nuevo = eliminar_regla(TRES, "c").unwrap();
        assert_eq!(nombres(&nuevo), ["a", "b"]);
        assert!(!nuevo.contains("22:00"));
        let nuevo = eliminar_regla(TRES.trim_end(), "c").unwrap();
        assert_eq!(nombres(&nuevo), ["a", "b"]);
    }

    #[test]
    fn eliminar_funciona_con_crlf() {
        let crlf = TRES.replace('\n', "\r\n");
        let nuevo = eliminar_regla(&crlf, "b").unwrap();
        assert_eq!(nombres(&nuevo), ["a", "c"]);
    }

    #[test]
    fn eliminar_la_unica_regla_deja_config_valida() {
        let nuevo = eliminar_regla(BASE, "dia").unwrap();
        assert!(parse(&nuevo).unwrap().reglas.is_empty());
    }

    #[test]
    fn eliminar_nombre_inexistente_es_error() {
        let e = eliminar_regla(TRES, "zzz").unwrap_err();
        assert!(e.contains("no existe"), "{e}");
    }

    #[test]
    fn eliminar_con_config_invalida_es_error() {
        assert!(eliminar_regla("[general\nfade_ms = 1\n", "a").is_err());
    }

    #[test]
    fn eliminar_en_la_config_de_ejemplo_cualquier_regla() {
        let base = crate::config::default_config();
        let antes = nombres(base);
        assert!(!antes.is_empty());
        for n in &antes {
            let nuevo = eliminar_regla(base, n).unwrap();
            assert_eq!(nombres(&nuevo).len(), antes.len() - 1, "{n}");
        }
    }

    #[test]
    fn borrar_regla_escribe_respaldo_y_devuelve_config() {
        let dir = temp_dir();
        let path = dir.join("config.toml");
        std::fs::write(&path, TRES).unwrap();
        let cfg = borrar_regla(&path, "b").unwrap();
        assert_eq!(cfg.reglas.len(), 2);
        assert_eq!(std::fs::read_to_string(ruta_respaldo(&path)).unwrap(), TRES);
        let texto = std::fs::read_to_string(&path).unwrap();
        assert_eq!(nombres(&texto), ["a", "c"]);
    }

    #[test]
    fn borrar_regla_con_error_deja_el_archivo_intacto() {
        let dir = temp_dir();
        let path = dir.join("config.toml");
        std::fs::write(&path, TRES).unwrap();
        assert!(borrar_regla(&path, "nada").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), TRES);
        assert!(!ruta_respaldo(&path).exists());
        let roto = "[general\nfade_ms = 1\n";
        std::fs::write(&path, roto).unwrap();
        assert!(borrar_regla(&path, "a").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), roto);
    }

    fn tema_oscuro() -> Tema {
        Tema {
            fondo: Some([0x0F, 0x11, 0x15]),
            texto: Some([0xE5, 0xE7, 0xEB]),
            ..Tema::default()
        }
    }

    #[test]
    fn tema_se_agrega_al_final_sin_tocar_lo_anterior() {
        let n = reemplazar_tema(BASE, &tema_oscuro()).unwrap();
        assert!(n.starts_with(BASE), "{n}");
        assert!(n.ends_with("[tema]\nfondo = \"#0F1115\"\ntexto = \"#E5E7EB\"\n"));
        assert_eq!(parse(&n).unwrap().tema, tema_oscuro());
    }

    #[test]
    fn tema_se_reemplaza_en_su_sitio() {
        let base = format!("[tema]\nfondo = \"#111111\"\nborde = \"#222222\"\n\n# regla\n{BASE}");
        let n = reemplazar_tema(&base, &tema_oscuro()).unwrap();
        assert_eq!(
            n,
            format!("[tema]\nfondo = \"#0F1115\"\ntexto = \"#E5E7EB\"\n\n# regla\n{BASE}")
        );
        assert_eq!(parse(&n).unwrap().tema, tema_oscuro());
    }

    #[test]
    fn tema_vacio_quita_el_bloque() {
        let base = format!("{BASE}\n[tema] # mío\nfondo = \"#111111\"\n");
        let n = reemplazar_tema(&base, &Tema::default()).unwrap();
        assert!(!n.contains("[tema]") && !n.contains("fondo"), "{n}");
        assert!(n.starts_with(BASE));
        assert!(parse(&n).unwrap().tema.es_vacio());
        // Sin bloque y sin colores: no cambia nada.
        assert_eq!(reemplazar_tema(BASE, &Tema::default()).unwrap(), BASE);
    }

    #[test]
    fn tema_respeta_crlf() {
        let base = BASE.replace('\n', "\r\n");
        let n = reemplazar_tema(&base, &tema_oscuro()).unwrap();
        assert!(n.contains("[tema]\r\nfondo"), "{n:?}");
        assert!(!n.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn tema_rechaza_config_invalida_sin_tocarla() {
        assert!(reemplazar_tema("[api]\npuerto = 1\n", &tema_oscuro()).is_err());
    }

    #[test]
    fn guardar_tema_con_respaldo_y_recarga() {
        let dir = std::env::temp_dir().join(format!("brillo-tema-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, BASE).unwrap();
        let cfg = guardar_tema(&path, &tema_oscuro()).unwrap();
        assert_eq!(cfg.tema, tema_oscuro());
        assert_eq!(std::fs::read_to_string(ruta_respaldo(&path)).unwrap(), BASE);
        let releida = parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(releida.tema, tema_oscuro());
        assert_eq!(releida.reglas.len(), 1);
        // Volver al tema por defecto quita el bloque.
        let cfg = guardar_tema(&path, &Tema::default()).unwrap();
        assert!(cfg.tema.es_vacio());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), BASE);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
