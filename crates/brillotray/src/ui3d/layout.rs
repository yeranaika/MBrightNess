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
// Reloj digital (T17) y botón "Eliminar".
const CLOCK_COL_W: i32 = 52;
const CLOCK_COLON_W: i32 = 14;
const CLOCK_ARROW_H: i32 = 22;
const CLOCK_DIGIT_H: i32 = 40;
const DELETE_W: i32 = 76;
/// Ancho del rótulo de color en "Apariencia".
/// Alto de las marcas (pin) que sobresalen sobre la franja de la línea temporal.
const TL_PIN_H: i32 = 16;
/// Alto de la franja de la línea temporal.
const TL_BAR_H: i32 = 22;
/// Alto de la fila de etiquetas de hora bajo la franja.
const TL_LABEL_H: i32 = 16;
/// Margen lateral de la franja (deja sitio a las etiquetas `00` y `24`).
const TL_SIDE: i32 = 10;
const THEME_LABEL_W: i32 = 88;
/// Lado mayor de la muestra de color.
const SWATCH_W: i32 = 32;
/// Ancho del campo hexadecimal.
const THEME_EDIT_W: i32 = 104;
/// Ancho del cuadro de confirmación (área cliente) y alto de su texto.
const CONFIRM_W: i32 = 360;
const CONFIRM_TEXT_H: i32 = 60;
const CONFIRM_BTN_W: i32 = 84;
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

/// Etiqueta y cuadro de texto de un campo del formulario.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FieldRects {
    /// Texto fijo a la izquierda.
    pub label: Rect,
    /// Cuadro de edición.
    pub edit: Rect,
}

/// Reloj digital HH:MM (T17): dígitos grandes con ↑/↓ por hora y por minuto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ClockRects {
    /// Rótulo ("Desde" / "Hasta").
    pub label: Rect,
    /// Botón ↑ de la hora.
    pub hour_up: Rect,
    /// Dígitos de la hora (también el cuadro que aparece con doble clic).
    pub hour: Rect,
    /// Botón ↓ de la hora.
    pub hour_down: Rect,
    /// Los dos puntos entre hora y minuto.
    pub colon: Rect,
    /// Botón ↑ del minuto.
    pub minute_up: Rect,
    /// Dígitos del minuto (también el cuadro que aparece con doble clic).
    pub minute: Rect,
    /// Botón ↓ del minuto.
    pub minute_down: Rect,
}

/// Una fila de la sección "Apariencia": rótulo, muestra de color, campo
/// hexadecimal y la línea (bajo la fila) donde sale el motivo del error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ThemeRowRects {
    /// Nombre del color.
    pub label: Rect,
    /// Cuadrado con el color actual.
    pub swatch: Rect,
    /// Campo `#RRGGBB`.
    pub edit: Rect,
    /// Línea de error.
    pub error: Rect,
}

/// Sección "Apariencia" (T20b) de la ventana de ajustes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppearanceRects {
    /// Línea separadora sobre la sección (alto de 1 px físico).
    pub separator: Rect,
    /// Título "Apariencia".
    pub title: Rect,
    /// Una fila por color, en el orden de `Tema::CLAVES`.
    pub rows: [ThemeRowRects; 6],
    /// Botón "Tema por defecto".
    pub reset: Rect,
    /// Botón "Guardar".
    pub save: Rect,
}

/// Rectángulos del cuadro de confirmación Sí/No (T20b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfirmLayout {
    /// Ancho del área cliente.
    pub width: i32,
    /// Alto del área cliente.
    pub height: i32,
    /// Texto de la pregunta.
    pub text: Rect,
    /// Botón "Sí".
    pub yes: Rect,
    /// Botón "No" (el predeterminado).
    pub no: Rect,
}

/// Rectángulos del formulario "Nueva regla" (solo en la ventana de ajustes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormRects {
    /// Línea separadora sobre el formulario (alto de 1 px físico).
    pub separator: Rect,
    /// Título "Nueva regla".
    pub title: Rect,
    /// Nombre de la regla.
    pub nombre: FieldRects,
    /// Reloj "desde".
    pub desde: ClockRects,
    /// Reloj "hasta".
    pub hasta: ClockRects,
    /// Brillo dentro del intervalo.
    pub brillo: FieldRects,
    /// Brillo fuera del intervalo.
    pub fuera: FieldRects,
    /// Días.
    pub dias: FieldRects,
    /// Botón "Crear".
    pub create: Rect,
    /// Mensaje de error o éxito.
    pub message: Rect,
}

/// Sección "Línea temporal" (T19): primera de la ventana de ajustes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineRects {
    /// Título "Línea temporal".
    pub title: Rect,
    /// Zona sensible al ratón: cabezas de las marcas, franja y etiquetas.
    pub canvas: Rect,
    /// Franja de 00:00 a 24:00 (las marcas sobresalen por arriba).
    pub track: Rect,
    /// Alto de las marcas sobre la franja.
    pub pin_h: i32,
    /// Fila de etiquetas de hora, bajo la franja.
    pub labels: Rect,
}

/// Casilla de una regla, su detalle y su botón "Eliminar" (ventana de ajustes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsRuleRects {
    /// Casilla con el nombre (activa/desactiva la regla).
    pub check: Rect,
    /// Botón "Eliminar", a la derecha de la casilla.
    pub delete: Rect,
    /// Línea de detalle bajo la casilla.
    pub detail: Rect,
}

/// Disposición de la ventana de ajustes (T17): solo automatizaciones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsLayout {
    /// Ancho del área cliente.
    pub width: i32,
    /// Alto del área cliente.
    pub height: i32,
    /// Línea temporal de 00:00 a 24:00 (T19), arriba de todo.
    pub timeline: TimelineRects,
    /// Título "Automatizaciones".
    pub title: Rect,
    /// Aviso "No hay automatizaciones" (solo sin reglas).
    pub empty: Option<Rect>,
    /// Una entrada por regla listada.
    pub rules: Vec<SettingsRuleRects>,
    /// Línea "+N reglas más" cuando la lista se recorta.
    pub more: Option<Rect>,
    /// Sección "Apariencia" (T20b): entre la lista y el formulario.
    pub appearance: AppearanceRects,
    /// Formulario "Nueva regla".
    pub form: FormRects,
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
    PanelLayout {
        width,
        height: bottom + s(PAD),
        rows,
        check,
        auto,
        settings,
    }
}

/// Disposición de la ventana de ajustes (T17): lista de automatizaciones con
/// su botón "Eliminar" y, debajo, el formulario "Nueva regla" con relojes.
/// No lleva monitores, sliders ni controles del motor.
pub fn settings_layout(dpi: u32, rules: usize, rules_hidden: usize) -> SettingsLayout {
    let s = |v: i32| scale(v, dpi);
    let inner_w = s(WIDTH - 2 * PAD);
    let line = |y: i32, h: i32| Rect::from_size(s(PAD), y, inner_w, h);
    let (timeline, y) = timeline_rects(dpi, s(PAD));
    let mut y = y + s(SECTION_GAP);
    let title = line(y, s(LABEL_H));
    y += s(LABEL_H) + s(CHECK_GAP);
    let mut empty = None;
    let mut list = Vec::with_capacity(rules);
    let mut more = None;
    if rules == 0 {
        empty = Some(line(y, s(LABEL_H)));
        y += s(LABEL_H);
    } else {
        let del_w = s(DELETE_W);
        let indent = s(20);
        for _ in 0..rules {
            let check = Rect::from_size(s(PAD), y, inner_w - del_w - s(BTN_GAP), s(CHECK_H));
            let delete = Rect::from_size(s(PAD) + inner_w - del_w, y, del_w, s(CHECK_H));
            let detail = Rect::from_size(
                s(PAD) + indent,
                y + s(CHECK_H),
                inner_w - indent,
                s(DETAIL_H),
            );
            list.push(SettingsRuleRects {
                check,
                delete,
                detail,
            });
            y += s(CHECK_H) + s(DETAIL_H) + s(RULE_GAP);
        }
        if rules_hidden > 0 {
            more = Some(line(y, s(LABEL_H)));
            y += s(LABEL_H);
        } else {
            y -= s(RULE_GAP);
        }
    }
    let (appearance, y) = appearance_rects(dpi, y);
    let (form, bottom) = form_rects(dpi, y);
    SettingsLayout {
        width: s(WIDTH),
        height: bottom + s(PAD),
        timeline,
        title,
        empty,
        rules: list,
        more,
        appearance,
        form,
    }
}

/// Coloca la línea temporal a partir de `top`; devuelve los rectángulos y el
/// borde inferior.
fn timeline_rects(dpi: u32, top: i32) -> (TimelineRects, i32) {
    let s = |v: i32| scale(v, dpi);
    let inner_w = s(WIDTH - 2 * PAD);
    let mut y = top;
    let title = Rect::from_size(s(PAD), y, inner_w, s(LABEL_H));
    y += s(LABEL_H) + s(CHECK_GAP);
    let canvas_top = y;
    let track = Rect::from_size(
        s(PAD) + s(TL_SIDE),
        y + s(TL_PIN_H),
        inner_w - 2 * s(TL_SIDE),
        s(TL_BAR_H),
    );
    let labels = Rect::from_size(s(PAD), track.bottom, inner_w, s(TL_LABEL_H));
    let canvas = Rect {
        left: s(PAD),
        top: canvas_top,
        right: s(PAD) + inner_w,
        bottom: labels.bottom,
    };
    (
        TimelineRects {
            title,
            canvas,
            track,
            pin_h: s(TL_PIN_H),
            labels,
        },
        canvas.bottom,
    )
}

/// Coloca la sección "Apariencia" a partir de `top`; devuelve los
/// rectángulos y el borde inferior.
fn appearance_rects(dpi: u32, top: i32) -> (AppearanceRects, i32) {
    let s = |v: i32| scale(v, dpi);
    let inner_w = s(WIDTH - 2 * PAD);
    let mut y = top + s(SECTION_GAP);
    let separator = Rect::from_size(s(PAD), y, inner_w, 1);
    y += 1 + s(CHECK_GAP);
    let title = Rect::from_size(s(PAD), y, inner_w, s(LABEL_H));
    y += s(LABEL_H) + s(CHECK_GAP);
    let label_w = s(THEME_LABEL_W);
    let swatch_w = s(SWATCH_W);
    let gap = s(BTN_GAP);
    let mut rows = [ThemeRowRects::default(); 6];
    for row in &mut rows {
        let edit_x = s(PAD) + label_w + swatch_w + gap;
        *row = ThemeRowRects {
            label: Rect::from_size(s(PAD), y + s(2), label_w, s(LABEL_H)),
            swatch: Rect::from_size(s(PAD) + label_w, y, swatch_w, s(FORM_EDIT_H)),
            edit: Rect::from_size(
                edit_x,
                y,
                (s(PAD) + inner_w - edit_x).min(s(THEME_EDIT_W)),
                s(FORM_EDIT_H),
            ),
            error: Rect::from_size(
                s(PAD) + label_w,
                y + s(FORM_EDIT_H),
                inner_w - label_w,
                s(DETAIL_H),
            ),
        };
        y += s(FORM_EDIT_H) + s(DETAIL_H);
    }
    y += s(CHECK_GAP);
    let half = (inner_w - gap) / 2;
    let reset = Rect::from_size(s(PAD), y, half, s(BTN_H));
    let save = Rect::from_size(s(PAD) + half + gap, y, inner_w - half - gap, s(BTN_H));
    y += s(BTN_H);
    (
        AppearanceRects {
            separator,
            title,
            rows,
            reset,
            save,
        },
        y,
    )
}

/// Disposición del cuadro de confirmación Sí/No a `dpi`.
pub fn confirm_layout(dpi: u32) -> ConfirmLayout {
    let s = |v: i32| scale(v, dpi);
    let inner_w = s(CONFIRM_W - 2 * PAD);
    let text = Rect::from_size(s(PAD), s(PAD), inner_w, s(CONFIRM_TEXT_H));
    let y = text.bottom + s(SECTION_GAP);
    let bw = s(CONFIRM_BTN_W);
    let no = Rect::from_size(s(PAD) + inner_w - bw, y, bw, s(BTN_H));
    let yes = Rect::from_size(no.left - s(BTN_GAP) - bw, y, bw, s(BTN_H));
    ConfirmLayout {
        width: s(CONFIRM_W),
        height: y + s(BTN_H) + s(PAD),
        text,
        yes,
        no,
    }
}

/// Un reloj digital de ancho `w` con su esquina superior izquierda en `(x, y)`.
/// Devuelve los rectángulos y el borde inferior.
fn clock_rects(dpi: u32, x: i32, y: i32, w: i32) -> (ClockRects, i32) {
    let s = |v: i32| scale(v, dpi);
    let col_w = s(CLOCK_COL_W);
    let colon_w = s(CLOCK_COLON_W);
    let total = 2 * col_w + colon_w;
    let x0 = x + ((w - total) / 2).max(0);
    let label = Rect::from_size(x, y, w, s(LABEL_H));
    let up_y = y + s(LABEL_H);
    let digit_y = up_y + s(CLOCK_ARROW_H) + s(CHECK_GAP);
    let down_y = digit_y + s(CLOCK_DIGIT_H) + s(CHECK_GAP);
    let min_x = x0 + col_w + colon_w;
    let rects = ClockRects {
        label,
        hour_up: Rect::from_size(x0, up_y, col_w, s(CLOCK_ARROW_H)),
        hour: Rect::from_size(x0, digit_y, col_w, s(CLOCK_DIGIT_H)),
        hour_down: Rect::from_size(x0, down_y, col_w, s(CLOCK_ARROW_H)),
        colon: Rect::from_size(x0 + col_w, digit_y, colon_w, s(CLOCK_DIGIT_H)),
        minute_up: Rect::from_size(min_x, up_y, col_w, s(CLOCK_ARROW_H)),
        minute: Rect::from_size(min_x, digit_y, col_w, s(CLOCK_DIGIT_H)),
        minute_down: Rect::from_size(min_x, down_y, col_w, s(CLOCK_ARROW_H)),
    };
    (rects, down_y + s(CLOCK_ARROW_H))
}

/// Coloca el formulario "Nueva regla" a partir de `top`; devuelve los
/// rectángulos y el borde inferior.
fn form_rects(dpi: u32, top: i32) -> (FormRects, i32) {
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
    // Un campo ocupando `w` píxeles desde `x`.
    let field = |x: i32, y: i32, w: i32| FieldRects {
        label: Rect::from_size(x, y + s(2), label_w, s(LABEL_H)),
        edit: Rect::from_size(x + label_w, y, w - label_w, s(FORM_EDIT_H)),
    };
    let step = s(FORM_EDIT_H) + s(CHECK_GAP);
    let nombre = field(s(PAD), y, inner_w);
    y += step;
    // Desde | hasta: dos relojes lado a lado.
    let (desde, clock_bottom) = clock_rects(dpi, s(PAD), y, half);
    let (hasta, _) = clock_rects(dpi, s(PAD) + half + gap, y, inner_w - half - gap);
    y = clock_bottom + s(CHECK_GAP);
    let brillo = field(s(PAD), y, half);
    let fuera = field(s(PAD) + half + gap, y, inner_w - half - gap);
    y += step;
    let dias = field(s(PAD), y, inner_w);
    y += step + s(CHECK_GAP);
    let create = Rect::from_size(s(PAD), y, inner_w, s(BTN_H));
    y += s(BTN_H) + s(CHECK_GAP);
    let message = Rect::from_size(s(PAD), y, inner_w, FORM_MSG_LINES * s(LABEL_H));
    y += FORM_MSG_LINES * s(LABEL_H);
    (
        FormRects {
            separator,
            title,
            nombre,
            desde,
            hasta,
            brillo,
            fuera,
            dias,
            create,
            message,
        },
        y,
    )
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

/// IDs de los controles hijos (T17). Viven aquí, sin Windows, para poder
/// comprobar en cualquier sistema que la ventana de Ajustes no reutiliza los
/// del panel emergente (monitores, pausa, perfiles).
pub mod ids {
    /// Casilla "Mover juntos" (solo panel emergente).
    pub const CHECK: usize = 100;
    /// Botón Pausar/Reanudar (solo panel emergente).
    pub const PAUSE: usize = 101;
    /// Botón "Aplicar ahora" (solo panel emergente).
    pub const APPLY: usize = 102;
    /// Botón "Ajustes" (solo panel emergente).
    pub const SETTINGS: usize = 103;
    /// Un slider por monitor: `SLIDER_BASE + i` (solo panel emergente).
    pub const SLIDER_BASE: usize = 200;
    /// Un botón por perfil: `PROFILE_BASE + i` (solo panel emergente).
    pub const PROFILE_BASE: usize = 300;
    /// Casilla de cada regla: `RULE_BASE + i`.
    pub const RULE_BASE: usize = 400;
    /// Botón "Eliminar" de cada regla: `DELETE_BASE + i`.
    pub const DELETE_BASE: usize = 420;
    /// Cuadro "Nombre" del formulario.
    pub const FORM_NOMBRE: usize = 500;
    /// Cuadro "Brillo %" del formulario.
    pub const FORM_BRILLO: usize = 501;
    /// Cuadro "Fuera %" del formulario.
    pub const FORM_FUERA: usize = 502;
    /// Cuadro "Días" del formulario.
    pub const FORM_DIAS: usize = 503;
    /// Botón "Crear" del formulario.
    pub const FORM_CREATE: usize = 510;
    /// Primer control del reloj "desde"; el de "hasta" va `CLOCK_STRIDE` después.
    pub const CLOCK_BASE: usize = 520;
    /// Separación entre los IDs de un reloj y el siguiente.
    pub const CLOCK_STRIDE: usize = 20;
    /// Cantidad de relojes (desde, hasta).
    pub const CLOCKS: usize = 2;
    /// Parte del reloj: flecha ↑ de la hora.
    pub const CLK_HOUR_UP: usize = 0;
    /// Parte del reloj: flecha ↓ de la hora.
    pub const CLK_HOUR_DOWN: usize = 1;
    /// Parte del reloj: flecha ↑ del minuto.
    pub const CLK_MIN_UP: usize = 2;
    /// Parte del reloj: flecha ↓ del minuto.
    pub const CLK_MIN_DOWN: usize = 3;
    /// Parte del reloj: dígitos de la hora (doble clic para escribir).
    pub const CLK_HOUR: usize = 4;
    /// Parte del reloj: dígitos del minuto (doble clic para escribir).
    pub const CLK_MIN: usize = 5;
    /// Parte del reloj: cuadro de texto de la hora.
    pub const CLK_HOUR_EDIT: usize = 6;
    /// Parte del reloj: cuadro de texto del minuto.
    pub const CLK_MIN_EDIT: usize = 7;
    /// Cuántas partes tiene un reloj.
    pub const CLK_PARTS: usize = 8;
    /// Campo hexadecimal de cada color de "Apariencia": `THEME_EDIT_BASE + i`.
    pub const THEME_EDIT_BASE: usize = 600;
    /// Cantidad de colores de "Apariencia".
    pub const THEME_ROWS: usize = 6;
    /// Botón "Tema por defecto".
    pub const THEME_RESET: usize = 610;
    /// Botón "Guardar" de "Apariencia".
    pub const THEME_SAVE: usize = 611;

    /// ID de la `part` del reloj `which` (0 = desde, 1 = hasta).
    pub const fn clock_id(which: usize, part: usize) -> usize {
        CLOCK_BASE + which * CLOCK_STRIDE + part
    }

    /// Inversa de [`clock_id`]: `(reloj, parte)` si `id` es de un reloj.
    pub fn clock_part(id: usize) -> Option<(usize, usize)> {
        let rel = id.checked_sub(CLOCK_BASE)?;
        let (which, part) = (rel / CLOCK_STRIDE, rel % CLOCK_STRIDE);
        (which < CLOCKS && part < CLK_PARTS).then_some((which, part))
    }

    /// Todos los IDs de la ventana de Ajustes con `rules` reglas listadas:
    /// solo automatizaciones (casillas, eliminar, formulario y relojes).
    pub fn settings_ids(rules: usize) -> Vec<usize> {
        let mut v: Vec<usize> = (0..rules)
            .flat_map(|i| [RULE_BASE + i, DELETE_BASE + i])
            .collect();
        v.extend((0..THEME_ROWS).map(|i| THEME_EDIT_BASE + i));
        v.extend([THEME_RESET, THEME_SAVE]);
        v.extend([FORM_NOMBRE, FORM_BRILLO, FORM_FUERA, FORM_DIAS, FORM_CREATE]);
        for which in 0..CLOCKS {
            v.extend((0..CLK_PARTS).map(|p| clock_id(which, p)));
        }
        v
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

    fn clock_rects_list(c: &ClockRects) -> Vec<Rect> {
        vec![
            c.label,
            c.hour_up,
            c.hour,
            c.hour_down,
            c.colon,
            c.minute_up,
            c.minute,
            c.minute_down,
        ]
    }

    fn todos_settings(l: &SettingsLayout) -> Vec<Rect> {
        let mut v = vec![l.title];
        v.extend(l.empty);
        for r in &l.rules {
            v.extend([r.check, r.delete, r.detail]);
        }
        v.extend(l.more);
        let a = &l.appearance;
        v.extend([a.title, a.reset, a.save]);
        for r in &a.rows {
            v.extend([r.label, r.swatch, r.edit, r.error]);
        }
        let f = &l.form;
        v.extend([f.title, f.create, f.message]);
        for c in [&f.nombre, &f.brillo, &f.fuera, &f.dias] {
            v.extend([c.label, c.edit]);
        }
        v.extend(clock_rects_list(&f.desde));
        v.extend(clock_rects_list(&f.hasta));
        v
    }

    #[test]
    fn ajustes_sin_solapes_dentro_del_ancho_y_con_margen_a_100_125_150() {
        for dpi in [96u32, 120, 144, 192] {
            for (reglas, ocultas) in [(0, 0), (1, 0), (3, 0), (8, 4)] {
                let l = settings_layout(dpi, reglas, ocultas);
                assert_eq!(l.width, scale(WIDTH, dpi));
                assert_eq!(l.rules.len(), reglas);
                assert_eq!(l.empty.is_some(), reglas == 0);
                assert_eq!(l.more.is_some(), ocultas > 0);
                let rects = todos_settings(&l);
                for r in &rects {
                    assert!(r.left >= 0 && r.right <= l.width, "ancho {r:?} {dpi}");
                    assert!(r.top >= 0 && r.bottom <= l.height - scale(PAD, dpi));
                    assert!(r.width() > 0 && r.height() > 0, "{r:?}");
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
                let f = &l.form;
                assert!(f.separator.top >= l.title.bottom);
                for r in &rects[1..] {
                    assert!(r.top >= l.title.bottom);
                }
                assert_eq!(
                    l.height - rects.iter().map(|r| r.bottom).max().unwrap_or(0),
                    scale(PAD, dpi)
                );
            }
        }
    }

    #[test]
    fn ajustes_es_mas_compacta_que_el_panel_con_el_formulario_viejo() {
        // Sin sliders ni estado del motor: crece solo con las reglas.
        let cero = settings_layout(96, 0, 0).height;
        let tres = settings_layout(96, 3, 0).height;
        assert!(tres > cero);
        assert_eq!(
            settings_layout(96, 4, 0).height - tres,
            CHECK_H + DETAIL_H + RULE_GAP
        );
    }

    #[test]
    fn el_boton_eliminar_esta_a_la_derecha_de_cada_casilla() {
        for dpi in [96u32, 144] {
            let l = settings_layout(dpi, 2, 0);
            for r in &l.rules {
                assert!(r.check.right <= r.delete.left);
                assert_eq!(r.check.top, r.delete.top);
                assert_eq!(r.delete.width(), scale(DELETE_W, dpi));
                assert_eq!(
                    r.delete.right,
                    scale(PAD, dpi) + scale(WIDTH - 2 * PAD, dpi)
                );
            }
        }
    }

    #[test]
    fn los_relojes_tienen_horas_a_la_izquierda_y_minutos_a_la_derecha() {
        let l = settings_layout(96, 1, 0);
        for c in [&l.form.desde, &l.form.hasta] {
            assert!(c.hour.right <= c.colon.left && c.colon.right <= c.minute.left);
            assert!(c.hour_up.bottom <= c.hour.top && c.hour.bottom <= c.hour_down.top);
            assert_eq!(c.hour_up.left, c.hour.left);
            assert_eq!(c.minute_down.left, c.minute.left);
        }
        assert!(l.form.desde.minute.right <= l.form.hasta.hour.left);
    }

    #[test]
    fn los_ids_de_ajustes_no_incluyen_monitores_ni_controles_del_panel() {
        let ids = ids::settings_ids(8);
        let mut unicos = ids.clone();
        unicos.sort_unstable();
        unicos.dedup();
        assert_eq!(unicos.len(), ids.len(), "IDs repetidos");
        for id in &ids {
            assert!(
                !(ids::SLIDER_BASE..ids::PROFILE_BASE + 100).contains(id),
                "{id}"
            );
            assert!(![ids::CHECK, ids::PAUSE, ids::APPLY, ids::SETTINGS].contains(id));
        }
        // Ni sliders de monitores, ni pausa, ni perfiles.
        assert!(ids.iter().all(|i| *i >= ids::RULE_BASE));
        assert_eq!(
            ids::settings_ids(0).len(),
            ids::THEME_ROWS + 2 + 5 + ids::CLOCKS * ids::CLK_PARTS
        );
    }

    #[test]
    fn apariencia_va_entre_la_lista_y_nueva_regla_con_seis_filas_ordenadas() {
        for dpi in [96u32, 120, 144, 192] {
            for (reglas, ocultas) in [(0, 0), (3, 0), (8, 4)] {
                let l = settings_layout(dpi, reglas, ocultas);
                let a = &l.appearance;
                let ultimo_de_lista = l
                    .more
                    .map(|r| r.bottom)
                    .or_else(|| l.rules.last().map(|r| r.detail.bottom))
                    .or_else(|| l.empty.map(|r| r.bottom))
                    .unwrap_or(l.title.bottom);
                assert!(a.separator.top >= ultimo_de_lista);
                assert!(a.title.top > a.separator.bottom);
                assert!(a.rows[0].edit.top >= a.title.bottom);
                for par in a.rows.windows(2) {
                    // Cada fila deja su línea de error antes de la siguiente.
                    assert!(par[0].error.bottom <= par[1].edit.top);
                    assert!(par[0].error.top >= par[0].edit.bottom);
                }
                for r in &a.rows {
                    assert!(r.swatch.right <= r.edit.left);
                    assert!(r.label.right <= r.swatch.left);
                    assert_eq!(r.swatch.top, r.edit.top);
                    assert!(r.edit.right <= scale(WIDTH - PAD, dpi));
                }
                assert!(a.rows[5].error.bottom <= a.reset.top);
                assert!(a.reset.right <= a.save.left);
                assert_eq!(a.reset.top, a.save.top);
                // Y el formulario queda debajo.
                assert!(l.form.separator.top >= a.reset.bottom);
            }
        }
    }

    #[test]
    fn el_cuadro_de_confirmacion_cabe_y_no_se_solapa() {
        for dpi in [96u32, 120, 144, 192] {
            let c = confirm_layout(dpi);
            assert_eq!(c.width, scale(CONFIRM_W, dpi));
            for r in [c.text, c.yes, c.no] {
                assert!(r.left >= 0 && r.right <= c.width);
                assert!(r.top >= 0 && r.bottom <= c.height);
            }
            assert!(c.text.bottom <= c.yes.top);
            assert!(c.yes.right <= c.no.left);
            assert_eq!(c.yes.top, c.no.top);
            assert_eq!(c.no.right, c.width - scale(PAD, dpi));
        }
    }

    #[test]
    fn los_ids_de_apariencia_no_chocan_con_relojes_ni_reglas() {
        let ids = ids::settings_ids(20);
        let mut unicos = ids.clone();
        unicos.sort_unstable();
        unicos.dedup();
        assert_eq!(unicos.len(), ids.len());
        assert!(ids::THEME_EDIT_BASE > ids::clock_id(ids::CLOCKS, 0));
    }

    #[test]
    fn los_ids_de_reloj_van_y_vuelven() {
        for which in 0..ids::CLOCKS {
            for part in 0..ids::CLK_PARTS {
                assert_eq!(
                    ids::clock_part(ids::clock_id(which, part)),
                    Some((which, part))
                );
            }
        }
        assert_eq!(ids::clock_part(ids::FORM_CREATE), None);
        assert_eq!(ids::clock_part(ids::CLOCK_BASE - 1), None);
        assert_eq!(ids::clock_part(ids::clock_id(0, ids::CLK_PARTS)), None);
        assert_eq!(ids::clock_part(ids::clock_id(ids::CLOCKS, 0)), None);
    }
}
