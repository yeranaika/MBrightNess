//! Lógica pura de la línea temporal de Ajustes (T19): una franja de
//! 00:00 a 24:00 con marcas (reglas de una sola hora) y bandas (par
//! `X` → `X (fuera)`). Sin Win32: el pintado y el ratón viven en `panel.rs`.
//!
//! Todo el tiempo se maneja en **minutos desde las 00:00** (`0..=1440`).
//!
//! * conversión tiempo ↔ x ([`minute_to_x`], [`x_to_minute`], [`snap`]);
//! * escala: [`ticks`] (una marca por hora, etiqueta cada 3 h);
//! * qué se dibuja: [`build_items`] y [`band_segments`] (cruce de medianoche);
//! * ratón: [`hit_test`] y [`drag_shape`] (arrastre con paso de 5 min);
//! * guardado: [`reescribir_cuando`] cambia solo la línea `cuando` de las
//!   reglas movidas, sin reformatear el resto de `config.toml`.

use brillo_core::config::parse;
use brillo_core::model::{Rule, Trigger};
use chrono::Timelike;

/// Minutos de un día (el extremo derecho de la línea: 24:00).
pub const DAY: u32 = 24 * 60;
/// Paso del arrastre y de la hora precargada.
pub const SNAP: u32 = 5;
/// Última hora que se puede escribir (23:55): 24:00 es 00:00 del día siguiente.
pub const LAST: u32 = DAY - SNAP;
/// Cada cuántas horas lleva etiqueta la escala.
pub const LABEL_EVERY: u32 = 3;
/// Sufijo del nombre de la regla que cierra una banda.
pub const OUT_SUFFIX: &str = " (fuera)";

/// Franja de la línea (píxeles del área cliente). Las marcas sobresalen por
/// arriba de `top`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Track {
    /// Borde izquierdo (00:00).
    pub left: i32,
    /// Borde derecho (24:00).
    pub right: i32,
    /// Borde superior de la franja.
    pub top: i32,
    /// Borde inferior de la franja.
    pub bottom: i32,
}

impl Track {
    /// Ancho de la franja (al menos 1 px).
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(1)
    }
}

/// Posición x de `minute` (se recorta a `0..=24:00`).
pub fn minute_to_x(t: &Track, minute: u32) -> i32 {
    let m = i64::from(minute.min(DAY));
    let w = i64::from(t.width());
    t.left + (m * w / i64::from(DAY)) as i32
}

/// Minuto bajo la posición `x` (redondeado; recortado a `0..=24:00`).
pub fn x_to_minute(t: &Track, x: i32) -> u32 {
    let dx = i64::from(x - t.left).clamp(0, i64::from(t.width()));
    let w = i64::from(t.width());
    ((dx * i64::from(DAY) + w / 2) / w) as u32
}

/// Redondea al múltiplo de 5 más cercano y lo deja en `0..=23:55`.
pub fn snap(minute: u32) -> u32 {
    (((minute + SNAP / 2) / SNAP) * SNAP).min(LAST)
}

/// `HH:MM`.
pub fn hhmm(minute: u32) -> String {
    let m = minute % DAY;
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// Interpreta `HH:MM` (el formato de `cuando`).
pub fn parse_hhmm(text: &str) -> Option<u32> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Una marca de la escala.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick {
    /// Hora, 0–24.
    pub hour: u32,
    /// Posición x.
    pub x: i32,
    /// `true` si lleva etiqueta (cada 3 h).
    pub labeled: bool,
}

/// Las 25 marcas de la escala: una por hora, con etiqueta cada 3 h.
pub fn ticks(t: &Track) -> Vec<Tick> {
    (0..=24)
        .map(|hour| Tick {
            hour,
            x: minute_to_x(t, hour * 60),
            labeled: hour % LABEL_EVERY == 0,
        })
        .collect()
}

/// Texto de la etiqueta de una hora: `00`, `03` … `24`.
pub fn tick_label(hour: u32) -> String {
    format!("{hour:02}")
}

/// Forma de un elemento de la línea.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Disparo único a `minute`.
    Pin {
        /// Hora del disparo.
        minute: u32,
    },
    /// Banda de `from` a `to`; si `from > to` cruza la medianoche.
    Band {
        /// Inicio (la regla `X`).
        from: u32,
        /// Fin (la regla `X (fuera)`).
        to: u32,
    },
}

/// La hora de `cuando` de una regla, si es de tipo `HH:MM`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleTime {
    /// Nombre de la regla.
    pub name: String,
    /// Minuto del día; `None` si su disparador no es una hora fija.
    pub minute: Option<u32>,
    /// `false` si el usuario la apagó.
    pub enabled: bool,
}

/// Horas de `cuando` de las reglas, en el orden del archivo.
pub fn rule_times(rules: &[Rule], is_enabled: impl Fn(&str) -> bool) -> Vec<RuleTime> {
    rules
        .iter()
        .map(|r| RuleTime {
            name: r.name.clone(),
            minute: match &r.trigger {
                Trigger::Time { at, .. } => Some(at.hour() * 60 + at.minute()),
                _ => None,
            },
            enabled: is_enabled(&r.name),
        })
        .collect()
}

/// Un elemento dibujado: una marca o una banda.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Forma y horas.
    pub shape: Shape,
    /// Nombre que se muestra (el de la regla de inicio).
    pub name: String,
    /// Índice (en el archivo) de la regla de la marca o de inicio de la banda.
    pub rule: usize,
    /// Índice de la regla `X (fuera)` que cierra la banda.
    pub end_rule: Option<usize>,
    /// `false` si la regla (o su inicio) está apagada.
    pub enabled: bool,
}

/// Arma los elementos: cada regla con hora fija es una marca, salvo el par
/// `X` + `X (fuera)` que forma una sola banda de la hora de `X` a la de
/// `X (fuera)`. Las reglas sin hora fija (sol, eventos…) no aparecen.
pub fn build_items(rules: &[RuleTime]) -> Vec<Item> {
    let find_out = |name: &str| {
        let out = format!("{name}{OUT_SUFFIX}");
        rules
            .iter()
            .position(|r| r.name == out && r.minute.is_some())
    };
    let is_paired_out = |name: &str| {
        name.strip_suffix(OUT_SUFFIX).is_some_and(|base| {
            rules
                .iter()
                .any(|r| r.name == base && r.minute.is_some() && find_out(base).is_some())
        })
    };
    let mut items = Vec::new();
    for (i, r) in rules.iter().enumerate() {
        let Some(minute) = r.minute else { continue };
        if is_paired_out(&r.name) {
            continue;
        }
        let end = find_out(&r.name);
        let shape = match end.and_then(|j| rules[j].minute) {
            Some(to) => Shape::Band { from: minute, to },
            None => Shape::Pin { minute },
        };
        items.push(Item {
            shape,
            name: r.name.clone(),
            rule: i,
            end_rule: end,
            enabled: r.enabled,
        });
    }
    items
}

/// Tramos rectos de una banda: uno si `from < to`; dos si cruza la medianoche
/// (`from > to`: `from..24:00` y `00:00..to`); ninguno si son iguales.
pub fn band_segments(from: u32, to: u32) -> Vec<(u32, u32)> {
    match from.cmp(&to) {
        std::cmp::Ordering::Less => vec![(from, to)],
        std::cmp::Ordering::Greater => vec![(from, DAY), (0, to)],
        std::cmp::Ordering::Equal => Vec::new(),
    }
}

/// Resultado de probar un punto contra la línea.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// Fuera de la zona de la línea.
    Outside,
    /// Sobre la barra pero sin ningún elemento.
    Empty,
    /// Sobre el elemento `items[i]`.
    Item(usize),
}

/// Qué hay en `(x, y)`. Las marcas ganan sobre las bandas; la zona de una
/// marca llega `pin_head` px por encima de la franja y `pin_tol` px a cada
/// lado. Entre marcas cercanas gana la más próxima.
pub fn hit_test(items: &[Item], t: &Track, x: i32, y: i32, pin_tol: i32, pin_head: i32) -> Hit {
    if x < t.left - pin_tol || x > t.right + pin_tol {
        return Hit::Outside;
    }
    let on_bar = y >= t.top && y <= t.bottom;
    let on_pin_zone = y >= t.top - pin_head && y <= t.bottom;
    if !on_pin_zone {
        return Hit::Outside;
    }
    let nearest_pin = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| match it.shape {
            Shape::Pin { minute } => {
                let d = (minute_to_x(t, minute) - x).abs();
                (d <= pin_tol).then_some((d, i))
            }
            Shape::Band { .. } => None,
        })
        .min();
    if let Some((_, i)) = nearest_pin {
        return Hit::Item(i);
    }
    if !on_bar {
        return Hit::Outside;
    }
    let m = x_to_minute(t, x);
    // La banda más reciente (la última del archivo) queda "encima".
    let band = items.iter().rposition(|it| match it.shape {
        Shape::Band { from, to } => band_segments(from, to)
            .iter()
            .any(|&(a, b)| m >= a && m <= b),
        Shape::Pin { .. } => false,
    });
    match band {
        Some(i) => Hit::Item(i),
        None if x >= t.left && x <= t.right => Hit::Empty,
        None => Hit::Outside,
    }
}

/// Forma resultante de arrastrar `shape`: el puntero fue agarrado en el minuto
/// `grab` y ahora está en `cur`.
///
/// * Marca: va a `cur` redondeado a 5 min (nunca pasa de 23:55).
/// * Banda: se desplaza `cur - grab` (redondeado a 5 min, con vuelta de
///   medianoche) y **conserva su duración**.
pub fn drag_shape(shape: Shape, grab: u32, cur: u32) -> Shape {
    match shape {
        Shape::Pin { .. } => Shape::Pin { minute: snap(cur) },
        Shape::Band { from, to } => {
            let day = DAY as i32;
            let dur = (to as i32 - from as i32).rem_euclid(day);
            let moved = from as i32 + cur as i32 - grab as i32;
            let step = SNAP as i32;
            let from2 = ((moved + step / 2).div_euclid(step) * step).rem_euclid(day);
            Shape::Band {
                from: from2 as u32,
                to: (from2 + dur).rem_euclid(day) as u32,
            }
        }
    }
}

/// Horas nuevas de `cuando` que implica `shape` para un elemento:
/// `(índice de regla, minuto)`.
pub fn shape_edits(item: &Item, shape: Shape) -> Vec<(usize, u32)> {
    match (shape, item.end_rule) {
        (Shape::Pin { minute }, _) => vec![(item.rule, minute)],
        (Shape::Band { from, to }, Some(end)) => vec![(item.rule, from), (end, to)],
        (Shape::Band { from, .. }, None) => vec![(item.rule, from)],
    }
}

/// Cambia `cuando = "HH:MM"` de las reglas indicadas (`(índice, minuto)`, el
/// índice es la posición de la regla en el archivo) y devuelve el texto nuevo.
///
/// Solo se reemplaza el texto entre comillas de cada `cuando`; el resto del
/// archivo (comentarios, orden, saltos de línea) queda igual. Si una regla no
/// tiene `cuando = "HH:MM"` o el resultado no parsea con las horas pedidas,
/// devuelve error y `toml_actual` no se toca.
pub fn reescribir_cuando(toml_actual: &str, cambios: &[(usize, u32)]) -> Result<String, String> {
    let actual = parse(toml_actual).map_err(|e| {
        let e: Vec<String> = e.iter().map(ToString::to_string).collect();
        format!("config.toml actual no es válida: {}", e.join("; "))
    })?;
    let lineas: Vec<&str> = toml_actual.split_inclusive('\n').collect();
    let es_regla = |l: &str| l.trim_start().starts_with("[[regla]]");
    let es_encabezado = |l: &str| l.trim_start().starts_with('[');
    if lineas.iter().filter(|l| es_regla(l)).count() != actual.reglas.len() {
        return Err("no se pudo ubicar cada bloque [[regla]] en config.toml".to_owned());
    }
    let mut nuevas: Vec<String> = lineas.iter().map(|l| (*l).to_owned()).collect();
    let mut k = 0;
    let mut i = 0;
    while i < lineas.len() {
        if !es_regla(lineas[i]) {
            i += 1;
            continue;
        }
        let mut fin = i + 1;
        while fin < lineas.len() && !es_encabezado(lineas[fin]) {
            fin += 1;
        }
        if let Some(&(_, minuto)) = cambios.iter().find(|(idx, _)| *idx == k) {
            if !matches!(actual.reglas[k].trigger, Trigger::Time { at: _, days: _ }) {
                return Err(format!(
                    "la regla '{}' no tiene una hora fija en 'cuando'",
                    actual.reglas[k].name
                ));
            }
            let linea = (i + 1..fin)
                .find(|&n| {
                    let t = lineas[n].trim_start();
                    t.strip_prefix("cuando")
                        .is_some_and(|r| r.trim_start().starts_with('='))
                })
                .ok_or_else(|| format!("la regla {} no tiene 'cuando'", k + 1))?;
            nuevas[linea] = reemplazar_valor(lineas[linea], &hhmm(minuto))
                .ok_or_else(|| format!("no se pudo editar el 'cuando' de la regla {}", k + 1))?;
        }
        k += 1;
        i = fin;
    }
    let nuevo: String = nuevas.concat();
    let cfg = parse(&nuevo).map_err(|e| {
        let e: Vec<String> = e.iter().map(ToString::to_string).collect();
        e.join("; ")
    })?;
    for &(idx, minuto) in cambios {
        let ok = cfg.reglas.get(idx).is_some_and(|r| {
            matches!(&r.trigger, Trigger::Time { at, .. } if at.hour() * 60 + at.minute() == minuto)
        });
        if !ok {
            return Err(format!(
                "la regla {} no quedó a las {} (¿su 'cuando' no es una hora fija?)",
                idx + 1,
                hhmm(minuto)
            ));
        }
    }
    Ok(nuevo)
}

/// En una línea `cuando = "..."`, cambia lo que hay entre las primeras comillas.
fn reemplazar_valor(linea: &str, valor: &str) -> Option<String> {
    let eq = linea.find('=')?;
    let abre = eq + 1 + linea[eq + 1..].find('"')?;
    let cierra = abre + 1 + linea[abre + 1..].find('"')?;
    Some(format!("{}{valor}{}", &linea[..=abre], &linea[cierra..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        Track {
            left: 100,
            right: 1540,
            top: 40,
            bottom: 60,
        }
    }

    fn rt(name: &str, minute: Option<u32>) -> RuleTime {
        RuleTime {
            name: name.to_owned(),
            minute,
            enabled: true,
        }
    }

    #[test]
    fn tiempo_y_x_son_inversos_en_los_extremos_y_en_cada_hora() {
        let t = track();
        assert_eq!(minute_to_x(&t, 0), 100);
        assert_eq!(minute_to_x(&t, DAY), 1540);
        assert_eq!(minute_to_x(&t, 12 * 60), 820);
        for hour in 0..=24 {
            assert_eq!(x_to_minute(&t, minute_to_x(&t, hour * 60)), hour * 60);
        }
        // Fuera de la franja se recorta.
        assert_eq!(x_to_minute(&t, -50), 0);
        assert_eq!(x_to_minute(&t, 9999), DAY);
        assert_eq!(minute_to_x(&t, DAY + 500), 1540);
    }

    #[test]
    fn con_ancho_cero_no_divide_por_cero() {
        let t = Track {
            left: 10,
            right: 10,
            top: 0,
            bottom: 5,
        };
        assert_eq!(x_to_minute(&t, 10), 0);
        assert_eq!(minute_to_x(&t, 600), 10);
    }

    #[test]
    fn el_redondeo_es_de_5_minutos_y_no_pasa_de_23_55() {
        assert_eq!(snap(0), 0);
        assert_eq!(snap(2), 0);
        assert_eq!(snap(3), 5);
        assert_eq!(snap(447), 445);
        assert_eq!(snap(448), 450);
        assert_eq!(snap(DAY), LAST);
        assert_eq!(snap(1438), LAST);
    }

    #[test]
    fn horas_ida_y_vuelta() {
        assert_eq!(hhmm(0), "00:00");
        assert_eq!(hhmm(450), "07:30");
        assert_eq!(hhmm(LAST), "23:55");
        assert_eq!(parse_hhmm("07:30"), Some(450));
        assert_eq!(parse_hhmm("7:05"), Some(425));
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("12:60"), None);
        assert_eq!(parse_hhmm("amanecer"), None);
    }

    #[test]
    fn la_escala_tiene_25_marcas_y_etiqueta_cada_3_horas() {
        let t = ticks(&track());
        assert_eq!(t.len(), 25);
        assert_eq!(t[0].x, 100);
        assert_eq!(t[24].x, 1540);
        let etiquetas: Vec<String> = t
            .iter()
            .filter(|k| k.labeled)
            .map(|k| tick_label(k.hour))
            .collect();
        assert_eq!(
            etiquetas,
            ["00", "03", "06", "09", "12", "15", "18", "21", "24"]
        );
        assert!(t.windows(2).all(|w| w[0].x < w[1].x));
    }

    #[test]
    fn una_regla_sola_es_marca_y_el_par_fuera_es_una_banda() {
        let reglas = [
            rt("Noche", Some(22 * 60)),
            rt("Despertar", Some(7 * 60)),
            rt("Noche (fuera)", Some(7 * 60 + 30)),
            rt("Al iniciar", None),
        ];
        let items = build_items(&reglas);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "Noche");
        assert_eq!(
            items[0].shape,
            Shape::Band {
                from: 22 * 60,
                to: 450
            }
        );
        assert_eq!((items[0].rule, items[0].end_rule), (0, Some(2)));
        assert_eq!(items[1].shape, Shape::Pin { minute: 420 });
        assert_eq!(items[1].end_rule, None);
    }

    #[test]
    fn un_fuera_sin_su_inicio_se_dibuja_como_marca() {
        let items = build_items(&[rt("X (fuera)", Some(600))]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].shape, Shape::Pin { minute: 600 });
    }

    #[test]
    fn la_banda_cruza_la_medianoche_en_dos_tramos() {
        assert_eq!(band_segments(8 * 60, 20 * 60), vec![(480, 1200)]);
        assert_eq!(band_segments(22 * 60, 6 * 60), vec![(1320, DAY), (0, 360)]);
        assert!(band_segments(300, 300).is_empty());
    }

    fn items_de_prueba() -> Vec<Item> {
        build_items(&[
            rt("Pin", Some(12 * 60)),
            rt("Banda", Some(22 * 60)),
            rt("Banda (fuera)", Some(6 * 60)),
        ])
    }

    #[test]
    fn el_clic_distingue_marca_banda_y_barra_vacia() {
        let t = track();
        let items = items_de_prueba();
        let pin_x = minute_to_x(&t, 12 * 60);
        // Marca: en la barra y en su cabeza (arriba de la franja).
        assert_eq!(hit_test(&items, &t, pin_x + 2, 50, 4, 14), Hit::Item(0));
        assert_eq!(hit_test(&items, &t, pin_x, 30, 4, 14), Hit::Item(0));
        // La cabeza solo existe sobre la marca.
        assert_eq!(hit_test(&items, &t, pin_x + 100, 30, 4, 14), Hit::Outside);
        // Banda partida: se puede agarrar en los dos extremos.
        assert_eq!(
            hit_test(&items, &t, minute_to_x(&t, 23 * 60), 50, 4, 14),
            Hit::Item(1)
        );
        assert_eq!(
            hit_test(&items, &t, minute_to_x(&t, 2 * 60), 50, 4, 14),
            Hit::Item(1)
        );
        // Entre la banda y la marca: vacío.
        assert_eq!(
            hit_test(&items, &t, minute_to_x(&t, 9 * 60), 50, 4, 14),
            Hit::Empty
        );
        // Debajo de la franja (etiquetas) y a los lados: fuera.
        assert_eq!(hit_test(&items, &t, 500, 70, 4, 14), Hit::Outside);
        assert_eq!(hit_test(&items, &t, 10, 50, 4, 14), Hit::Outside);
    }

    #[test]
    fn la_marca_gana_sobre_la_banda_y_entre_marcas_gana_la_mas_cercana() {
        let t = track();
        let items = build_items(&[
            rt("Banda", Some(8 * 60)),
            rt("Banda (fuera)", Some(20 * 60)),
            rt("A", Some(12 * 60)),
            rt("B", Some(12 * 60 + 5)),
        ]);
        let xa = minute_to_x(&t, 12 * 60);
        let xb = minute_to_x(&t, 12 * 60 + 5);
        assert!(xb > xa);
        assert_eq!(hit_test(&items, &t, xa, 50, 6, 14), Hit::Item(1));
        assert_eq!(hit_test(&items, &t, xb, 50, 6, 14), Hit::Item(2));
        // Lejos de las marcas, dentro de la banda.
        assert_eq!(
            hit_test(&items, &t, minute_to_x(&t, 9 * 60), 50, 6, 14),
            Hit::Item(0)
        );
    }

    #[test]
    fn arrastrar_una_marca_redondea_a_5_minutos_y_no_pasa_de_23_55() {
        let p = Shape::Pin { minute: 600 };
        assert_eq!(drag_shape(p, 600, 603), Shape::Pin { minute: 605 });
        assert_eq!(drag_shape(p, 600, 0), Shape::Pin { minute: 0 });
        assert_eq!(drag_shape(p, 600, DAY), Shape::Pin { minute: LAST });
    }

    #[test]
    fn arrastrar_una_banda_conserva_la_duracion_y_da_la_vuelta_a_medianoche() {
        let b = Shape::Band {
            from: 8 * 60,
            to: 20 * 60,
        };
        // +1 h.
        assert_eq!(
            drag_shape(b, 600, 660),
            Shape::Band {
                from: 9 * 60,
                to: 21 * 60
            }
        );
        // +5 h: el fin pasa de medianoche → la banda queda partida.
        assert_eq!(
            drag_shape(b, 600, 900),
            Shape::Band {
                from: 13 * 60,
                to: 60
            }
        );
        // Hacia atrás desde 00:30: el inicio da la vuelta.
        let c = Shape::Band { from: 30, to: 300 };
        assert_eq!(
            drag_shape(c, 100, 40),
            Shape::Band {
                from: DAY - 30,
                to: 240
            }
        );
        // Sin movimiento: igual.
        assert_eq!(drag_shape(b, 700, 701), b);
        // Redondeo del desplazamiento a 5 min.
        assert_eq!(
            drag_shape(b, 600, 603),
            Shape::Band {
                from: 8 * 60 + 5,
                to: 20 * 60 + 5
            }
        );
    }

    #[test]
    fn la_duracion_se_conserva_siempre() {
        let dur = |from: u32, to: u32| (to + DAY - from) % DAY;
        for (from, to) in [(480u32, 1200u32), (1320, 360), (0, 5), (1435, 0)] {
            for cur in (0..=DAY).step_by(37) {
                let Shape::Band { from: f, to: t } = drag_shape(Shape::Band { from, to }, 700, cur)
                else {
                    panic!("debe seguir siendo banda");
                };
                assert_eq!(dur(f, t), dur(from, to));
                assert_eq!(f % SNAP, 0);
                assert!(f < DAY && t < DAY);
            }
        }
    }

    const TOML: &str = "# mis reglas\n[general]\nfade_ms = 0\n\n[[regla]]\nnombre = \"Dia\"   # comentario\ncuando = \"08:00\"  # hora\nbrillo = { todos = 80 }\n\n[[regla]]\nnombre = \"Dia (fuera)\"\ncuando=\"20:00\"\nbrillo = { todos = 20 }\n\n[[regla]]\nnombre = \"Arranque\"\ncuando = \"inicio\"\nbrillo = { todos = 50 }\n";

    #[test]
    fn reescribe_solo_el_cuando_de_las_reglas_movidas() {
        let nuevo = reescribir_cuando(TOML, &[(0, 9 * 60 + 5), (1, 21 * 60)]).expect("válido");
        assert!(nuevo.contains("cuando = \"09:05\"  # hora"));
        assert!(nuevo.contains("cuando=\"21:00\""));
        assert!(nuevo.contains("nombre = \"Dia\"   # comentario"));
        assert!(nuevo.starts_with("# mis reglas\n"));
        // Todo lo demás, idéntico.
        let sin = |s: &str| s.replace("09:05", "08:00").replace("21:00", "20:00");
        assert_eq!(sin(&nuevo), TOML);
    }

    #[test]
    fn conserva_los_saltos_de_linea_crlf() {
        let crlf = TOML.replace('\n', "\r\n");
        let nuevo = reescribir_cuando(&crlf, &[(0, 600)]).expect("válido");
        assert!(nuevo.contains("cuando = \"10:00\"  # hora\r\n"));
        assert_eq!(nuevo.matches('\n').count(), nuevo.matches("\r\n").count());
    }

    #[test]
    fn rechaza_reglas_sin_hora_fija_o_inexistentes() {
        let e = reescribir_cuando(TOML, &[(2, 600)]).expect_err("'inicio' no es una hora");
        assert!(e.contains("hora fija"), "{e}");
        assert!(reescribir_cuando(TOML, &[(9, 600)]).is_err());
        assert!(reescribir_cuando("esto no [es toml", &[(0, 600)]).is_err());
    }

    #[test]
    fn rule_times_toma_solo_las_horas_fijas() {
        let cfg = parse(TOML).expect("válido");
        let v = rule_times(&cfg.reglas, |n| n != "Dia");
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].minute, Some(480));
        assert!(!v[0].enabled);
        assert_eq!(v[1].minute, Some(1200));
        assert_eq!(v[2].minute, None);
        let items = build_items(&v);
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].shape,
            Shape::Band {
                from: 480,
                to: 1200
            }
        );
        assert!(!items[0].enabled);
        assert_eq!(
            shape_edits(
                &items[0],
                Shape::Band {
                    from: 500,
                    to: 1220
                }
            ),
            vec![(0, 500), (1, 1220)]
        );
    }
}
