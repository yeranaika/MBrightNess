//! Parser de `config.toml` (T1: RF-09, RF-10, RF-11, RF-13, semántica 8).
//!
//! [`parse`] valida el archivo completo y reúne **todos** los errores con su
//! línea y columna (base 1) en un `Vec<ConfigError>`; si hay alguno, la config
//! anterior debe seguir activa (RF-13). Los errores de sintaxis TOML son la
//! excepción: el lector TOML se detiene en el primero.
//!
//! Claves reconocidas (cualquier otra es un error, para cazar erratas):
//!
//! * `[general]`: `latitud`, `longitud`, `fade_ms`, `paso`, `manual_override`.
//! * `[atajos]`: `subir`, `bajar`.
//! * `[monitores]`: `alias = "ID estable"`.
//! * `[[regla]]`: `nombre`, `cuando`, `dias`, `brillo`, `fade_ms`, `ejecutar`
//!   y `activa` (opcional, `false` deshabilita la regla).
//! * `[perfiles]`: `nombre = { destino = brillo, ... }`.
//!
//! Valores de `cuando`: `"HH:MM"`, `"amanecer"`/`"atardecer"` con desfase en
//! minutos (`"atardecer+30"`), `"inicio"`, `"desbloqueo"`, `"reanudar"`,
//! `"cambio_monitores"`, `"app:x.exe"` (alias `"foco:x.exe"`) y
//! `"atajo:Ctrl+Alt+F5"`.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveTime;
use toml::de::{DeTable, DeValue};
use toml::Spanned;

use crate::model::{Action, DaySet, Level, MonitorId, Rule, RunSpec, SunKind, Target, Trigger};

/// Config de ejemplo, también el archivo que la app crea la primera vez.
const EJEMPLO: &str = include_str!("../../../docs/config-ejemplo.toml");

/// Devuelve el contenido de `docs/config-ejemplo.toml`: el archivo que la app
/// escribe la primera vez y que usan las pruebas del parser.
pub fn default_config() -> &'static str {
    EJEMPLO
}

/// Error de validación con su posición en el archivo (base 1).
#[derive(thiserror::Error, Clone, Debug, PartialEq, Eq)]
#[error("línea {linea}, columna {columna}: {mensaje}")]
pub struct ConfigError {
    /// Línea (base 1) donde está el problema.
    pub linea: usize,
    /// Columna (base 1, en caracteres) donde empieza el problema.
    pub columna: usize,
    /// Motivo, en español, listo para mostrar en el globo de error.
    pub mensaje: String,
}

/// Qué hacer con las reglas horarias cuando el usuario mueve un brillo a mano
/// (RF-14, clave `manual_override`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManualOverride {
    /// `"hasta_siguiente_regla"`: el override dura hasta que dispare otra regla de estado.
    HastaSiguienteRegla,
    /// `"minutos:N"`: el override dura `N` minutos.
    Minutos(u32),
    /// `"nunca"`: lo manual no suspende la automatización.
    Nunca,
}

/// Sección `[general]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct General {
    /// Latitud en grados (−90..=90) para amanecer/atardecer.
    pub latitud: f64,
    /// Longitud en grados (−180..=180) para amanecer/atardecer.
    pub longitud: f64,
    /// Fade por defecto, en ms, de las reglas que no definen `fade_ms`.
    pub fade_ms: u32,
    /// Porcentaje que mueven los atajos de subir/bajar (1..=100).
    pub paso: u8,
    /// Modo de override manual.
    pub manual_override: ManualOverride,
}

impl Default for General {
    fn default() -> Self {
        General {
            latitud: -33.45,
            longitud: -70.67,
            fade_ms: 800,
            paso: 10,
            manual_override: ManualOverride::HastaSiguienteRegla,
        }
    }
}

/// Sección `[atajos]`: combinaciones globales de subir y bajar el brillo (RF-15).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atajos {
    /// Combinación que sube el brillo `paso` %.
    pub subir: String,
    /// Combinación que baja el brillo `paso` %.
    pub bajar: String,
}

impl Default for Atajos {
    fn default() -> Self {
        Atajos {
            subir: "Ctrl+Alt+Up".to_owned(),
            bajar: "Ctrl+Alt+Down".to_owned(),
        }
    }
}

/// Sección `[api]` (T16): API REST local en `127.0.0.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Api {
    /// `true` si la app debe levantar el servidor HTTP local.
    pub habilitada: bool,
    /// Puerto TCP preferido (1024..=65530); si está ocupado se prueban los siguientes.
    pub puerto: u16,
}

impl Default for Api {
    fn default() -> Self {
        Api {
            habilitada: true,
            puerto: 8765,
        }
    }
}

/// Color `[r, g, b]`.
pub type Color = [u8; 3];

/// Interpreta `#RRGGBB` de forma estricta (6 dígitos hexadecimales, con `#`).
/// `#RGB`, sin `#`, con espacios o fuera de rango → error con el motivo.
pub fn parse_color(texto: &str) -> Result<Color, String> {
    let Some(hex) = texto.strip_prefix('#') else {
        return Err(format!("'{texto}' debe empezar con # (formato #RRGGBB)"));
    };
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("'{texto}' no es #RRGGBB (6 dígitos hexadecimales)"));
    }
    let canal = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|e| e.to_string());
    Ok([canal(0)?, canal(2)?, canal(4)?])
}

/// `[r, g, b]` → `#RRGGBB` (mayúsculas).
pub fn formatear_color(c: Color) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Sección `[tema]` (T20): colores opcionales. `None` = el valor por defecto
/// de la app (los colores de siempre, según el tema claro/oscuro de Windows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tema {
    /// Fondo de las ventanas.
    pub fondo: Option<Color>,
    /// Color de las letras.
    pub texto: Option<Color>,
    /// Marcas, progreso y foco.
    pub acento: Option<Color>,
    /// Fondo de los botones.
    pub boton_fondo: Option<Color>,
    /// Letras de los botones.
    pub boton_texto: Option<Color>,
    /// Borde y separadores.
    pub borde: Option<Color>,
}

impl Tema {
    /// Nombres de las claves de `[tema]`, en el orden en que se escriben.
    pub const CLAVES: [&'static str; 6] = [
        "fondo",
        "texto",
        "acento",
        "boton_fondo",
        "boton_texto",
        "borde",
    ];

    /// Los seis valores en el orden de [`Tema::CLAVES`].
    pub fn valores(&self) -> [Option<Color>; 6] {
        [
            self.fondo,
            self.texto,
            self.acento,
            self.boton_fondo,
            self.boton_texto,
            self.borde,
        ]
    }

    /// Construye un tema desde seis valores en el orden de [`Tema::CLAVES`].
    pub fn desde_valores(v: [Option<Color>; 6]) -> Tema {
        Tema {
            fondo: v[0],
            texto: v[1],
            acento: v[2],
            boton_fondo: v[3],
            boton_texto: v[4],
            borde: v[5],
        }
    }

    /// `true` si no define ningún color.
    pub fn es_vacio(&self) -> bool {
        self.valores().iter().all(Option::is_none)
    }
}

/// Un perfil con nombre (`[perfiles]`, RF-23): conjunto de acciones inmediatas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Perfil {
    /// Nombre del perfil, tal como aparece en el menú.
    pub nombre: String,
    /// Acciones que aplica (con `fade_ms = 0`).
    pub acciones: Vec<Action>,
}

/// Configuración completa, ya validada.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Config {
    /// Sección `[general]`.
    pub general: General,
    /// Sección `[atajos]`.
    pub atajos: Atajos,
    /// Sección `[api]`.
    pub api: Api,
    /// Sección `[tema]` (T20).
    pub tema: Tema,
    /// Avisos no fatales (p. ej. un color de `[tema]` inválido): la app los
    /// escribe en el log; no impiden cargar la config.
    pub avisos: Vec<String>,
    /// Sección `[monitores]`: alias → ID estable, en orden alfabético de alias.
    pub monitores: BTreeMap<String, MonitorId>,
    /// Reglas en el orden en que aparecen en el archivo.
    pub reglas: Vec<Rule>,
    /// Perfiles en el orden en que aparecen en el archivo.
    pub perfiles: Vec<Perfil>,
}

/// Interpreta y valida `texto` como `config.toml`.
///
/// Devuelve la [`Config`] o **todos** los errores encontrados (ordenados por
/// línea y columna). Un error de sintaxis TOML se reporta solo, porque el
/// lector no puede continuar después de él.
pub fn parse(texto: &str) -> Result<Config, Vec<ConfigError>> {
    let src = Fuente::new(texto);
    let doc = match DeTable::parse(texto) {
        Ok(doc) => doc,
        Err(e) => {
            let (linea, columna) = e.span().map_or((1, 1), |s| src.pos(s.start));
            return Err(vec![ConfigError {
                linea,
                columna,
                mensaje: format!("TOML inválido: {}", e.message()),
            }]);
        }
    };
    let mut ctx = Ctx {
        src: &src,
        errores: Vec::new(),
        avisos: Vec::new(),
    };
    let mut config = ctx.config(doc.get_ref());
    config.avisos = std::mem::take(&mut ctx.avisos);
    if ctx.errores.is_empty() {
        Ok(config)
    } else {
        let mut errores = ctx.errores;
        errores.sort_by_key(|e| (e.linea, e.columna));
        Err(errores)
    }
}

/// Texto fuente con la tabla de inicios de línea, para convertir offsets.
struct Fuente<'a> {
    texto: &'a str,
    inicios: Vec<usize>,
}

impl<'a> Fuente<'a> {
    fn new(texto: &'a str) -> Self {
        let mut inicios = vec![0];
        inicios.extend(texto.match_indices('\n').map(|(i, _)| i + 1));
        Fuente { texto, inicios }
    }

    /// Offset en bytes → (línea, columna), ambas base 1.
    fn pos(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.texto.len());
        let idx = self.inicios.partition_point(|&i| i <= offset) - 1;
        let inicio = self.inicios[idx];
        let columna = self
            .texto
            .get(inicio..offset)
            .map_or(offset - inicio, |s| s.chars().count())
            + 1;
        (idx + 1, columna)
    }
}

type Val<'i> = Spanned<DeValue<'i>>;
type Tabla<'i> = DeTable<'i>;

/// Estado de la validación: acumula errores sin detenerse.
struct Ctx<'a> {
    src: &'a Fuente<'a>,
    errores: Vec<ConfigError>,
    avisos: Vec<String>,
}

fn tipo(v: &DeValue<'_>) -> &'static str {
    match v {
        DeValue::String(_) => "texto",
        DeValue::Integer(_) => "entero",
        DeValue::Float(_) => "decimal",
        DeValue::Boolean(_) => "booleano",
        DeValue::Datetime(_) => "fecha/hora",
        DeValue::Array(_) => "lista",
        DeValue::Table(_) => "tabla",
    }
}

/// Entradas de una tabla como (clave, offset de la clave, valor).
fn entradas<'a, 'i>(t: &'a Tabla<'i>) -> impl Iterator<Item = (&'a str, usize, &'a Val<'i>)> {
    t.iter()
        .map(|(k, v)| (k.get_ref().as_ref(), k.span().start, v))
}

impl Ctx<'_> {
    fn error(&mut self, offset: usize, mensaje: impl Into<String>) {
        let (linea, columna) = self.src.pos(offset);
        self.errores.push(ConfigError {
            linea,
            columna,
            mensaje: mensaje.into(),
        });
    }

    fn texto<'v>(&mut self, v: &'v Val<'_>, que: &str) -> Option<&'v str> {
        match v.get_ref() {
            DeValue::String(s) => Some(s.as_ref()),
            otro => {
                self.error(
                    v.span().start,
                    format!("{que} debe ser un texto, no {}", tipo(otro)),
                );
                None
            }
        }
    }

    fn entero(&mut self, v: &Val<'_>, que: &str) -> Option<i64> {
        match v.get_ref() {
            DeValue::Integer(i) => {
                let limpio = i.as_str().replace('_', "");
                let n = limpio.parse::<i64>().ok();
                if n.is_none() {
                    self.error(v.span().start, format!("{que}: entero inválido"));
                }
                n
            }
            otro => {
                self.error(
                    v.span().start,
                    format!("{que} debe ser un entero, no {}", tipo(otro)),
                );
                None
            }
        }
    }

    fn decimal(&mut self, v: &Val<'_>, que: &str) -> Option<f64> {
        let texto = match v.get_ref() {
            DeValue::Integer(i) => i.as_str().to_owned(),
            DeValue::Float(f) => f.as_str().to_owned(),
            otro => {
                self.error(
                    v.span().start,
                    format!("{que} debe ser un número, no {}", tipo(otro)),
                );
                return None;
            }
        };
        match texto.replace('_', "").parse::<f64>() {
            Ok(n) if n.is_finite() => Some(n),
            _ => {
                self.error(v.span().start, format!("{que}: número inválido"));
                None
            }
        }
    }

    fn tabla<'v, 'i>(&mut self, v: &'v Val<'i>, que: &str) -> Option<&'v Tabla<'i>> {
        match v.get_ref() {
            DeValue::Table(t) => Some(t),
            otro => {
                self.error(
                    v.span().start,
                    format!("{que} debe ser una tabla, no {}", tipo(otro)),
                );
                None
            }
        }
    }

    // ---------------------------------------------------------------- raíz

    fn config(&mut self, raiz: &Tabla<'_>) -> Config {
        let mut config = Config::default();
        let mut reglas: Option<&Val<'_>> = None;
        let mut perfiles: Option<&Val<'_>> = None;
        let mut monitores: Option<&Val<'_>> = None;

        for (clave, offset, valor) in entradas(raiz) {
            match clave {
                "general" => {
                    if let Some(t) = self.tabla(valor, "[general]") {
                        config.general = self.general(t);
                    }
                }
                "atajos" => {
                    if let Some(t) = self.tabla(valor, "[atajos]") {
                        config.atajos = self.atajos(t);
                    }
                }
                "api" => {
                    if let Some(t) = self.tabla(valor, "[api]") {
                        config.api = self.api(t);
                    }
                }
                "tema" => match valor.get_ref() {
                    DeValue::Table(t) => config.tema = self.tema(t),
                    _ => self.aviso(
                        offset,
                        "[tema] debe ser una tabla; se usan los colores por defecto",
                    ),
                },
                "monitores" => monitores = Some(valor),
                "perfiles" => perfiles = Some(valor),
                "regla" => reglas = Some(valor),
                otra => self.error(offset, format!("sección desconocida '{otra}'")),
            }
        }

        if let Some(t) = monitores.and_then(|v| self.tabla(v, "[monitores]")) {
            config.monitores = self.monitores(t);
        }
        // Los alias válidos son los de [monitores], aunque algún ID tenga errores.
        let alias: BTreeSet<String> = monitores
            .and_then(|v| match v.get_ref() {
                DeValue::Table(t) => Some(entradas(t).map(|(k, _, _)| k.to_owned()).collect()),
                _ => None,
            })
            .unwrap_or_default();

        if let Some(v) = perfiles {
            if let Some(t) = self.tabla(v, "[perfiles]") {
                for (nombre, _, valor) in entradas(t) {
                    if let Some(def) = self.tabla(valor, &format!("perfil '{nombre}'")) {
                        let acciones = self.acciones(def, &alias, 0);
                        config.perfiles.push(Perfil {
                            nombre: nombre.to_owned(),
                            acciones,
                        });
                    }
                }
            }
        }

        if let Some(v) = reglas {
            match v.get_ref() {
                DeValue::Array(lista) => {
                    let mut nombres = BTreeSet::new();
                    for elemento in lista.iter() {
                        if let Some(r) =
                            self.regla(elemento, &alias, config.general.fade_ms, &mut nombres)
                        {
                            config.reglas.push(r);
                        }
                    }
                }
                _ => self.error(v.span().start, "'regla' debe escribirse como [[regla]]"),
            }
        }
        config
    }

    // ------------------------------------------------------------ secciones

    fn general(&mut self, t: &Tabla<'_>) -> General {
        let mut g = General::default();
        for (clave, offset, v) in entradas(t) {
            match clave {
                "latitud" => {
                    if let Some(n) = self.decimal(v, "latitud") {
                        if (-90.0..=90.0).contains(&n) {
                            g.latitud = n;
                        } else {
                            self.error(v.span().start, "latitud fuera de -90..90");
                        }
                    }
                }
                "longitud" => {
                    if let Some(n) = self.decimal(v, "longitud") {
                        if (-180.0..=180.0).contains(&n) {
                            g.longitud = n;
                        } else {
                            self.error(v.span().start, "longitud fuera de -180..180");
                        }
                    }
                }
                "fade_ms" => {
                    if let Some(n) = self.fade(v) {
                        g.fade_ms = n;
                    }
                }
                "paso" => {
                    if let Some(n) = self.entero(v, "paso") {
                        match u8::try_from(n) {
                            Ok(p @ 1..=100) => g.paso = p,
                            _ => self.error(v.span().start, "paso fuera de 1..100"),
                        }
                    }
                }
                "manual_override" => {
                    if let Some(s) = self.texto(v, "manual_override") {
                        if let Some(m) = self.manual_override(s, v.span().start) {
                            g.manual_override = m;
                        }
                    }
                }
                otra => self.error(offset, format!("clave desconocida '{otra}' en [general]")),
            }
        }
        g
    }

    fn manual_override(&mut self, s: &str, offset: usize) -> Option<ManualOverride> {
        let s = s.trim();
        match s {
            "hasta_siguiente_regla" => return Some(ManualOverride::HastaSiguienteRegla),
            "nunca" => return Some(ManualOverride::Nunca),
            _ => {}
        }
        if let Some(n) = s.strip_prefix("minutos:") {
            if let Ok(m @ 1..=10_080) = n.trim().parse::<u32>() {
                return Some(ManualOverride::Minutos(m));
            }
        }
        self.error(
            offset,
            format!(
                "manual_override inválido '{s}': use \"hasta_siguiente_regla\", \"minutos:N\" (1..10080) o \"nunca\""
            ),
        );
        None
    }

    /// Aviso no fatal con su posición (va al log, no invalida la config).
    fn aviso(&mut self, offset: usize, mensaje: impl AsRef<str>) {
        let (linea, columna) = self.src.pos(offset);
        self.avisos.push(format!(
            "línea {linea}, columna {columna}: {}",
            mensaje.as_ref()
        ));
    }

    /// `[tema]`: nunca falla; cada valor inválido (o clave desconocida) queda
    /// en su valor por defecto y se anota un aviso.
    fn tema(&mut self, t: &Tabla<'_>) -> Tema {
        let mut tema = Tema::default();
        for (clave, offset, v) in entradas(t) {
            let destino = match clave {
                "fondo" => &mut tema.fondo,
                "texto" => &mut tema.texto,
                "acento" => &mut tema.acento,
                "boton_fondo" => &mut tema.boton_fondo,
                "boton_texto" => &mut tema.boton_texto,
                "borde" => &mut tema.borde,
                otra => {
                    self.aviso(
                        offset,
                        format!("clave desconocida '{otra}' en [tema]; se ignora"),
                    );
                    continue;
                }
            };
            let leido = match v.get_ref() {
                DeValue::String(s) => parse_color(s),
                otro => Err(format!("debe ser un texto #RRGGBB, no {}", tipo(otro))),
            };
            match leido {
                Ok(c) => *destino = Some(c),
                Err(m) => self.aviso(
                    v.span().start,
                    format!("[tema] {clave}: {m}; se usa el color por defecto"),
                ),
            }
        }
        tema
    }

    fn api(&mut self, t: &Tabla<'_>) -> Api {
        let mut a = Api::default();
        for (clave, offset, v) in entradas(t) {
            match clave {
                "habilitada" => match v.get_ref() {
                    DeValue::Boolean(b) => a.habilitada = *b,
                    otro => self.error(
                        v.span().start,
                        format!("'habilitada' debe ser true o false, no {}", tipo(otro)),
                    ),
                },
                "puerto" => {
                    if let Some(n) = self.entero(v, "puerto") {
                        match u16::try_from(n) {
                            Ok(p @ 1024..=65530) => a.puerto = p,
                            _ => self.error(v.span().start, "puerto fuera de 1024..65530"),
                        }
                    }
                }
                otra => self.error(offset, format!("clave desconocida '{otra}' en [api]")),
            }
        }
        a
    }

    fn atajos(&mut self, t: &Tabla<'_>) -> Atajos {
        let mut a = Atajos::default();
        for (clave, offset, v) in entradas(t) {
            let destino = match clave {
                "subir" => &mut a.subir,
                "bajar" => &mut a.bajar,
                otra => {
                    self.error(offset, format!("clave desconocida '{otra}' en [atajos]"));
                    continue;
                }
            };
            if let Some(s) = self.texto(v, clave) {
                match validar_atajo(s) {
                    Ok(()) => *destino = s.trim().to_owned(),
                    Err(m) => self.error(v.span().start, m),
                }
            }
        }
        a
    }

    fn monitores(&mut self, t: &Tabla<'_>) -> BTreeMap<String, MonitorId> {
        let mut mapa = BTreeMap::new();
        for (alias, offset, v) in entradas(t) {
            if alias.eq_ignore_ascii_case("todos") || alias.bytes().all(|b| b.is_ascii_digit()) {
                self.error(
                    offset,
                    format!(
                        "alias '{alias}' reservado: choca con 'todos' o con un número de monitor"
                    ),
                );
            }
            if let Some(id) = self.texto(v, &format!("alias '{alias}'")) {
                let id = id.trim();
                if id.is_empty() || id.chars().any(char::is_whitespace) {
                    self.error(
                        v.span().start,
                        format!("ID de monitor inválido para '{alias}': no puede estar vacío ni tener espacios"),
                    );
                } else {
                    mapa.insert(alias.to_owned(), MonitorId(id.to_owned()));
                }
            }
        }
        mapa
    }

    // --------------------------------------------------------------- reglas

    fn fade(&mut self, v: &Val<'_>) -> Option<u32> {
        let n = self.entero(v, "fade_ms")?;
        match u32::try_from(n) {
            Ok(n) => Some(n),
            Err(_) => {
                self.error(v.span().start, "fade_ms debe estar entre 0 y 4294967295");
                None
            }
        }
    }

    fn regla(
        &mut self,
        v: &Val<'_>,
        alias: &BTreeSet<String>,
        fade_defecto: u32,
        nombres: &mut BTreeSet<String>,
    ) -> Option<Rule> {
        let inicio = v.span().start;
        let t = self.tabla(v, "[[regla]]")?;
        let antes = self.errores.len();

        let (mut nombre, mut cuando, mut dias, mut brillo) = (None, None, None, None);
        let (mut fade, mut ejecutar, mut activa) = (None, None, None);
        for (clave, offset, valor) in entradas(t) {
            match clave {
                "nombre" => nombre = Some(valor),
                "cuando" => cuando = Some(valor),
                "dias" => dias = Some(valor),
                "brillo" => brillo = Some(valor),
                "fade_ms" => fade = Some(valor),
                "ejecutar" => ejecutar = Some(valor),
                "activa" => activa = Some(valor),
                otra => self.error(offset, format!("clave desconocida '{otra}' en [[regla]]")),
            }
        }

        // nombre
        let nombre = match nombre {
            None => {
                self.error(inicio, "la regla no tiene 'nombre'");
                None
            }
            Some(v) => self.texto(v, "nombre").and_then(|s| {
                let s = s.trim();
                if s.is_empty() {
                    self.error(v.span().start, "el nombre de la regla no puede estar vacío");
                    None
                } else if !nombres.insert(s.to_owned()) {
                    self.error(v.span().start, format!("nombre de regla repetido '{s}'"));
                    None
                } else {
                    Some(s.to_owned())
                }
            }),
        };

        // cuando (+ dias)
        let trigger = match cuando {
            None => {
                self.error(inicio, "la regla no tiene 'cuando'");
                None
            }
            Some(v) => self
                .texto(v, "cuando")
                .and_then(|s| self.cuando(s, v.span().start)),
        };
        let dias = dias.and_then(|v| {
            let s = self.texto(v, "dias")?;
            self.dias(s, v.span().start).map(|d| (d, v.span().start))
        });
        let trigger = match (trigger, dias) {
            (Some(Trigger::Time { at, .. }), Some((days, _))) => Some(Trigger::Time { at, days }),
            (
                Some(Trigger::Sun {
                    kind, offset_min, ..
                }),
                Some((days, _)),
            ) => Some(Trigger::Sun {
                kind,
                offset_min,
                days,
            }),
            (Some(otro), Some((_, offset))) => {
                if !matches!(otro, Trigger::Time { .. } | Trigger::Sun { .. }) {
                    self.error(
                        offset,
                        "'dias' solo aplica a reglas de hora o de amanecer/atardecer",
                    );
                }
                Some(otro)
            }
            (t, None) => t,
            (None, Some(_)) => None,
        };

        // fade_ms, brillo, ejecutar, activa
        let fade_ms = fade.and_then(|v| self.fade(v)).unwrap_or(fade_defecto);
        let acciones = brillo.map(|v| match self.tabla(v, "brillo") {
            Some(def) if def.is_empty() => {
                self.error(v.span().start, "'brillo' no puede estar vacío");
                Vec::new()
            }
            Some(def) => self.acciones(def, alias, fade_ms),
            None => Vec::new(),
        });
        let run = ejecutar.and_then(|v| {
            let s = self.texto(v, "ejecutar")?;
            if s.trim().is_empty() {
                self.error(v.span().start, "'ejecutar' no puede estar vacío");
                None
            } else {
                Some(RunSpec::new(s.trim()))
            }
        });
        let enabled = match activa {
            None => true,
            Some(v) => match v.get_ref() {
                DeValue::Boolean(b) => *b,
                otro => {
                    self.error(
                        v.span().start,
                        format!("'activa' debe ser true o false, no {}", tipo(otro)),
                    );
                    true
                }
            },
        };
        if acciones.is_none() && ejecutar.is_none() {
            self.error(inicio, "la regla no hace nada: falta 'brillo' o 'ejecutar'");
        }

        if self.errores.len() > antes {
            return None;
        }
        Some(Rule {
            name: nombre?,
            trigger: trigger?,
            actions: acciones.unwrap_or_default(),
            run,
            enabled,
        })
    }

    /// Tabla `destino = nivel` → acciones (usada por `brillo` y `[perfiles]`).
    fn acciones(&mut self, def: &Tabla<'_>, alias: &BTreeSet<String>, fade_ms: u32) -> Vec<Action> {
        let mut acciones = Vec::new();
        for (clave, offset, v) in entradas(def) {
            let target = if clave.eq_ignore_ascii_case("todos") {
                Some(Target::All)
            } else if !clave.is_empty() && clave.bytes().all(|b| b.is_ascii_digit()) {
                match clave.parse::<u8>() {
                    Ok(n @ 1..=255) => Some(Target::Index(n)),
                    _ => {
                        self.error(offset, format!("número de monitor inválido '{clave}'"));
                        None
                    }
                }
            } else if alias.contains(clave) {
                Some(Target::Alias(clave.to_owned()))
            } else {
                self.error(
                    offset,
                    format!("alias desconocido '{clave}': defínalo en [monitores]"),
                );
                None
            };
            let level = self.nivel(v);
            if let (Some(target), Some(level)) = (target, level) {
                acciones.push(Action {
                    target,
                    level,
                    fade_ms,
                });
            }
        }
        acciones
    }

    fn nivel(&mut self, v: &Val<'_>) -> Option<Level> {
        let offset = v.span().start;
        match v.get_ref() {
            DeValue::Integer(_) => {
                let n = self.entero(v, "brillo")?;
                match u8::try_from(n) {
                    Ok(p @ 0..=100) => Some(Level::Abs(p)),
                    _ => {
                        self.error(offset, format!("brillo {n} fuera de 0..100"));
                        None
                    }
                }
            }
            DeValue::String(s) => {
                let s = s.trim();
                let (signo, digitos) = match s.as_bytes().first() {
                    Some(b'+') => (1i16, &s[1..]),
                    Some(b'-') => (-1i16, &s[1..]),
                    _ => (0, s),
                };
                let valido = signo != 0
                    && !digitos.is_empty()
                    && digitos.bytes().all(|b| b.is_ascii_digit());
                match (valido, digitos.parse::<u8>()) {
                    (true, Ok(m @ 0..=100)) => Some(Level::Rel((signo * i16::from(m)) as i8)),
                    (true, _) => {
                        self.error(offset, format!("brillo relativo '{s}' fuera de ±100"));
                        None
                    }
                    (false, _) => {
                        self.error(
                            offset,
                            format!("brillo inválido '{s}': use un entero 0..100 o un texto \"+N\" / \"-N\""),
                        );
                        None
                    }
                }
            }
            otro => {
                self.error(
                    offset,
                    format!(
                        "brillo debe ser un entero 0..100 o un texto \"+N\" / \"-N\", no {}",
                        tipo(otro)
                    ),
                );
                None
            }
        }
    }

    // ------------------------------------------------------ cuando y dias

    fn cuando(&mut self, s: &str, offset: usize) -> Option<Trigger> {
        let s = s.trim();
        let minus = s.to_lowercase();
        match minus.as_str() {
            "inicio" => return Some(Trigger::Startup),
            "desbloqueo" => return Some(Trigger::Unlock),
            "reanudar" => return Some(Trigger::Resume),
            "cambio_monitores" => return Some(Trigger::DisplayChange),
            _ => {}
        }
        if let Some(exe) = prefijo(s, &["app:", "foco:"]) {
            let exe = exe.trim();
            if exe.is_empty() {
                self.error(offset, "falta el nombre del ejecutable después de 'app:'");
                return None;
            }
            return Some(Trigger::Foreground {
                exe: exe.to_owned(),
            });
        }
        if let Some(combo) = prefijo(s, &["atajo:"]) {
            let combo = combo.trim();
            return match validar_atajo(combo) {
                Ok(()) => Some(Trigger::Hotkey {
                    combo: combo.to_owned(),
                }),
                Err(m) => {
                    self.error(offset, m);
                    None
                }
            };
        }
        for (palabra, kind) in [
            ("amanecer", SunKind::Sunrise),
            ("atardecer", SunKind::Sunset),
        ] {
            if let Some(resto) = minus.strip_prefix(palabra) {
                return self.desfase(resto, offset).map(|offset_min| Trigger::Sun {
                    kind,
                    offset_min,
                    days: DaySet::ALL,
                });
            }
        }
        if s.contains(':') && s.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
            return match parse_hora(s) {
                Some(at) => Some(Trigger::Time {
                    at,
                    days: DaySet::ALL,
                }),
                None => {
                    self.error(
                        offset,
                        format!("hora inválida '{s}': use HH:MM (00:00..23:59)"),
                    );
                    None
                }
            };
        }
        self.error(
            offset,
            format!(
                "'cuando' inválido '{s}': use HH:MM, amanecer/atardecer[+-N], inicio, desbloqueo, reanudar, cambio_monitores, app:x.exe o atajo:Ctrl+Alt+K"
            ),
        );
        None
    }

    /// Desfase en minutos de `amanecer`/`atardecer` (`""`, `"+30"`, `"-15"`).
    fn desfase(&mut self, resto: &str, offset: usize) -> Option<i32> {
        let resto = resto.trim();
        if resto.is_empty() {
            return Some(0);
        }
        let digitos = resto.strip_prefix(['+', '-']).map_or("", str::trim);
        let valido = !digitos.is_empty() && digitos.bytes().all(|b| b.is_ascii_digit());
        let negativo = resto.starts_with('-');
        match (valido, digitos.parse::<i32>()) {
            (true, Ok(n)) if n <= 1440 => Some(if negativo { -n } else { n }),
            _ => {
                self.error(
                    offset,
                    format!("desfase inválido '{resto}': use +N o -N minutos (máx. 1440)"),
                );
                None
            }
        }
    }

    fn dias(&mut self, s: &str, offset: usize) -> Option<DaySet> {
        let s = s.trim().to_lowercase();
        match s.as_str() {
            "todos" => return Some(DaySet::ALL),
            "lun-vie" => return Some(DaySet::WEEKDAYS),
            "sab-dom" | "sáb-dom" => return Some(DaySet::WEEKEND),
            _ => {}
        }
        let mut dias = DaySet::NONE;
        for parte in s.split(',') {
            let dia = match parte.trim() {
                "lun" => chrono::Weekday::Mon,
                "mar" => chrono::Weekday::Tue,
                "mie" | "mié" => chrono::Weekday::Wed,
                "jue" => chrono::Weekday::Thu,
                "vie" => chrono::Weekday::Fri,
                "sab" | "sáb" => chrono::Weekday::Sat,
                "dom" => chrono::Weekday::Sun,
                otro => {
                    self.error(
                        offset,
                        format!(
                            "día inválido '{otro}': use todos, lun-vie, sab-dom o una lista como \"lun,mie,vie\""
                        ),
                    );
                    return None;
                }
            };
            dias = dias.with(dia);
        }
        Some(dias)
    }
}

/// Quita el primer prefijo de `prefijos` que tenga `s` (sin distinguir mayúsculas).
fn prefijo<'s>(s: &'s str, prefijos: &[&str]) -> Option<&'s str> {
    prefijos.iter().find_map(|p| {
        let cabeza = s.get(..p.len())?;
        cabeza.eq_ignore_ascii_case(p).then(|| &s[p.len()..])
    })
}

/// `"H:MM"` o `"HH:MM"` estricto.
fn parse_hora(s: &str) -> Option<NaiveTime> {
    let (h, m) = s.split_once(':')?;
    let solo_digitos = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if !solo_digitos(h) || !solo_digitos(m) || h.len() > 2 || m.len() != 2 {
        return None;
    }
    NaiveTime::from_hms_opt(h.parse().ok()?, m.parse().ok()?, 0)
}

/// Valida la sintaxis de un atajo (`"Ctrl+Alt+Up"`): al menos un modificador
/// y una tecla. La traducción a códigos de tecla es de T5.
fn validar_atajo(s: &str) -> Result<(), String> {
    let mal = |motivo: &str| Err(format!("atajo mal escrito '{s}': {motivo}"));
    let partes: Vec<String> = s.split('+').map(|p| p.trim().to_lowercase()).collect();
    if partes.iter().any(String::is_empty) {
        return mal("partes vacías; use por ejemplo Ctrl+Alt+Up");
    }
    let Some((tecla, mods)) = partes.split_last() else {
        return mal("está vacío");
    };
    if mods.is_empty() {
        return mal("falta al menos un modificador (Ctrl, Alt, Shift o Win)");
    }
    let mut vistos = BTreeSet::new();
    for m in mods {
        let canon = match m.as_str() {
            "ctrl" | "control" => "ctrl",
            "alt" => "alt",
            "shift" | "mayus" => "shift",
            "win" | "windows" | "super" => "win",
            _ => return mal(&format!("modificador desconocido '{m}'")),
        };
        if !vistos.insert(canon) {
            return mal(&format!("modificador repetido '{m}'"));
        }
    }
    let es_f = tecla
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n) && !tecla.starts_with("f0"));
    let nombrada = matches!(
        tecla.as_str(),
        "up" | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "insert"
            | "delete"
            | "space"
            | "enter"
            | "tab"
            | "esc"
            | "escape"
            | "backspace"
    );
    let simple = tecla.len() == 1 && tecla.bytes().all(|b| b.is_ascii_alphanumeric());
    if es_f || nombrada || simple {
        Ok(())
    } else {
        mal(&format!("tecla desconocida '{tecla}'"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(texto: &str) -> Config {
        match parse(texto) {
            Ok(c) => c,
            Err(e) => panic!("debía parsear, errores: {e:?}"),
        }
    }

    fn errores(texto: &str) -> Vec<ConfigError> {
        match parse(texto) {
            Ok(_) => panic!("debía fallar"),
            Err(e) => e,
        }
    }

    /// Una sola regla con el campo `brillo` dado (línea 4) y alias `p` definido.
    fn con_brillo(brillo: &str) -> String {
        format!(
            "[monitores]\np = \"SAM-1-DP1\"\n[[regla]]\nnombre = \"r\"\ncuando = \"inicio\"\nbrillo = {{ {brillo} }}\n"
        )
    }

    #[test]
    fn api_por_defecto_y_valores() {
        assert_eq!(ok("").api, Api::default());
        assert!(Api::default().habilitada);
        assert_eq!(Api::default().puerto, 8765);
        let c = ok("[api]\nhabilitada = false\npuerto = 9000\n");
        assert_eq!(
            c.api,
            Api {
                habilitada: false,
                puerto: 9000
            }
        );
        assert!(ok("[api]\npuerto = 9001\n").api.habilitada);
    }

    #[test]
    fn api_invalida() {
        for bad in [
            "[api]\npuerto = 80\n",
            "[api]\npuerto = 70000\n",
            "[api]\npuerto = \"x\"\n",
            "[api]\nhabilitada = 1\n",
            "[api]\nhost = \"0.0.0.0\"\n",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} debe fallar");
        }
    }

    #[test]
    fn color_estricto() {
        assert_eq!(parse_color("#0F1115"), Ok([0x0F, 0x11, 0x15]));
        assert_eq!(parse_color("#ffffff"), Ok([255, 255, 255]));
        assert_eq!(formatear_color([0x0F, 0x11, 0x15]), "#0F1115");
        for bad in [
            "", "#", "#FFF", "FFFFFF", "#GGGGGG", "#1234567", " #FFFFFF", "#FFFFFF ", "#-12345",
        ] {
            assert!(parse_color(bad).is_err(), "{bad:?} debe fallar");
        }
    }

    #[test]
    fn tema_por_defecto_sin_bloque() {
        let c = ok("");
        assert_eq!(c.tema, Tema::default());
        assert!(c.tema.es_vacio());
        assert!(c.avisos.is_empty());
        assert!(ok(default_config()).tema.es_vacio());
    }

    #[test]
    fn tema_se_parsea() {
        let c = ok("[tema]\nfondo = \"#0F1115\"\ntexto = \"#e5e7eb\"\nacento = \"#3B82F6\"\nboton_fondo = \"#111111\"\nboton_texto = \"#FFFFFF\"\nborde = \"#333941\"\n");
        assert_eq!(c.tema.fondo, Some([0x0F, 0x11, 0x15]));
        assert_eq!(c.tema.texto, Some([0xE5, 0xE7, 0xEB]));
        assert_eq!(c.tema.acento, Some([0x3B, 0x82, 0xF6]));
        assert_eq!(c.tema.boton_fondo, Some([0x11, 0x11, 0x11]));
        assert_eq!(c.tema.boton_texto, Some([255, 255, 255]));
        assert_eq!(c.tema.borde, Some([0x33, 0x39, 0x41]));
        assert!(c.avisos.is_empty());
        assert!(!c.tema.es_vacio());
    }

    #[test]
    fn tema_parcial_deja_el_resto_por_defecto() {
        let c = ok("[tema]\nfondo = \"#101010\"\n");
        assert_eq!(c.tema.fondo, Some([16, 16, 16]));
        assert_eq!(c.tema.texto, None);
    }

    #[test]
    fn tema_invalido_avisa_y_no_falla() {
        let t = "[tema]\nfondo = \"#FFF\"\ntexto = 5\nborde = \"#12345G\"\nextra = \"#000000\"\nacento = \"#010203\"\n";
        let c = ok(t);
        assert_eq!(c.tema.fondo, None);
        assert_eq!(c.tema.texto, None);
        assert_eq!(c.tema.borde, None);
        assert_eq!(c.tema.acento, Some([1, 2, 3]));
        assert_eq!(c.avisos.len(), 4, "{:?}", c.avisos);
        assert!(
            c.avisos.iter().any(|a| a.starts_with("línea 2, columna 9")),
            "{:?}",
            c.avisos
        );
        // Un [tema] que no es tabla tampoco rompe la carga.
        let c = ok("tema = 3\n");
        assert!(c.tema.es_vacio());
        assert_eq!(c.avisos.len(), 1);
    }

    fn pos(e: &[ConfigError]) -> Vec<(usize, usize)> {
        e.iter().map(|e| (e.linea, e.columna)).collect()
    }

    fn nivel_de(brillo: &str) -> Result<Level, Vec<ConfigError>> {
        parse(&con_brillo(brillo)).map(|c| c.reglas[0].actions[0].level)
    }

    fn trigger_de(cuando: &str) -> Result<Trigger, Vec<ConfigError>> {
        let t = format!("[[regla]]\nnombre = \"r\"\ncuando = \"{cuando}\"\nejecutar = \"x\"\n");
        parse(&t).map(|c| c.reglas[0].trigger.clone())
    }

    #[test]
    fn ejemplo_completo_parsea() {
        let c = ok(default_config());
        assert_eq!(c.reglas.len(), 5);
        assert_eq!(c.perfiles.len(), 2);
        assert_eq!(c.monitores.len(), 2);
        assert_eq!(c.general.latitud, -33.45);
        assert_eq!(c.general.fade_ms, 800);
        assert_eq!(c.general.paso, 10);
        assert_eq!(
            c.general.manual_override,
            ManualOverride::HastaSiguienteRegla
        );
        assert_eq!(c.atajos.subir, "Ctrl+Alt+Up");
        assert_eq!(c.atajos.bajar, "Ctrl+Alt+Down");
        assert_eq!(c.monitores["principal"], MonitorId("SAM-7123-DP1".into()));
    }

    #[test]
    fn ejemplo_reglas_detalladas() {
        let c = ok(default_config());
        let r = &c.reglas;
        assert_eq!(r[0].name, "mañana");
        assert_eq!(
            r[0].trigger,
            Trigger::Time {
                at: NaiveTime::from_hms_opt(7, 30, 0).unwrap(),
                days: DaySet::WEEKDAYS
            }
        );
        assert_eq!(
            r[0].actions,
            vec![Action {
                target: Target::All,
                level: Level::Abs(80),
                fade_ms: 800
            }]
        );
        assert_eq!(
            r[1].trigger,
            Trigger::Sun {
                kind: SunKind::Sunset,
                offset_min: 30,
                days: DaySet::ALL
            }
        );
        assert_eq!(r[1].actions.len(), 2);
        assert!(r[1].actions.iter().all(|a| a.fade_ms == 600_000));
        assert_eq!(r[2].actions[1].level, Level::Rel(-20));
        assert_eq!(
            r[3].trigger,
            Trigger::Foreground {
                exe: "eldenring.exe".into()
            }
        );
        assert_eq!(r[4].trigger, Trigger::Unlock);
        assert_eq!(r[4].run, Some(RunSpec::new(r"C:\scripts\avisar.bat")));
        assert!(r[4].actions.is_empty());
        assert!(r.iter().all(|r| r.enabled));
    }

    #[test]
    fn ejemplo_perfiles() {
        let c = ok(default_config());
        assert_eq!(c.perfiles[0].nombre, "cine");
        assert_eq!(c.perfiles[1].nombre, "trabajo");
        assert_eq!(c.perfiles[1].acciones.len(), 2);
        assert_eq!(c.perfiles[0].acciones[0].fade_ms, 0);
    }

    #[test]
    fn config_vacia_usa_defaults() {
        let c = ok("");
        assert_eq!(c, Config::default());
        assert_eq!(c.atajos.subir, "Ctrl+Alt+Up");
    }

    #[test]
    fn niveles_validos() {
        assert_eq!(nivel_de("todos = 0"), Ok(Level::Abs(0)));
        assert_eq!(nivel_de("todos = 100"), Ok(Level::Abs(100)));
        assert_eq!(nivel_de("todos = 45"), Ok(Level::Abs(45)));
        assert_eq!(nivel_de("todos = \"+10\""), Ok(Level::Rel(10)));
        assert_eq!(nivel_de("todos = \"-10\""), Ok(Level::Rel(-10)));
        assert_eq!(nivel_de("p = \"-100\""), Ok(Level::Rel(-100)));
    }

    #[test]
    fn niveles_invalidos_con_posicion() {
        // Línea 6: `brillo = { todos = X }`; el valor empieza en la columna 20.
        for malo in [
            "101",
            "-1",
            "\"+\"",
            "\"-\"",
            "\"25:00\"",
            "\"+101\"",
            "\"10\"",
            "1.5",
            "true",
        ] {
            let e = nivel_de(&format!("todos = {malo}")).unwrap_err();
            assert_eq!(pos(&e), vec![(6, 20)], "valor {malo}: {e:?}");
        }
    }

    #[test]
    fn cuando_hora_valida_e_invalida() {
        assert_eq!(
            trigger_de("07:30"),
            Ok(Trigger::Time {
                at: NaiveTime::from_hms_opt(7, 30, 0).unwrap(),
                days: DaySet::ALL
            })
        );
        assert!(trigger_de("7:05").is_ok());
        assert!(trigger_de("23:59").is_ok());
        for malo in ["25:00", "24:00", "12:60", "12:5", "ab:cd", "7:30:00"] {
            let e = trigger_de(malo).unwrap_err();
            assert_eq!(pos(&e), vec![(3, 10)], "hora {malo}");
        }
        assert!(
            errores("[[regla]]\nnombre=\"a\"\ncuando=\"25:00\"\nejecutar=\"x\"\n")[0]
                .mensaje
                .contains("hora inválida")
        );
    }

    #[test]
    fn cuando_amanecer_atardecer_con_desfase() {
        let sol = |kind, offset_min| Trigger::Sun {
            kind,
            offset_min,
            days: DaySet::ALL,
        };
        assert_eq!(trigger_de("amanecer"), Ok(sol(SunKind::Sunrise, 0)));
        assert_eq!(trigger_de("amanecer-15"), Ok(sol(SunKind::Sunrise, -15)));
        assert_eq!(trigger_de("atardecer+30"), Ok(sol(SunKind::Sunset, 30)));
        assert_eq!(trigger_de("Atardecer + 5"), Ok(sol(SunKind::Sunset, 5)));
        for malo in ["atardecer+", "atardecer+x", "amanecer30", "atardecer+9999"] {
            assert!(trigger_de(malo).is_err(), "{malo}");
        }
    }

    #[test]
    fn cuando_eventos_app_y_atajo() {
        assert_eq!(trigger_de("inicio"), Ok(Trigger::Startup));
        assert_eq!(trigger_de("desbloqueo"), Ok(Trigger::Unlock));
        assert_eq!(trigger_de("reanudar"), Ok(Trigger::Resume));
        assert_eq!(trigger_de("cambio_monitores"), Ok(Trigger::DisplayChange));
        assert_eq!(
            trigger_de("app:eldenring.exe"),
            Ok(Trigger::Foreground {
                exe: "eldenring.exe".into()
            })
        );
        assert_eq!(
            trigger_de("foco:juego.exe"),
            Ok(Trigger::Foreground {
                exe: "juego.exe".into()
            })
        );
        assert_eq!(
            trigger_de("atajo:Ctrl+Alt+F5"),
            Ok(Trigger::Hotkey {
                combo: "Ctrl+Alt+F5".into()
            })
        );
        assert!(trigger_de("app:").is_err());
        assert!(trigger_de("mediodia").is_err());
        assert!(trigger_de("atajo:F5").is_err());
        assert!(trigger_de("atajo:Ctrl+Alt+").is_err());
        assert!(trigger_de("atajo:Ctrl+Hyper+K").is_err());
    }

    #[test]
    fn dias_validos() {
        let dias = |d: &str| {
            let t = format!(
                "[[regla]]\nnombre = \"r\"\ncuando = \"07:00\"\ndias = \"{d}\"\nejecutar = \"x\"\n"
            );
            parse(&t).map(|c| match c.reglas[0].trigger {
                Trigger::Time { days, .. } => days,
                _ => DaySet::NONE,
            })
        };
        assert_eq!(dias("todos"), Ok(DaySet::ALL));
        assert_eq!(dias("lun-vie"), Ok(DaySet::WEEKDAYS));
        assert_eq!(dias("sab-dom"), Ok(DaySet::WEEKEND));
        let lista = DaySet::NONE
            .with(chrono::Weekday::Mon)
            .with(chrono::Weekday::Wed)
            .with(chrono::Weekday::Fri);
        assert_eq!(dias("lun,mie,vie"), Ok(lista));
        assert_eq!(dias("lun, mié , vie"), Ok(lista));
    }

    #[test]
    fn dias_invalidos() {
        for malo in ["lunes-viernes", "lun,xyz", "", "lun,,vie", "lun-mie"] {
            let t = format!(
                "[[regla]]\nnombre = \"r\"\ncuando = \"07:00\"\ndias = \"{malo}\"\nejecutar = \"x\"\n"
            );
            let e = errores(&t);
            assert_eq!(pos(&e), vec![(4, 8)], "dias {malo:?}");
            assert!(e[0].mensaje.contains("día inválido"));
        }
    }

    #[test]
    fn dias_en_regla_de_evento_es_error() {
        let t = "[[regla]]\nnombre = \"r\"\ncuando = \"inicio\"\ndias = \"lun-vie\"\nejecutar = \"x\"\n";
        assert_eq!(pos(&errores(t)), vec![(4, 8)]);
    }

    #[test]
    fn fade_ms_regla_y_defecto() {
        let t = "[general]\nfade_ms = 500\n[[regla]]\nnombre = \"a\"\ncuando = \"inicio\"\nbrillo = { todos = 5 }\n[[regla]]\nnombre = \"b\"\ncuando = \"inicio\"\nfade_ms = 0\nbrillo = { todos = 5 }\n";
        let c = ok(t);
        assert_eq!(c.reglas[0].actions[0].fade_ms, 500);
        assert_eq!(c.reglas[1].actions[0].fade_ms, 0);
    }

    #[test]
    fn fade_ms_invalido() {
        let t = "[[regla]]\nnombre = \"a\"\ncuando = \"inicio\"\nfade_ms = -5\nbrillo = { todos = 5 }\n";
        assert_eq!(pos(&errores(t)), vec![(4, 11)]);
        let t = "[[regla]]\nnombre = \"a\"\ncuando = \"inicio\"\nfade_ms = \"rapido\"\nbrillo = { todos = 5 }\n";
        assert_eq!(pos(&errores(t)), vec![(4, 11)]);
    }

    #[test]
    fn error_alias_desconocido() {
        let t = "[monitores]\np = \"SAM-1-DP1\"\n[[regla]]\nnombre = \"r\"\ncuando = \"inicio\"\nbrillo = { p = 10, fantasma = 20 }\n";
        let e = errores(t);
        assert_eq!(pos(&e), vec![(6, 20)]);
        assert!(e[0].mensaje.contains("alias desconocido 'fantasma'"));
    }

    #[test]
    fn error_alias_desconocido_en_perfil() {
        let t = "[perfiles]\ncine = { todos = 20 }\nmalo = { nadie = 5 }\n";
        assert_eq!(pos(&errores(t)), vec![(3, 10)]);
    }

    #[test]
    fn destinos_por_numero_y_alias() {
        let c = ok(&con_brillo("1 = 10, p = 20, todos = 30"));
        let a = &c.reglas[0].actions;
        assert_eq!(a[0].target, Target::Index(1));
        assert_eq!(a[1].target, Target::Alias("p".into()));
        assert_eq!(a[2].target, Target::All);
        assert!(parse(&con_brillo("0 = 10")).is_err());
    }

    #[test]
    fn error_nombre_repetido() {
        let t = "[[regla]]\nnombre = \"a\"\ncuando = \"inicio\"\nejecutar = \"x\"\n\n[[regla]]\nnombre = \"a\"\ncuando = \"reanudar\"\nejecutar = \"x\"\n";
        let e = errores(t);
        assert_eq!(pos(&e), vec![(7, 10)]);
        assert!(e[0].mensaje.contains("repetido"));
    }

    #[test]
    fn error_valor_fuera_de_rango_en_linea_correcta() {
        let t = "[general]\nlatitud = -33.45\n\n[[regla]]\nnombre = \"a\"\ncuando = \"07:00\"\nbrillo = { todos = 101 }\n";
        assert_eq!(pos(&errores(t)), vec![(7, 20)]);
    }

    #[test]
    fn error_hora_invalida_en_linea_correcta() {
        let t =
            "# comentario\n[[regla]]\nnombre = \"a\"\ncuando   =   \"25:00\"\nejecutar = \"x\"\n";
        assert_eq!(pos(&errores(t)), vec![(4, 14)]);
    }

    #[test]
    fn error_atajos_mal_escritos() {
        let t = "[atajos]\nsubir = \"Ctrl+Alt+Up\"\nbajar = \"Ctrl++Down\"\n";
        let e = errores(t);
        assert_eq!(pos(&e), vec![(3, 9)]);
        assert!(e[0].mensaje.contains("atajo mal escrito"));
        let t = "[atajos]\nsubir = \"Up\"\n";
        assert_eq!(pos(&errores(t)), vec![(2, 9)]);
        let t = "[atajos]\nsubir = \"Ctrl+Alt+Arriba\"\n";
        assert_eq!(pos(&errores(t)), vec![(2, 9)]);
        let t = "[atajos]\nsubir = 5\n";
        assert_eq!(pos(&errores(t)), vec![(2, 9)]);
    }

    #[test]
    fn atajos_personalizados() {
        let c = ok("[atajos]\nsubir = \"Ctrl+Shift+PageUp\"\nbajar = \"win+alt+F12\"\n");
        assert_eq!(c.atajos.subir, "Ctrl+Shift+PageUp");
        assert_eq!(c.atajos.bajar, "win+alt+F12");
    }

    #[test]
    fn reune_todos_los_errores_con_su_linea() {
        let t = "\
[general]
paso = 0

[monitores]
p = \"SAM-1-DP1\"

[[regla]]
nombre = \"a\"
cuando = \"25:00\"
brillo = { todos = 101 }

[[regla]]
nombre = \"a\"
cuando = \"inicio\"
brillo = { zzz = 5 }
";
        let e = errores(t);
        assert_eq!(
            pos(&e),
            vec![(2, 8), (9, 10), (10, 20), (13, 10), (15, 12)],
            "{e:?}"
        );
    }

    #[test]
    fn config_con_tres_errores_reporta_los_tres() {
        let t = "[[regla]]\nnombre = \"a\"\ncuando = \"99:99\"\nbrillo = { todos = 200 }\n\n[[regla]]\nnombre = \"b\"\ncuando = \"inicio\"\ndias = \"xx\"\nbrillo = { todos = 5 }\n";
        assert_eq!(errores(t).len(), 3);
    }

    #[test]
    fn error_sintaxis_toml() {
        let e = errores("[general]\nlatitud = = 1\n");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].linea, 2);
        assert!(e[0].mensaje.starts_with("TOML inválido"));
    }

    #[test]
    fn error_claves_y_secciones_desconocidas() {
        let e = errores("[general]\nlatitude = 1\n[raro]\nx = 1\n[[regla]]\nnombre=\"a\"\ncuando=\"inicio\"\nejecutar=\"x\"\ncolor=1\n");
        assert_eq!(pos(&e), vec![(2, 1), (3, 2), (9, 1)]);
    }

    #[test]
    fn error_regla_incompleta() {
        // Sin nombre, sin cuando y sin acciones: los tres apuntan al [[regla]].
        let e = errores("\n[[regla]]\n");
        assert_eq!(pos(&e), vec![(2, 1), (2, 1), (2, 1)]);
        assert!(e.iter().any(|e| e.mensaje.contains("'nombre'")));
        assert!(e.iter().any(|e| e.mensaje.contains("'cuando'")));
        assert!(e.iter().any(|e| e.mensaje.contains("no hace nada")));
    }

    #[test]
    fn manual_override_formas() {
        let mo = |v: &str| {
            parse(&format!("[general]\nmanual_override = \"{v}\"\n"))
                .map(|c| c.general.manual_override)
        };
        assert_eq!(mo("nunca"), Ok(ManualOverride::Nunca));
        assert_eq!(
            mo("hasta_siguiente_regla"),
            Ok(ManualOverride::HastaSiguienteRegla)
        );
        assert_eq!(mo("minutos:60"), Ok(ManualOverride::Minutos(60)));
        for malo in ["minutos:0", "minutos:", "minutos:x", "siempre"] {
            assert_eq!(pos(&mo(malo).unwrap_err()), vec![(2, 19)], "{malo}");
        }
    }

    #[test]
    fn general_rangos() {
        assert!(parse("[general]\nlatitud = 91\n").is_err());
        assert!(parse("[general]\nlongitud = -181.5\n").is_err());
        assert!(parse("[general]\npaso = 101\n").is_err());
        assert!(parse("[general]\nfade_ms = \"x\"\n").is_err());
        let c = ok("[general]\nlatitud = -33\nlongitud = 20\npaso = 5\n");
        assert_eq!(c.general.latitud, -33.0);
        assert_eq!(c.general.paso, 5);
    }

    #[test]
    fn monitores_alias_reservado_e_id_invalido() {
        let e = errores(
            "[monitores]\ntodos = \"A-1-X\"\n2 = \"B\"\nok = \"con espacio\"\nvacio = \"\"\n",
        );
        assert_eq!(pos(&e), vec![(2, 1), (3, 1), (4, 6), (5, 9)]);
    }

    #[test]
    fn regla_desactivada_y_ejecutar() {
        let c = ok("[[regla]]\nnombre = \"a\"\ncuando = \"inicio\"\nactiva = false\nejecutar = \"x.bat /s\"\n");
        assert!(!c.reglas[0].enabled);
        assert_eq!(c.reglas[0].run, Some(RunSpec::new("x.bat /s")));
        assert!(parse("[[regla]]\nnombre = \"a\"\ncuando = \"inicio\"\nejecutar = 3\n").is_err());
        assert!(
            parse("[[regla]]\nnombre = \"a\"\ncuando = \"inicio\"\nejecutar = \"\"\n").is_err()
        );
    }

    #[test]
    fn columna_cuenta_caracteres_no_bytes() {
        // "ñ" ocupa 2 bytes: la columna debe contar caracteres.
        let t =
            "[[regla]]\nnombre = \"ñ\"\ncuando = \"inicio\"\nfade_ms = \"ñ\"\nejecutar = \"x\"\n";
        assert_eq!(pos(&errores(t)), vec![(4, 11)]);
        let t = "[monitores]\n\"ñandú\" = \"A B\"\n";
        assert_eq!(pos(&errores(t)), vec![(2, 11)]);
    }

    #[test]
    fn default_config_es_el_ejemplo_de_docs() {
        assert!(default_config().starts_with("[general]"));
        assert!(default_config().contains("[[regla]]"));
    }
}
