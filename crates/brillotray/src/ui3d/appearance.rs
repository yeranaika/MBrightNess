//! Lógica de la sección "Apariencia" de Ajustes (T20b), sin Win32: filas de
//! color, validación de los campos hexadecimales y guardado de `[tema]`.
//! El código de ventanas (`panel.rs`) solo lee los cuadros y pinta lo que
//! este módulo devuelve.

use std::path::Path;

use brillo_core::config::{formatear_color, parse_color, Color, Config, Tema};
use brillo_core::config_write::guardar_tema;

use super::theme::{Palette, Rgb, Theme};

/// Cantidad de filas de color (una por clave de `[tema]`).
pub const ROWS: usize = Tema::CLAVES.len();

/// Rótulo de cada fila, en el orden de `Tema::CLAVES`.
pub const LABELS: [&str; ROWS] = [
    "Fondo",
    "Texto",
    "Acento",
    "Botón fondo",
    "Botón texto",
    "Borde",
];

/// Cómo se ve la app con un tema: paleta final y qué partes necesitan
/// dibujo propio (los controles nativos no admiten color).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// Colores finales.
    pub palette: Palette,
    /// Hay colores de botón: los botones se dibujan a mano.
    pub custom_buttons: bool,
    /// Hay fondo o texto propios: las casillas pierden el estilo visual de
    /// Windows para poder usar esos colores.
    pub custom_text: bool,
}

impl Look {
    /// Aspecto de `tema` sobre el modo de color `theme` de Windows.
    pub fn new(theme: Theme, tema: &Tema) -> Look {
        Look {
            palette: Palette::for_theme(theme).with_tema(tema),
            custom_buttons: tema.boton_fondo.is_some() || tema.boton_texto.is_some(),
            custom_text: tema.fondo.is_some() || tema.texto.is_some(),
        }
    }
}

fn hex(c: Rgb) -> String {
    formatear_color([c.0, c.1, c.2])
}

/// Textos hexadecimales de los valores por defecto de `theme`.
pub fn default_hex(theme: Theme) -> [String; ROWS] {
    Palette::for_theme(theme).colors().map(hex)
}

/// Textos hexadecimales de lo que se ve ahora (defecto + `tema`).
pub fn current_hex(theme: Theme, tema: &Tema) -> [String; ROWS] {
    Palette::for_theme(theme).with_tema(tema).colors().map(hex)
}

/// Color de un campo, o el motivo por el que no vale.
pub fn parse_field(text: &str) -> Result<Color, String> {
    parse_color(text.trim())
}

/// Resultado de validar los seis campos.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Validation {
    /// Motivo del error de cada fila (`None` = la fila es válida).
    pub errors: [Option<String>; ROWS],
    /// Tema resultante; solo si todas las filas son válidas.
    pub tema: Option<Tema>,
}

/// Valida los seis campos. Un valor igual al de por defecto de `theme` no se
/// escribe (queda `None`, así sigue al modo claro/oscuro de Windows).
pub fn validate(inputs: &[String; ROWS], theme: Theme) -> Validation {
    let defaults = Palette::for_theme(theme).colors();
    let mut errors: [Option<String>; ROWS] = Default::default();
    let mut values: [Option<Color>; ROWS] = [None; ROWS];
    for (i, text) in inputs.iter().enumerate() {
        match parse_field(text) {
            Ok(c) => {
                let d = defaults[i];
                values[i] = (c != [d.0, d.1, d.2]).then_some(c);
            }
            Err(e) => errors[i] = Some(e),
        }
    }
    let tema = errors
        .iter()
        .all(Option::is_none)
        .then(|| Tema::desde_valores(values));
    Validation { errors, tema }
}

/// Qué pasó al guardar.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveOutcome {
    /// Algún campo no es válido: no se escribió nada.
    Invalid([Option<String>; ROWS]),
    /// El tema pedido es el que ya estaba: no se escribió ni se repinta.
    Unchanged,
    /// Se escribió `[tema]`; esta es la config recargada.
    Saved(Box<Config>),
    /// No se pudo escribir (el archivo queda como estaba).
    Failed(String),
}

/// Valida `inputs` y, si hay un cambio real respecto de `actual`, reescribe
/// solo `[tema]` en `path` (con respaldo `.bak`) y devuelve la config recargada.
pub fn save(path: &Path, inputs: &[String; ROWS], theme: Theme, actual: &Tema) -> SaveOutcome {
    let v = validate(inputs, theme);
    let Some(tema) = v.tema else {
        return SaveOutcome::Invalid(v.errors);
    };
    apply(path, tema, actual)
}

/// "Tema por defecto": quita todos los colores propios.
pub fn restore_default(path: &Path, actual: &Tema) -> SaveOutcome {
    apply(path, Tema::default(), actual)
}

fn apply(path: &Path, nuevo: Tema, actual: &Tema) -> SaveOutcome {
    if nuevo == *actual {
        return SaveOutcome::Unchanged;
    }
    match guardar_tema(path, &nuevo) {
        Ok(cfg) => SaveOutcome::Saved(Box::new(cfg)),
        Err(e) => SaveOutcome::Failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(v: [&str; ROWS]) -> [String; ROWS] {
        v.map(str::to_owned)
    }

    fn tmp(nombre: &str, contenido: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "brillotray-apariencia-{}-{nombre}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("crear dir temporal");
        let p = dir.join("config.toml");
        std::fs::write(&p, contenido).expect("escribir config");
        p
    }

    #[test]
    fn hay_una_fila_por_clave() {
        assert_eq!(ROWS, 6);
        assert_eq!(LABELS.len(), Tema::CLAVES.len());
        for t in [Theme::Light, Theme::Dark] {
            assert!(default_hex(t).iter().all(|h| parse_color(h).is_ok()));
        }
    }

    #[test]
    fn current_hex_refleja_el_tema() {
        let tema = Tema {
            fondo: Some([0x0F, 0x11, 0x15]),
            ..Tema::default()
        };
        let h = current_hex(Theme::Dark, &tema);
        assert_eq!(h[0], "#0F1115");
        assert_eq!(h[1], default_hex(Theme::Dark)[1]);
        assert_eq!(
            current_hex(Theme::Light, &Tema::default()),
            default_hex(Theme::Light)
        );
    }

    #[test]
    fn look_marca_que_partes_son_propias() {
        let l = Look::new(Theme::Dark, &Tema::default());
        assert!(!l.custom_buttons && !l.custom_text);
        let l = Look::new(
            Theme::Dark,
            &Tema {
                boton_texto: Some([1, 1, 1]),
                ..Tema::default()
            },
        );
        assert!(l.custom_buttons && !l.custom_text);
        let l = Look::new(
            Theme::Light,
            &Tema {
                texto: Some([1, 1, 1]),
                ..Tema::default()
            },
        );
        assert!(!l.custom_buttons && l.custom_text);
        assert_eq!(l.palette.text, Rgb(1, 1, 1));
    }

    #[test]
    fn campo_valido_e_invalido() {
        assert_eq!(parse_field(" #0f1115 "), Ok([0x0F, 0x11, 0x15]));
        assert!(parse_field("#FFF").is_err());
        assert!(parse_field("0F1115").is_err());
        assert!(parse_field("#12345G").is_err());
        assert!(parse_field("").is_err());
    }

    #[test]
    fn validar_con_defaults_da_tema_vacio() {
        let v = validate(&default_hex(Theme::Dark), Theme::Dark);
        assert!(v.errors.iter().all(Option::is_none));
        assert_eq!(v.tema, Some(Tema::default()));
    }

    #[test]
    fn validar_conserva_solo_lo_distinto_del_defecto() {
        let mut h = default_hex(Theme::Light);
        h[0] = "#101010".into();
        h[4] = "#abcdef".into();
        let v = validate(&h, Theme::Light);
        let t = v.tema.expect("válido");
        assert_eq!(t.fondo, Some([16, 16, 16]));
        assert_eq!(t.boton_texto, Some([0xAB, 0xCD, 0xEF]));
        assert_eq!(t.texto, None);
        assert_eq!(t.borde, None);
    }

    #[test]
    fn validar_reporta_el_motivo_por_fila_y_no_da_tema() {
        let mut h = default_hex(Theme::Dark);
        h[1] = "rojo".into();
        h[5] = "#12".into();
        let v = validate(&h, Theme::Dark);
        assert!(v.tema.is_none());
        assert!(v.errors[0].is_none());
        assert!(v.errors[1].as_deref().is_some_and(|m| m.contains("rojo")));
        assert!(v.errors[5].is_some());
        assert_eq!(v.errors.iter().flatten().count(), 2);
    }

    #[test]
    fn guardar_invalido_no_toca_el_archivo() {
        let p = tmp("invalido", "[general]\n");
        let antes = std::fs::read_to_string(&p).expect("leer");
        let mut h = default_hex(Theme::Dark);
        h[2] = "#GGGGGG".into();
        match save(&p, &h, Theme::Dark, &Tema::default()) {
            SaveOutcome::Invalid(e) => assert!(e[2].is_some()),
            otro => panic!("esperaba Invalid, salió {otro:?}"),
        }
        assert_eq!(std::fs::read_to_string(&p).expect("leer"), antes);
        assert!(!p.with_extension("toml.bak").exists());
    }

    #[test]
    fn guardar_sin_cambios_no_escribe() {
        let p = tmp("sincambios", "[general]\n");
        let h = default_hex(Theme::Light);
        assert_eq!(
            save(&p, &h, Theme::Light, &Tema::default()),
            SaveOutcome::Unchanged
        );
        assert_eq!(
            restore_default(&p, &Tema::default()),
            SaveOutcome::Unchanged
        );
    }

    #[test]
    fn guardar_reescribe_tema_con_respaldo_y_recarga() {
        let p = tmp("guardar", "[general]\n");
        let mut h = default_hex(Theme::Dark);
        h[0] = "#0F1115".into();
        h[3] = "#111111".into();
        let SaveOutcome::Saved(cfg) = save(&p, &h, Theme::Dark, &Tema::default()) else {
            panic!("debía guardar");
        };
        assert_eq!(cfg.tema.fondo, Some([0x0F, 0x11, 0x15]));
        assert_eq!(cfg.tema.boton_fondo, Some([0x11, 0x11, 0x11]));
        assert_eq!(cfg.tema.texto, None);
        let texto = std::fs::read_to_string(&p).expect("leer");
        assert!(texto.contains("[tema]"));
        assert!(texto.starts_with("[general]"));
        assert!(p.with_extension("toml.bak").exists());
        // Recarga real desde disco.
        let de_nuevo = brillo_core::config::parse(&texto).expect("config válida");
        assert_eq!(de_nuevo.tema, cfg.tema);
    }

    #[test]
    fn tema_por_defecto_quita_el_bloque() {
        let p = tmp("restaurar", "[general]\n\n[tema]\nfondo = \"#101010\"\n");
        let actual = Tema {
            fondo: Some([16, 16, 16]),
            ..Tema::default()
        };
        let SaveOutcome::Saved(cfg) = restore_default(&p, &actual) else {
            panic!("debía guardar");
        };
        assert!(cfg.tema.es_vacio());
        assert!(!std::fs::read_to_string(&p)
            .expect("leer")
            .contains("[tema]"));
    }

    #[test]
    fn guardar_en_archivo_inexistente_falla_sin_panico() {
        let p = std::env::temp_dir().join("brillotray-no-existe-xyz/config.toml");
        let mut h = default_hex(Theme::Dark);
        h[0] = "#101010".into();
        assert!(matches!(
            save(&p, &h, Theme::Dark, &Tema::default()),
            SaveOutcome::Failed(_)
        ));
    }
}
