//! Geometría del panel: escala por DPI (RNF-11) y posición junto a la
//! bandeja respetando la barra de tareas (RF-06). Todo en píxeles físicos:
//! el proceso es PerMonitorV2, así que Windows no escala nada por su cuenta
//! y cada medida de diseño (en píxeles a 96 DPI) se multiplica por `dpi / 96`.

/// DPI de referencia (100 %).
pub const BASE_DPI: u32 = 96;

/// Rectángulo en píxeles de pantalla (mismo significado que `RECT`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    /// Borde izquierdo.
    pub left: i32,
    /// Borde superior.
    pub top: i32,
    /// Borde derecho (exclusivo).
    pub right: i32,
    /// Borde inferior (exclusivo).
    pub bottom: i32,
}

impl Rect {
    /// Crea un rectángulo desde esquina y tamaño.
    pub fn from_size(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }

    /// Ancho.
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    /// Alto.
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// Lado de la pantalla donde está la barra de tareas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarEdge {
    /// Abajo (por defecto de Windows).
    Bottom,
    /// Arriba.
    Top,
    /// Izquierda.
    Left,
    /// Derecha.
    Right,
}

/// Escala `px` (a 96 DPI) al `dpi` dado, redondeando al más cercano.
pub fn scale(px: i32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { BASE_DPI } else { dpi } as i64;
    let v = px as i64 * dpi;
    let half = (BASE_DPI / 2) as i64;
    (if v >= 0 {
        (v + half) / 96
    } else {
        (v - half) / 96
    }) as i32
}

// Medidas de diseño a 96 DPI.
const WIDTH: i32 = 320;
const PAD: i32 = 16;
const LABEL_H: i32 = 20;
const SLIDER_H: i32 = 32;
const ROW_GAP: i32 = 12;
const CHECK_GAP: i32 = 4;
const CHECK_H: i32 = 24;
const PERCENT_W: i32 = 84;
/// Margen entre el panel y el borde de la zona de trabajo.
const EDGE_GAP: i32 = 8;
// Sección "Automatización" (T13).
const SECTION_GAP: i32 = 12;
const BTN_H: i32 = 28;
const BTN_GAP: i32 = 6;
const DETAIL_H: i32 = 18;
const RULE_GAP: i32 = 4;
// Formulario "Nueva regla" (T15).
const FORM_LABEL_W: i32 = 74;
const FORM_EDIT_H: i32 = 24;
/// Líneas de alto del mensaje de error/éxito.
const FORM_MSG_LINES: i32 = 3;
/// Botones de perfil por fila.
pub const PROFILES_PER_ROW: usize = 3;

/// Rectángulos (relativos al panel) de una fila.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowRects {
    /// Nombre del monitor.
    pub label: Rect,
    /// Porcentaje (alineado a la derecha).
    pub percent: Rect,
    /// Trackbar.
    pub slider: Rect,
}

/// Cuánto contenido lleva la sección "Automatización".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct AutoSpec {
    /// Botones de perfil (0 = la fila no aparece).
    pub profiles: usize,
    /// Reglas listadas (0 = no hay lista).
    pub rules: usize,
    /// Reglas que no caben en la lista (agrega una línea "+N más").
    pub rules_hidden: usize,
}

/// Casilla de una regla y su segunda línea (disparador y brillo).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleRects {
    /// Casilla con el nombre de la regla.
    pub check: Rect,
    /// Línea de detalle, indentada bajo la casilla.
    pub detail: Rect,
}

/// Rectángulos de la sección "Automatización" (relativos al panel).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoRects {
    /// Línea separadora sobre la sección (alto de 1 px físico).
    pub separator: Rect,
    /// Título "Automatización".
    pub title: Rect,
    /// Estado (`Activa` / `En pausa` / `Override manual`).
    pub status: Rect,
    /// Regla vigente (dos líneas de alto).
    pub current: Rect,
    /// Próxima activación con cuenta regresiva.
    pub next: Rect,
    /// Botón `Pausar` / `Reanudar`.
    pub pause: Rect,
    /// Botón `Aplicar ahora`.
    pub apply: Rect,
    /// Título "Perfiles" (solo si hay perfiles).
    pub profiles_caption: Option<Rect>,
    /// Un botón por perfil.
    pub profiles: Vec<Rect>,
    /// Título "Reglas" (solo si hay reglas).
    pub rules_caption: Option<Rect>,
    /// Una entrada por regla listada.
    pub rules: Vec<RuleRects>,
    /// Línea "+N reglas más" cuando la lista se recorta.
    pub more: Option<Rect>,
}

/// Campos del formulario "Nueva regla" (T15), en orden de tabulación.
pub const FORM_FIELDS: usize = 6;

/// Etiqueta y cuadro de texto de un campo del formulario.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FieldRects {
    /// Texto fijo a la izquierda.
    pub label: Rect,
    /// Cuadro de edición.
    pub edit: Rect,
}

/// Rectángulos del formulario "Nueva regla" (solo en la ventana de ajustes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormRects {
    /// Línea separadora sobre el formulario (alto de 1 px físico).
    pub separator: Rect,
    /// Título "Nueva regla".
    pub title: Rect,
    /// Nombre, desde, hasta, brillo, brillo fuera, días.
    pub fields: [FieldRects; FORM_FIELDS],
    /// Botón "Crear".
    pub create: Rect,
    /// Mensaje de error o éxito (dos líneas).
    pub message: Rect,
}

/// Disposición completa del panel a un DPI dado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelLayout {
    /// Ancho total.
    pub width: i32,
    /// Alto total.
    pub height: i32,
    /// Una entrada por fila (al menos una, para el mensaje "sin monitores").
    pub rows: Vec<RowRects>,
    /// Casilla "Mover juntos".
    pub check: Rect,
    /// Sección "Automatización" (`None` si no se pidió).
    pub auto: Option<AutoRects>,
    /// Botón "Ajustes" al pie (solo en el panel emergente, T14).
    pub settings: Option<Rect>,
    /// Formulario "Nueva regla" (solo en la ventana de ajustes, T15).
    pub form: Option<FormRects>,
}

/// Calcula la disposición para `row_count` monitores a `dpi`, sin la sección
/// de automatización.
///
/// Con 0 monitores se reserva una fila para el aviso "sin monitores".
pub fn panel_layout(row_count: usize, dpi: u32) -> PanelLayout {
    panel_layout_with(row_count, dpi, None)
}

/// Como [`panel_layout`], con la sección "Automatización" debajo de los
/// controles de brillo cuando `auto` es `Some`.
pub fn panel_layout_with(row_count: usize, dpi: u32, auto: Option<AutoSpec>) -> PanelLayout {
    panel_layout_full(row_count, dpi, auto, false)
}

/// Como [`panel_layout_with`]; con `settings_button` agrega al pie un botón
/// "Ajustes" de ancho completo (el panel emergente lo usa, la ventana no).
pub fn panel_layout_full(
    row_count: usize,
    dpi: u32,
    auto: Option<AutoSpec>,
    settings_button: bool,
) -> PanelLayout {
    panel_layout_form(row_count, dpi, auto, settings_button, false)
}

/// Como [`panel_layout_full`]; con `form` agrega al pie el formulario
/// "Nueva regla" (la ventana de ajustes lo usa, el panel emergente no).
pub fn panel_layout_form(
    row_count: usize,
    dpi: u32,
    auto: Option<AutoSpec>,
    settings_button: bool,
    form: bool,
) -> PanelLayout {
    let s = |v: i32| scale(v, dpi);
    let slots = row_count.max(1);
    let width = s(WIDTH);
    let inner_w = s(WIDTH - 2 * PAD);
    let mut y = s(PAD);
    let mut rows = Vec::with_capacity(slots);
    for _ in 0..slots {
        let label = Rect::from_size(s(PAD), y, inner_w - s(PERCENT_W), s(LABEL_H));
        let percent = Rect::from_size(s(PAD) + inner_w - s(PERCENT_W), y, s(PERCENT_W), s(LABEL_H));
        let slider = Rect::from_size(s(PAD), y + s(LABEL_H), inner_w, s(SLIDER_H));
        rows.push(RowRects {
            label,
            percent,
            slider,
        });
        y += s(LABEL_H) + s(SLIDER_H) + s(ROW_GAP);
    }
    y += s(CHECK_GAP);
    let check = Rect::from_size(s(PAD), y, inner_w, s(CHECK_H));
    let mut bottom = y + s(CHECK_H);
    let auto = auto.map(|spec| {
        let rects = auto_rects(spec, dpi, bottom);
        bottom = rects.bottom;
        rects.rects
    });
    let settings = settings_button.then(|| {
        let r = Rect::from_size(s(PAD), bottom + s(SECTION_GAP), inner_w, s(BTN_H));
        bottom = r.bottom;
        r
    });
    let form = form.then(|| {
        let f = form_rects(dpi, bottom);
        bottom = f.bottom;
        f.rects
    });
    PanelLayout {
        width,
        height: bottom + s(PAD),
        rows,
        check,
        auto,
        settings,
        form,
    }
}

struct FormBuilt {
    rects: FormRects,
    bottom: i32,
}

/// Coloca el formulario "Nueva regla" a partir de `top`.
fn form_rects(dpi: u32, top: i32) -> FormBuilt {
    let s = |v: i32| scale(v, dpi);
    let inner_w = s(WIDTH - 2 * PAD);
    let mut y = top + s(SECTION_GAP);
    let separator = Rect::from_size(s(PAD), y, inner_w, 1);
    y += 1 + s(CHECK_GAP);
    let title = Rect::from_size(s(PAD), y, inner_w, s(LABEL_H));
    y += s(LABEL_H) + s(CHECK_GAP);
    let label_w = s(FORM_LABEL_W);
    let gap = s(BTN_GAP);
    let half = (inner_w - gap) / 2;
    let mut fields = [FieldRects::default(); FORM_FIELDS];
    // Un campo ocupando `w` píxeles desde `x`.
    let field = |x: i32, y: i32, w: i32| FieldRects {
        label: Rect::from_size(x, y + s(2), label_w, s(LABEL_H)),
        edit: Rect::from_size(x + label_w, y, w - label_w, s(FORM_EDIT_H)),
    };
    let step = s(FORM_EDIT_H) + s(CHECK_GAP);
    // Nombre; desde | hasta; brillo | fuera; días.
    fields[0] = field(s(PAD), y, inner_w);
    fields[1] = field(s(PAD), y + step, half);
    fields[2] = field(s(PAD) + half + gap, y + step, inner_w - half - gap);
    fields[3] = field(s(PAD), y + 2 * step, half);
    fields[4] = field(s(PAD) + half + gap, y + 2 * step, inner_w - half - gap);
    fields[5] = field(s(PAD), y + 3 * step, inner_w);
    y += 4 * step;
    y += s(CHECK_GAP);
    let create = Rect::from_size(s(PAD), y, inner_w, s(BTN_H));
    y += s(BTN_H) + s(CHECK_GAP);
    let message = Rect::from_size(s(PAD), y, inner_w, FORM_MSG_LINES * s(LABEL_H));
    y += FORM_MSG_LINES * s(LABEL_H);
    FormBuilt {
        rects: FormRects {
            separator,
            title,
            fields,
            create,
            message,
        },
        bottom: y,
    }
}

struct AutoBuilt {
    rects: AutoRects,
    bottom: i32,
}

/// Coloca la sección "Automatización" a partir de `top` (borde inferior de
/// "Mover juntos").
fn auto_rects(spec: AutoSpec, dpi: u32, top: i32) -> AutoBuilt {
    let s = |v: i32| scale(v, dpi);
    let inner_w = s(WIDTH - 2 * PAD);
    let line = |y: i32, h: i32| Rect::from_size(s(PAD), y, inner_w, h);
    let mut y = top + s(SECTION_GAP);
    let separator = Rect::from_size(s(PAD), y, inner_w, 1);
    y += 1 + s(CHECK_GAP);
    let title = line(y, s(LABEL_H));
    y += s(LABEL_H);
    let status = line(y, s(LABEL_H));
    y += s(LABEL_H);
    let current = line(y, 2 * s(LABEL_H));
    y += 2 * s(LABEL_H);
    let next = line(y, s(LABEL_H));
    y += s(LABEL_H) + s(CHECK_GAP);
    let half = (inner_w - s(BTN_GAP)) / 2;
    let pause = Rect::from_size(s(PAD), y, half, s(BTN_H));
    let apply = Rect::from_size(
        s(PAD) + half + s(BTN_GAP),
        y,
        inner_w - half - s(BTN_GAP),
        s(BTN_H),
    );
    y += s(BTN_H);

    let mut profiles_caption = None;
    let mut profiles = Vec::with_capacity(spec.profiles);
    if spec.profiles > 0 {
        y += s(SECTION_GAP);
        profiles_caption = Some(line(y, s(LABEL_H)));
        y += s(LABEL_H);
        let per = PROFILES_PER_ROW as i32;
        let bw = (inner_w - (per - 1) * s(BTN_GAP)) / per;
        for i in 0..spec.profiles {
            let (row, col) = ((i / PROFILES_PER_ROW) as i32, (i % PROFILES_PER_ROW) as i32);
            profiles.push(Rect::from_size(
                s(PAD) + col * (bw + s(BTN_GAP)),
                y + row * (s(BTN_H) + s(BTN_GAP)),
                bw,
                s(BTN_H),
            ));
        }
        let rows = spec.profiles.div_ceil(PROFILES_PER_ROW) as i32;
        y += rows * s(BTN_H) + (rows - 1) * s(BTN_GAP);
    }

    let mut rules_caption = None;
    let mut rules = Vec::with_capacity(spec.rules);
    let mut more = None;
    if spec.rules > 0 {
        y += s(SECTION_GAP);
        rules_caption = Some(line(y, s(LABEL_H)));
        y += s(LABEL_H);
        for _ in 0..spec.rules {
            let check = line(y, s(CHECK_H));
            let indent = s(20);
            let detail = Rect::from_size(
                s(PAD) + indent,
                y + s(CHECK_H),
                inner_w - indent,
                s(DETAIL_H),
            );
            rules.push(RuleRects { check, detail });
            y += s(CHECK_H) + s(DETAIL_H) + s(RULE_GAP);
        }
        if spec.rules_hidden > 0 {
            more = Some(line(y, s(LABEL_H)));
            y += s(LABEL_H);
        } else {
            y -= s(RULE_GAP);
        }
    }
    AutoBuilt {
        rects: AutoRects {
            separator,
            title,
            status,
            current,
            next,
            pause,
            apply,
            profiles_caption,
            profiles,
            rules_caption,
            rules,
            more,
        },
        bottom: y,
    }
}

/// Deduce el lado de la barra de tareas comparando el monitor con su zona de
/// trabajo (la barra es lo que le falta). Sin diferencia → abajo.
pub fn detect_edge(monitor: Rect, work: Rect) -> TaskbarEdge {
    let top = work.top - monitor.top;
    let bottom = monitor.bottom - work.bottom;
    let left = work.left - monitor.left;
    let right = monitor.right - work.right;
    let max = top.max(bottom).max(left).max(right);
    if max <= 0 || bottom == max {
        TaskbarEdge::Bottom
    } else if top == max {
        TaskbarEdge::Top
    } else if left == max {
        TaskbarEdge::Left
    } else {
        TaskbarEdge::Right
    }
}

fn clamp_range(v: i32, min: i32, max: i32) -> i32 {
    if max < min {
        min
    } else {
        v.clamp(min, max)
    }
}

/// Esquina superior izquierda del panel de tamaño `size` junto al punto
/// `anchor` (el icono), pegado a la barra de tareas y dentro de `work`.
pub fn place_panel(
    size: (i32, i32),
    anchor: (i32, i32),
    edge: TaskbarEdge,
    work: Rect,
    dpi: u32,
) -> (i32, i32) {
    let (w, h) = size;
    let gap = scale(EDGE_GAP, dpi);
    let x_centered = clamp_range(anchor.0 - w / 2, work.left + gap, work.right - w - gap);
    let y_centered = clamp_range(anchor.1 - h / 2, work.top + gap, work.bottom - h - gap);
    match edge {
        TaskbarEdge::Bottom => (x_centered, work.bottom - h - gap),
        TaskbarEdge::Top => (x_centered, work.top + gap),
        TaskbarEdge::Left => (work.left + gap, y_centered),
        TaskbarEdge::Right => (work.right - w - gap, y_centered),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escala_a_100_125_y_150() {
        assert_eq!(scale(320, 96), 320);
        assert_eq!(scale(320, 120), 400);
        assert_eq!(scale(320, 144), 480);
        assert_eq!(scale(1, 144), 2); // 1,5 → 2
        assert_eq!(scale(0, 144), 0);
        assert_eq!(scale(10, 0), 10); // DPI inválido → 100 %
    }

    #[test]
    fn layout_escala_proporcional_y_sin_solapes() {
        for dpi in [96u32, 120, 144] {
            let l = panel_layout(2, dpi);
            assert_eq!(l.width, scale(WIDTH, dpi));
            assert_eq!(l.rows.len(), 2);
            let mut prev_bottom = 0;
            for r in &l.rows {
                assert!(r.label.top >= prev_bottom, "fila solapada a {dpi} DPI");
                assert_eq!(r.slider.top, r.label.bottom);
                assert_eq!(r.label.right, r.percent.left);
                assert!(r.percent.right <= l.width);
                prev_bottom = r.slider.bottom;
            }
            assert!(l.check.top >= prev_bottom);
            assert!(l.check.bottom < l.height);
            assert_eq!(l.height - l.check.bottom, scale(PAD, dpi));
        }
    }

    #[test]
    fn altura_crece_con_los_monitores() {
        let uno = panel_layout(1, 96).height;
        let dos = panel_layout(2, 96).height;
        assert!(dos > uno);
        assert_eq!(panel_layout(0, 96), panel_layout(1, 96));
        assert_eq!(dos - uno, LABEL_H + SLIDER_H + ROW_GAP);
    }

    fn spec(profiles: usize, rules: usize, rules_hidden: usize) -> Option<AutoSpec> {
        Some(AutoSpec {
            profiles,
            rules,
            rules_hidden,
        })
    }

    fn todos(a: &AutoRects) -> Vec<Rect> {
        let mut v = vec![a.title, a.status, a.current, a.next, a.pause, a.apply];
        v.extend(a.profiles_caption);
        v.extend(a.profiles.iter().copied());
        v.extend(a.rules_caption);
        for r in &a.rules {
            v.push(r.check);
            v.push(r.detail);
        }
        v.extend(a.more);
        v
    }

    #[test]
    fn sin_seccion_de_automatizacion_el_layout_no_cambia() {
        assert_eq!(panel_layout(2, 96), panel_layout_with(2, 96, None));
        assert!(panel_layout(2, 96).auto.is_none());
    }

    #[test]
    fn la_seccion_va_debajo_de_mover_juntos_sin_solapes_a_100_125_150() {
        for dpi in [96u32, 120, 144] {
            let base = panel_layout(2, dpi);
            let l = panel_layout_with(2, dpi, spec(4, 3, 2));
            let Some(a) = &l.auto else {
                panic!("falta la sección");
            };
            assert!(l.height > base.height);
            assert!(a.separator.top >= l.check.bottom, "a {dpi} DPI");
            let mut rects = todos(a);
            rects.sort_by_key(|r| (r.top, r.left));
            for r in &rects {
                assert!(r.top >= a.separator.bottom, "bajo el separador");
                assert!(r.left >= 0 && r.right <= l.width, "dentro del ancho");
                assert!(r.bottom <= l.height - scale(PAD, dpi), "dentro del alto");
                assert!(r.width() > 0 && r.height() > 0);
            }
            // Ningún par de controles se pisa.
            for (i, a1) in rects.iter().enumerate() {
                for b in &rects[i + 1..] {
                    let separados = a1.right <= b.left
                        || b.right <= a1.left
                        || a1.bottom <= b.top
                        || b.bottom <= a1.top;
                    assert!(separados, "{a1:?} pisa a {b:?} a {dpi} DPI");
                }
            }
            assert_eq!(
                l.height - rects.iter().map(|r| r.bottom).max().unwrap_or(0),
                scale(PAD, dpi)
            );
        }
    }

    #[test]
    fn la_seccion_no_se_solapa_con_los_sliders_con_cualquier_numero_de_monitores() {
        for dpi in [96u32, 120, 144, 192] {
            for monitores in 0..=4usize {
                for sp in [spec(0, 0, 0), spec(3, 8, 0), spec(12, 8, 4)] {
                    let l = panel_layout_with(monitores, dpi, sp);
                    let Some(a) = &l.auto else {
                        panic!("falta la sección");
                    };
                    let abajo_de_sliders = l
                        .rows
                        .iter()
                        .flat_map(|r| [r.label, r.percent, r.slider])
                        .map(|r| r.bottom)
                        .chain([l.check.bottom])
                        .max()
                        .unwrap_or(0);
                    assert!(
                        a.separator.top >= abajo_de_sliders,
                        "{monitores} mon a {dpi}"
                    );
                    for r in todos(a) {
                        assert!(r.top >= abajo_de_sliders);
                    }
                    // Agregar la sección solo alarga el panel; los sliders no se mueven.
                    let base = panel_layout(monitores, dpi);
                    assert_eq!(base.rows, l.rows);
                    assert_eq!(base.check, l.check);
                    assert!(l.height > base.height);
                    assert_eq!(base.width, l.width);
                }
            }
        }
    }

    #[test]
    fn sin_perfiles_la_fila_de_perfiles_no_aparece() {
        let sin = panel_layout_with(1, 96, spec(0, 2, 0));
        let con = panel_layout_with(1, 96, spec(3, 2, 0));
        let (Some(a_sin), Some(a_con)) = (&sin.auto, &con.auto) else {
            panic!("falta la sección");
        };
        assert!(a_sin.profiles_caption.is_none() && a_sin.profiles.is_empty());
        assert_eq!(a_con.profiles.len(), 3);
        assert!(a_con.profiles_caption.is_some());
        assert!(con.height > sin.height);
        // Tres botones caben en una fila; el cuarto abre otra.
        let uno_fila = panel_layout_with(1, 96, spec(3, 0, 0)).height;
        let dos_filas = panel_layout_with(1, 96, spec(4, 0, 0)).height;
        assert_eq!(dos_filas - uno_fila, BTN_H + BTN_GAP);
    }

    #[test]
    fn sin_reglas_no_hay_lista_y_con_recorte_hay_linea_de_mas() {
        let sin = panel_layout_with(1, 96, spec(0, 0, 0));
        let Some(a) = &sin.auto else {
            panic!("falta la sección");
        };
        assert!(a.rules_caption.is_none() && a.rules.is_empty() && a.more.is_none());
        let recortada = panel_layout_with(1, 96, spec(0, 2, 5));
        let completa = panel_layout_with(1, 96, spec(0, 2, 0));
        assert!(recortada.auto.as_ref().is_some_and(|a| a.more.is_some()));
        assert!(recortada.height > completa.height);
    }

    #[test]
    fn boton_ajustes_al_pie_solo_si_se_pide() {
        for dpi in [96, 144, 192] {
            let sin = panel_layout_with(2, dpi, spec(2, 3, 0));
            assert!(sin.settings.is_none());
            assert_eq!(sin, panel_layout_full(2, dpi, spec(2, 3, 0), false));
            let con = panel_layout_full(2, dpi, spec(2, 3, 0), true);
            let Some(b) = con.settings else {
                panic!("falta el botón Ajustes");
            };
            let last = con
                .auto
                .as_ref()
                .and_then(|a| a.rules.last())
                .map_or(0, |r| r.detail.bottom);
            assert!(b.top > last, "el botón va bajo la última regla");
            assert_eq!(b.height(), scale(BTN_H, dpi));
            assert_eq!(con.height - b.bottom, scale(PAD, dpi));
            assert!(con.height > sin.height);
            assert_eq!(b.width(), scale(WIDTH - 2 * PAD, dpi));
        }
        // Sin sección de automatización también cuelga del "Mover juntos".
        let l = panel_layout_full(1, 96, None, true);
        assert!(l.settings.is_some_and(|b| b.top > l.check.bottom));
    }

    #[test]
    fn detecta_la_barra_en_cada_lado() {
        let mon = Rect::from_size(0, 0, 1920, 1080);
        let b = Rect::from_size(0, 0, 1920, 1040);
        let t = Rect::from_size(0, 40, 1920, 1040);
        let l = Rect::from_size(60, 0, 1860, 1080);
        let r = Rect::from_size(0, 0, 1860, 1080);
        assert_eq!(detect_edge(mon, b), TaskbarEdge::Bottom);
        assert_eq!(detect_edge(mon, t), TaskbarEdge::Top);
        assert_eq!(detect_edge(mon, l), TaskbarEdge::Left);
        assert_eq!(detect_edge(mon, r), TaskbarEdge::Right);
        assert_eq!(detect_edge(mon, mon), TaskbarEdge::Bottom); // oculta
    }

    #[test]
    fn panel_pegado_a_cada_borde_y_dentro_de_la_zona() {
        let work = Rect::from_size(0, 0, 1920, 1040);
        let size = (320, 220);
        let gap = scale(EDGE_GAP, 96);
        // Bandeja abajo a la derecha: icono cerca de la esquina.
        let (x, y) = place_panel(size, (1880, 1060), TaskbarEdge::Bottom, work, 96);
        assert_eq!(y, 1040 - 220 - gap);
        assert_eq!(x, 1920 - 320 - gap); // se corre para no salirse
                                         // Barra arriba.
        let work_t = Rect::from_size(0, 40, 1920, 1040);
        let (x, y) = place_panel(size, (1000, 10), TaskbarEdge::Top, work_t, 96);
        assert_eq!((x, y), (1000 - 160, 40 + gap));
        // Barra a la izquierda.
        let work_l = Rect::from_size(60, 0, 1860, 1080);
        let (x, y) = place_panel(size, (20, 540), TaskbarEdge::Left, work_l, 96);
        assert_eq!((x, y), (60 + gap, 540 - 110));
        // Barra a la derecha, icono al borde de arriba.
        let work_r = Rect::from_size(0, 0, 1860, 1080);
        let (x, y) = place_panel(size, (1890, 0), TaskbarEdge::Right, work_r, 96);
        assert_eq!((x, y), (1860 - 320 - gap, gap));
    }

    #[test]
    fn panel_mas_grande_que_la_zona_no_entra_en_negativo() {
        let work = Rect::from_size(0, 0, 200, 100);
        let (x, y) = place_panel((320, 220), (100, 100), TaskbarEdge::Bottom, work, 96);
        assert_eq!(x, scale(EDGE_GAP, 96));
        assert!(y <= 100);
    }

    #[test]
    fn el_formulario_va_al_pie_sin_solapes_a_100_125_150() {
        for dpi in [96u32, 120, 144] {
            let sin = panel_layout_form(2, dpi, spec(2, 3, 0), false, false);
            let l = panel_layout_form(2, dpi, spec(2, 3, 0), false, true);
            assert!(sin.form.is_none());
            let Some(f) = &l.form else {
                panic!("falta el formulario");
            };
            assert!(l.height > sin.height);
            assert!(f.separator.top >= sin.height - scale(PAD, dpi), "{dpi} DPI");
            let mut rects = vec![f.title, f.create, f.message];
            for c in &f.fields {
                rects.push(c.label);
                rects.push(c.edit);
            }
            for r in &rects {
                assert!(r.top >= f.separator.bottom);
                assert!(r.left >= 0 && r.right <= l.width, "dentro del ancho");
                assert!(r.bottom <= l.height - scale(PAD, dpi), "dentro del alto");
                assert!(r.width() > 0 && r.height() > 0);
            }
            for (i, a1) in rects.iter().enumerate() {
                for b in &rects[i + 1..] {
                    let separados = a1.right <= b.left
                        || b.right <= a1.left
                        || a1.bottom <= b.top
                        || b.bottom <= a1.top;
                    assert!(separados, "{a1:?} pisa a {b:?} a {dpi} DPI");
                }
            }
        }
    }
}
