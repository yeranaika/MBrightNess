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
}

/// Calcula la disposición para `row_count` monitores a `dpi`.
///
/// Con 0 monitores se reserva una fila para el aviso "sin monitores".
pub fn panel_layout(row_count: usize, dpi: u32) -> PanelLayout {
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
    let height = y + s(CHECK_H) + s(PAD);
    PanelLayout {
        width,
        height,
        rows,
        check,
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
}
