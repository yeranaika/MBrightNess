//! Panel emergente sin bordes junto a la bandeja (RF-06): un `TRACKBAR_CLASS`
//! por monitor, su porcentaje y la casilla "Mover juntos". Solo Windows.
//!
//! T14: `build_window` también crea la ventana de ajustes independiente
//! (`WS_OVERLAPPEDWINDOW`), que se crea una vez y se oculta con la X.
//!
//! T17: la ventana de ajustes contiene SOLO automatizaciones: lista de reglas
//! (casilla + botón "Eliminar" con confirmación) y el formulario "Nueva regla"
//! con relojes digitales HH:MM. No tiene monitores, sliders ni timers: oculta
//! o en reposo no repinta nada. El timer de 1 s existe solo en el panel
//! emergente (cuenta regresiva) y muere con él.
//!
//! * El panel se crea al abrir y se destruye al cerrar: así toma el DPI y el
//!   tema vigentes cada vez (RNF-11, RNF-12) y en reposo no ocupa nada (RNF-02).
//! * Todas las medidas salen de `layout` en píxeles físicos (PerMonitorV2).
//! * Los cambios del slider pasan por `RowThrottles` (RF-07): máximo un
//!   `Event::Manual` cada 100 ms por monitor, y el valor final siempre sale.

use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use brillo_core::config::parse as parse_config;
use brillo_core::config::{Config, Tema};
use brillo_core::config_write::{borrar_regla, guardar_intervalo, ruta_respaldo, FormularioRegla};
use brillo_core::engine::Event;
use brillo_core::glue::disabled_path;
use brillo_core::ipc::{IpcRequest, IpcResponse};
use brillo_core::paths::default_config_path;
use chrono::Local;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    FrameRect, GetMonitorInfoW, GetStockObject, InvalidateRect, MonitorFromPoint, SelectObject,
    SetBkColor, SetBkMode, SetTextColor, DEFAULT_GUI_FONT, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows::Win32::UI::Controls::{
    SetWindowTheme, TBS_HORZ, TBS_NOTICKS, TB_ENDTRACK, TRACKBAR_CLASS,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, SystemParametersInfoForDpi, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetCapture, GetFocus, ReleaseCapture, SetCapture, SetFocus,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetParent, GetWindowRect,
    GetWindowTextW, IsChild, IsDialogMessageW, IsWindowVisible, KillTimer, LoadCursorW,
    MessageBoxW, PostMessageW, RegisterClassExW, SetForegroundWindow, SetTimer, SetWindowPos,
    SetWindowTextW, ShowWindow, BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX,
    BS_PUSHBUTTON, HMENU, IDC_ARROW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO, MSG,
    NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_RESTORE,
    SW_SHOW, WA_INACTIVE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_ERASEBKGND, WM_HSCROLL,
    WM_PAINT, WM_SETFONT, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_BORDER, WS_CHILD, WS_CLIPCHILDREN,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
};

use super::appearance::{self, Look, SaveOutcome, ROWS};
use super::auto_state::{
    build_view, profile_buttons, AutoConfig, EngineStatus, MAX_PROFILES_SHOWN, MAX_RULES_SHOWN,
};
use super::clock::ClockTime;
use super::confirm;
use super::layout::{
    detect_edge, ids, panel_layout_full, place_panel, settings_layout, AutoSpec, ClockRects,
    FieldRects, Rect as LRect, TimelineRects, BASE_DPI,
};
use super::model::PanelModel;
use super::skin::{self, is_dark, ButtonColors};
use super::theme::{system_theme, Rgb, Theme};
use super::throttle::RowThrottles;
use super::timeline::{self, Hit, Item, Shape, Track};
use super::tray::{self, with_state, WM_UI_CLOSE_PANEL, WM_UI_REBUILD_SETTINGS};
use super::window_state::{repaint_interval, WinCmd, WinEvent};

const TIMER_FLUSH: usize = 1;
/// Refresco de la cuenta regresiva (T13): solo en el panel emergente.
const TIMER_AUTO: usize = 2;
/// Espera máxima por el estado del motor al abrir (RNF-06: < 150 ms).
const STATUS_WAIT: Duration = Duration::from_millis(20);
/// `IDOK`: Enter dentro de un cuadro de texto (lo envía `IsDialogMessageW`).
const ID_OK: usize = 1;
/// `IDCANCEL`: Esc (lo envía `IsDialogMessageW`).
const ID_CANCEL: usize = 2;
/// Valor inicial del campo "Días".
const FORM_DEFAULT_DAYS: &str = "todos";
/// Largo máximo de los cuadros de texto del formulario.
const LIMIT_NOMBRE: usize = 60;
const LIMIT_PCT: usize = 4;
const LIMIT_DIAS: usize = 40;
/// Largo máximo de un campo de color (`#RRGGBB` con algo de holgura).
const LIMIT_COLOR: usize = 9;
/// Horas iniciales de los relojes (desde, hasta).
const CLOCK_DEFAULTS: [(u16, u16); ids::CLOCKS] = [(8, 0), (20, 0)];
/// Título de la ventana de ajustes.
const SETTINGS_TITLE: PCWSTR = w!("MBrightNess — Ajustes");
/// `WM_SIZE`: la ventana quedó minimizada.
const SIZE_MINIMIZED: usize = 1;

/// Cuál de las dos ventanas con el mismo contenido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Panel emergente junto a la bandeja (`WS_POPUP`).
    Popup,
    /// Ventana de ajustes independiente (`WS_OVERLAPPEDWINDOW`, T14).
    Settings,
}

pub(super) struct PanelState {
    hwnd: HWND,
    pub(super) model: PanelModel,
    pub(super) throttles: RowThrottles,
    sliders: Vec<HWND>,
    pct_labels: Vec<HWND>,
    /// Casilla "Mover juntos".
    /// (Nulo en la ventana de ajustes, que no lo tiene.)
    check: HWND,
    brush: HBRUSH,
    font: Option<HFONT>,
    /// Fuente grande de los dígitos de los relojes (solo ajustes).
    big_font: Option<HFONT>,
    /// Sección "Automatización" (T13).
    pub(super) auto: Option<AutoPanel>,
    /// Formulario "Nueva regla" (T15, solo en la ventana de ajustes).
    form: Option<FormCtl>,
    /// Sección "Apariencia" (T20, solo en la ventana de ajustes).
    appearance: Option<AppearanceCtl>,
    /// `[tema]` con el que se construyó la ventana.
    tema: Tema,
}

/// Controles de la sección "Apariencia": una fila por color de `[tema]`.
#[derive(Clone, Copy)]
struct AppearanceCtl {
    edits: [HWND; ROWS],
    swatches: [HWND; ROWS],
    errors: [HWND; ROWS],
    /// Modo de color de Windows al construir (decide qué es "por defecto").
    theme: Theme,
}

/// Controles del formulario "Nueva regla".
struct FormCtl {
    nombre: HWND,
    brillo: HWND,
    fuera: HWND,
    dias: HWND,
    /// Relojes "desde" y "hasta".
    clocks: [ClockCtl; ids::CLOCKS],
    /// Etiqueta de error/éxito.
    message: HWND,
}

/// Un reloj digital HH:MM (T17): su hora y los controles que la muestran.
struct ClockCtl {
    time: ClockTime,
    /// Dígitos de la hora y del minuto (texto grande).
    hour_h: HWND,
    minute_h: HWND,
    /// Cuadros que aparecen con doble clic para escribir.
    hour_edit: HWND,
    minute_edit: HWND,
    /// Parte que se está escribiendo (`CLK_HOUR` o `CLK_MIN`), si hay.
    editing: Option<usize>,
}

/// Las ventanas abiertas (panel y/o ajustes), para aplicar un cambio a ambas.
fn states<'a>(
    popup: &'a mut Option<PanelState>,
    settings: &'a mut Option<PanelState>,
) -> impl Iterator<Item = &'a mut PanelState> {
    popup.iter_mut().chain(settings.iter_mut())
}

/// Secciones "Automatización" de las ventanas abiertas.
fn autos<'a>(
    popup: &'a mut Option<PanelState>,
    settings: &'a mut Option<PanelState>,
) -> impl Iterator<Item = &'a mut AutoPanel> {
    states(popup, settings).filter_map(|p| p.auto.as_mut())
}

/// La ventana (panel o ajustes) cuyo `HWND` es `h`.
fn by_hwnd<'a>(
    popup: &'a mut Option<PanelState>,
    settings: &'a mut Option<PanelState>,
    h: HWND,
) -> Option<&'a mut PanelState> {
    states(popup, settings).find(|p| p.hwnd == h)
}

/// Casilla de una regla en la lista.
struct RuleCtl {
    name: String,
    check: HWND,
    /// Botón "Eliminar" (nulo en el panel emergente).
    delete: HWND,
    detail: HWND,
    enabled: bool,
}

/// Controles y estado de la sección "Automatización".
pub(super) struct AutoPanel {
    /// `true` si muestra estado del motor y cuenta regresiva (panel emergente);
    /// la ventana de ajustes solo lista reglas y no tiene timer.
    live: bool,
    cfg: AutoConfig,
    status: EngineStatus,
    /// Respuesta pendiente de `IpcRequest::Status` (no se espera bloqueando).
    pending: Option<Receiver<IpcResponse>>,
    /// Últimos textos escritos: solo se tocan los controles que cambian.
    shown: [String; 4],
    status_h: HWND,
    current_h: HWND,
    next_h: HWND,
    pause_h: HWND,
    rules: Vec<RuleCtl>,
}

/// Pide el estado al motor; la respuesta se recoge en el siguiente tick.
fn request_status(auto: &mut AutoPanel, events: &Sender<Event>) {
    let (tx, rx) = channel();
    auto.pending = events
        .send(Event::Ipc(IpcRequest::Status, tx))
        .ok()
        .map(|()| rx);
}

/// Recoge la respuesta pendiente, si ya llegó. Devuelve el estado nuevo.
fn poll_status(auto: &mut AutoPanel) -> Option<EngineStatus> {
    let rx = auto.pending.as_ref()?;
    match rx.try_recv() {
        Ok(resp) => {
            auto.pending = None;
            let st = EngineStatus::from_response(&resp)?;
            auto.status = st;
            Some(st)
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => None,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            auto.pending = None;
            None
        }
    }
}

/// Datos que las `wndproc` necesitan para pintar sin tocar el estado
/// principal (los controles piden color de forma síncrona mientras se les
/// cambia el texto, y en ese momento el estado puede estar prestado).
struct PaintInfo {
    brush: HBRUSH,
    text: u32,
    disabled: u32,
    background: u32,
    border: u32,
    /// Dibuja un marco de 1 px (solo el panel emergente).
    frame: bool,
    disabled_hwnds: Vec<isize>,
    host: isize,
    /// Líneas sobre las secciones "Automatización" y "Nueva regla".
    separators: Vec<RECT>,
    /// Colores de los botones dibujados a mano (T20).
    buttons: ButtonColors,
    /// Acento y los títulos que lo usan (solo si `[tema]` define `acento`).
    accent: u32,
    accent_hwnds: Vec<isize>,
    /// Color y etiquetas de los mensajes de error de "Apariencia".
    error: u32,
    error_hwnds: Vec<isize>,
    /// Muestras de color de "Apariencia": (control, color actual).
    swatches: Vec<(isize, Rgb)>,
}

thread_local! {
    /// Texto de éxito que la ventana de ajustes muestra al terminar de reconstruirse.
    static REBUILD_MESSAGE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Un `PaintInfo` por ventana (clave: su `HWND`).
    static PAINT: RefCell<Vec<(isize, PaintInfo)>> = const { RefCell::new(Vec::new()) };
}

/// Lee el `PaintInfo` de la ventana `win` sin fallar si está prestado.
fn paint_read<R>(win: isize, f: impl FnOnce(&PaintInfo) -> R) -> Option<R> {
    PAINT.with(|c| {
        let c = c.try_borrow().ok()?;
        c.iter().find(|(w, _)| *w == win).map(|(_, i)| f(i))
    })
}

// ── Línea temporal (T19): estado, pintado y ratón. La lógica está en `timeline`.

/// Colores de la línea temporal: todos salen de la paleta del tema (T20).
#[derive(Clone, Copy)]
struct TimelineColors {
    background: u32,
    /// Fondo de la franja.
    bar: u32,
    border: u32,
    text: u32,
    disabled: u32,
    accent: u32,
    /// Letras sobre el acento.
    on_accent: u32,
}

/// Arrastre en curso: la regla se mueve en pantalla y solo se guarda al soltar.
struct DragState {
    item: usize,
    /// Minuto donde se agarró el elemento.
    grab: u32,
    origin: Shape,
    preview: Shape,
}

/// Estado de la línea temporal de la ventana de ajustes (una sola).
struct TimelineState {
    hwnd: isize,
    rects: TimelineRects,
    items: Vec<Item>,
    /// Regla seleccionada (por nombre: sobrevive a reconstruir la ventana).
    selected: Option<String>,
    drag: Option<DragState>,
    font: Option<HFONT>,
    colors: TimelineColors,
}

thread_local! {
    static TIMELINE: RefCell<Option<TimelineState>> = const { RefCell::new(None) };
}

/// Ejecuta `f` sobre la línea temporal sin fallar si está prestada.
fn timeline_with<R>(f: impl FnOnce(&mut TimelineState) -> R) -> Option<R> {
    TIMELINE.with(|c| c.try_borrow_mut().ok()?.as_mut().map(f))
}

impl TimelineState {
    fn track(&self) -> Track {
        let r = &self.rects.track;
        Track {
            left: r.left,
            right: r.right,
            top: r.top,
            bottom: r.bottom,
        }
    }

    /// Tolerancia horizontal para agarrar una marca.
    fn pin_tol(&self) -> i32 {
        (self.rects.pin_h / 3).max(3)
    }

    /// Forma que se dibuja: la de la vista previa si se está arrastrando.
    fn shape_of(&self, i: usize) -> Shape {
        match &self.drag {
            Some(d) if d.item == i => d.preview,
            _ => self.items[i].shape,
        }
    }

    fn hit(&self, x: i32, y: i32) -> Hit {
        timeline::hit_test(
            &self.items,
            &self.track(),
            x,
            y,
            self.pin_tol(),
            self.rects.pin_h,
        )
    }
}

/// Repinta solo la zona de la línea temporal (sin borrar: el pintado la rellena).
fn timeline_invalidate(hwnd: isize, canvas: LRect) {
    let r = RECT {
        left: canvas.left,
        top: canvas.top,
        right: canvas.right,
        bottom: canvas.bottom,
    };
    // SAFETY: `hwnd` es la ventana de ajustes y `r` es local.
    unsafe {
        let _ = InvalidateRect(Some(HWND(hwnd as *mut _)), Some(&r), false);
    }
}

/// Rellena un rectángulo con un color.
///
/// # Safety
/// `hdc` debe ser un contexto de dispositivo válido durante la llamada.
unsafe fn fill(hdc: HDC, r: &RECT, color: u32) {
    // SAFETY: el pincel es local y se borra antes de salir.
    unsafe {
        let b = CreateSolidBrush(COLORREF(color));
        FillRect(hdc, r, b);
        let _ = DeleteObject(HGDIOBJ(b.0));
    }
}

/// Contorno de `thick` px alrededor de `r`.
///
/// # Safety
/// Igual que [`fill`].
unsafe fn outline(hdc: HDC, r: &RECT, color: u32, thick: i32) {
    // SAFETY: el pincel es local y se borra antes de salir.
    unsafe {
        let b = CreateSolidBrush(COLORREF(color));
        let mut r = *r;
        for _ in 0..thick {
            FrameRect(hdc, &r, b);
            r = RECT {
                left: r.left + 1,
                top: r.top + 1,
                right: r.right - 1,
                bottom: r.bottom - 1,
            };
        }
        let _ = DeleteObject(HGDIOBJ(b.0));
    }
}

/// Texto de una línea dentro de `r`.
///
/// # Safety
/// Igual que [`fill`].
unsafe fn text_in(hdc: HDC, text: &str, r: &RECT, color: u32, right: bool) {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    let mut r = *r;
    // SAFETY: `units` y `r` son locales.
    unsafe {
        SetTextColor(hdc, COLORREF(color));
        DrawTextW(
            hdc,
            &mut units,
            &mut r,
            DT_SINGLELINE
                | DT_VCENTER
                | DT_NOPREFIX
                | DT_END_ELLIPSIS
                | if right { DT_RIGHT } else { DT_LEFT },
        );
    }
}

/// Pinta la línea temporal: fondo, escala, bandas y marcas.
fn paint_timeline(hwnd: HWND, hdc: HDC) {
    TIMELINE.with(|c| {
        let Ok(c) = c.try_borrow() else { return };
        let Some(st) = c.as_ref().filter(|s| s.hwnd == hwnd.0 as isize) else {
            return;
        };
        let (col, tr, track) = (st.colors, st.rects, st.track());
        let rc = |l: i32, t: i32, r: i32, b: i32| RECT {
            left: l,
            top: t,
            right: r,
            bottom: b,
        };
        let unit = (tr.pin_h / 16).max(1);
        // SAFETY: `hdc` viene de BeginPaint; la fuente se restaura al final.
        unsafe {
            fill(
                hdc,
                &rc(
                    tr.canvas.left,
                    tr.canvas.top,
                    tr.canvas.right,
                    tr.canvas.bottom,
                ),
                col.background,
            );
            let bar = rc(track.left, track.top, track.right, track.bottom);
            fill(hdc, &bar, col.bar);
            SetBkMode(hdc, TRANSPARENT);
            let old = st.font.map(|f| SelectObject(hdc, HGDIOBJ(f.0)));

            // Escala: una marca corta por hora, etiqueta cada 3 h.
            let tick_h = (track.bottom - track.top) / 4;
            for t in timeline::ticks(&track) {
                let h = if t.labeled { tick_h * 2 } else { tick_h };
                let x0 = t.x.min(track.right - unit);
                fill(
                    hdc,
                    &rc(x0, track.bottom - h, x0 + unit, track.bottom),
                    col.border,
                );
                if t.labeled {
                    let lw = unit * 28;
                    let r = rc(t.x - lw / 2, tr.labels.top, t.x + lw / 2, tr.labels.bottom);
                    let label = timeline::tick_label(t.hour);
                    text_in(hdc, &label, &r, col.text, false);
                }
            }

            // Bandas (debajo de las marcas).
            for (i, it) in st.items.iter().enumerate() {
                let Shape::Band { from, to } = st.shape_of(i) else {
                    continue;
                };
                let selected = st.selected.as_deref() == Some(it.name.as_str());
                let fill_c = if it.enabled { col.accent } else { col.disabled };
                let segs = timeline::band_segments(from, to);
                for (n, &(a, b)) in segs.iter().enumerate() {
                    let r = rc(
                        timeline::minute_to_x(&track, a),
                        track.top,
                        timeline::minute_to_x(&track, b).max(timeline::minute_to_x(&track, a) + 1),
                        track.bottom,
                    );
                    fill(hdc, &r, fill_c);
                    if selected {
                        outline(hdc, &r, col.text, 2 * unit);
                    }
                    if n == 0 && r.right - r.left > unit * 24 {
                        let inner = rc(r.left + 4 * unit, r.top, r.right - 2 * unit, r.bottom);
                        text_in(hdc, &it.name, &inner, col.on_accent, false);
                    }
                }
            }

            // Marcas: cabeza arriba, tallo hasta la franja y nombre al costado.
            let head = tr.pin_h * 5 / 8;
            for (i, it) in st.items.iter().enumerate() {
                let Shape::Pin { minute } = st.shape_of(i) else {
                    continue;
                };
                let selected = st.selected.as_deref() == Some(it.name.as_str());
                let color = if it.enabled { col.accent } else { col.disabled };
                let x = timeline::minute_to_x(&track, minute);
                let stem = rc(x - unit, tr.canvas.top + head, x + unit + 1, track.bottom);
                fill(hdc, &stem, color);
                let top = tr.canvas.top;
                let head_r = rc(x - head / 2, top, x + head / 2 + 1, top + head);
                fill(hdc, &head_r, color);
                if selected {
                    outline(hdc, &head_r, col.text, unit);
                    fill(
                        hdc,
                        &rc(x - unit, top + head, x + unit + 1, track.bottom),
                        col.text,
                    );
                }
                // Nombre a la derecha de la cabeza (a la izquierda si no cabe).
                let room = unit * 90;
                let on_right = x + head / 2 + 2 * unit + room <= tr.canvas.right;
                let line = if on_right {
                    rc(
                        x + head / 2 + 2 * unit,
                        top,
                        x + head / 2 + 2 * unit + room,
                        top + head,
                    )
                } else {
                    rc(
                        x - head / 2 - 2 * unit - room,
                        top,
                        x - head / 2 - 2 * unit,
                        top + head,
                    )
                };
                let name_c = if it.enabled { col.text } else { col.disabled };
                text_in(hdc, &it.name, &line, name_c, !on_right);
            }

            outline(hdc, &bar, col.border, 1);
            if let Some(old) = old {
                SelectObject(hdc, old);
            }
        }
    });
}

/// Coordenadas del cliente en `lparam` (con signo: el ratón capturado puede
/// salirse de la ventana).
fn mouse_xy(lparam: LPARAM) -> (i32, i32) {
    let v = lparam.0 as u32;
    (
        i32::from(v as u16 as i16),
        i32::from((v >> 16) as u16 as i16),
    )
}

/// `WM_LBUTTONDOWN`: agarra una marca/banda (y la selecciona) o, sobre la
/// barra vacía, abre "Nueva regla" con esa hora.
fn on_timeline_down(hwnd: HWND, lparam: LPARAM) {
    let (x, y) = mouse_xy(lparam);
    // Resultado: (canvas, hubo cambio visible, qué hacer fuera del borrow).
    enum Next {
        None,
        Grab(usize),
        Prefill(u32),
    }
    let out = timeline_with(|st| {
        if st.hwnd != hwnd.0 as isize {
            return None;
        }
        let track = st.track();
        let before = st.selected.clone();
        let next = match st.hit(x, y) {
            Hit::Item(i) => {
                st.selected = Some(st.items[i].name.clone());
                let shape = st.items[i].shape;
                st.drag = Some(DragState {
                    item: i,
                    grab: timeline::x_to_minute(&track, x),
                    origin: shape,
                    preview: shape,
                });
                Next::Grab(st.items[i].rule)
            }
            Hit::Empty => {
                st.selected = None;
                Next::Prefill(timeline::snap(timeline::x_to_minute(&track, x)))
            }
            Hit::Outside => {
                st.selected = None;
                Next::None
            }
        };
        Some((st.rects.canvas, before != st.selected, next))
    })
    .flatten();
    let Some((canvas, changed, next)) = out else {
        return;
    };
    if changed {
        timeline_invalidate(hwnd.0 as isize, canvas);
    }
    match next {
        Next::None => {}
        Next::Grab(rule) => {
            // SAFETY: `hwnd` es la ventana de ajustes; el ratón queda capturado
            // hasta soltar el botón.
            unsafe {
                SetCapture(hwnd);
            }
            // El botón "Eliminar" de esa regla recibe el foco: Espacio/Enter
            // lo pulsan (con su confirmación de siempre).
            let del = with_state(|s| {
                let r = s.settings.as_ref()?.auto.as_ref()?.rules.get(rule)?;
                Some(r.delete)
            })
            .flatten();
            if let Some(d) = del.filter(|d| !d.0.is_null()) {
                // SAFETY: `d` es un botón vivo de la ventana de ajustes.
                unsafe {
                    let _ = SetFocus(Some(d));
                }
            }
        }
        Next::Prefill(minute) => prefill_form(minute),
    }
}

/// Click en la barra vacía: el reloj "Desde" del formulario toma esa hora y el
/// foco pasa al nombre, listo para escribir.
fn prefill_form(minute: u32) {
    let Some(time) = ClockTime::new((minute / 60) as u16, (minute % 60) as u16) else {
        return;
    };
    finish_any_edit(true);
    let shown = with_clock(0, |c| {
        let old = c.time;
        c.time = time;
        (old, c.hour_h, c.minute_h)
    });
    if let Some((old, hour_h, minute_h)) = shown {
        if old.hour() != time.hour() {
            set_text(hour_h, &time.hour_text());
        }
        if old.minute() != time.minute() {
            set_text(minute_h, &time.minute_text());
        }
    }
    let nombre = with_state(|s| s.settings.as_ref()?.form.as_ref().map(|f| f.nombre)).flatten();
    if let Some(h) = nombre {
        set_form_message(&format!("Hora precargada: {}.", timeline::hhmm(minute)));
        // SAFETY: `h` es el cuadro "Nombre", vivo mientras exista la ventana.
        unsafe {
            let _ = SetFocus(Some(h));
        }
    }
}

/// `WM_MOUSEMOVE`: con un arrastre en curso mueve la vista previa; repinta
/// solo si la forma cambió (los pasos son de 5 min, no cada píxel).
fn on_timeline_move(hwnd: HWND, lparam: LPARAM) {
    let (x, _) = mouse_xy(lparam);
    let canvas = timeline_with(|st| {
        if st.hwnd != hwnd.0 as isize {
            return None;
        }
        let track = st.track();
        let cur = timeline::x_to_minute(&track, x);
        let d = st.drag.as_mut()?;
        let next = timeline::drag_shape(d.origin, d.grab, cur);
        if next == d.preview {
            return None;
        }
        d.preview = next;
        Some(st.rects.canvas)
    })
    .flatten();
    if let Some(canvas) = canvas {
        timeline_invalidate(hwnd.0 as isize, canvas);
    }
}

/// `WM_LBUTTONUP`: suelta el elemento; si cambió, escribe `config.toml`.
fn on_timeline_up(hwnd: HWND) {
    let done = timeline_with(|st| {
        if st.hwnd != hwnd.0 as isize {
            return None;
        }
        let d = st.drag.take()?;
        let it = st.items.get(d.item)?;
        let moved = d.preview != d.origin;
        let edits = timeline::shape_edits(it, d.preview);
        Some((it.name.clone(), moved, edits, d.preview, st.rects.canvas))
    })
    .flatten();
    // SAFETY: solo se suelta la captura que tomó `on_timeline_down`.
    unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
    let Some((name, moved, edits, preview, canvas)) = done else {
        return;
    };
    if !moved {
        return;
    }
    // Hasta que la ventana se reconstruya se ve la forma nueva; si falla el
    // guardado se vuelve a la original.
    let saved = save_timeline_edit(&name, &edits, preview);
    if !saved {
        timeline_invalidate(hwnd.0 as isize, canvas);
    }
}

/// `WM_CAPTURECHANGED`: perdió la captura sin soltar el botón → se cancela.
fn on_timeline_cancel(hwnd: HWND) {
    let canvas = timeline_with(|st| {
        if st.hwnd != hwnd.0 as isize {
            return None;
        }
        st.drag.take().map(|_| st.rects.canvas)
    })
    .flatten();
    if let Some(canvas) = canvas {
        timeline_invalidate(hwnd.0 as isize, canvas);
    }
}

/// Escribe `config.toml` con el respaldo `.bak`; si lo escrito no parsea,
/// restaura el original (misma mecánica que `config_write`).
fn write_with_backup(
    path: &std::path::Path,
    original: &str,
    nuevo: &str,
) -> Result<Config, String> {
    let bak = ruta_respaldo(path);
    std::fs::write(&bak, original)
        .map_err(|e| format!("no se pudo crear el respaldo {}: {e}", bak.display()))?;
    let restore = |motivo: String| match std::fs::write(path, original) {
        Ok(()) => format!("{motivo} (se restauró config.toml)"),
        Err(e) => format!("{motivo}; además falló restaurar config.toml: {e}"),
    };
    std::fs::write(path, nuevo)
        .map_err(|e| restore(format!("no se pudo escribir {}: {e}", path.display())))?;
    let leido = std::fs::read_to_string(path)
        .map_err(|e| restore(format!("no se pudo releer config.toml: {e}")))?;
    parse_config(&leido).map_err(|e| {
        let e: Vec<String> = e.iter().map(ToString::to_string).collect();
        restore(e.join("; "))
    })
}

/// Guarda las horas nuevas de la regla arrastrada. `true` si se escribió (la
/// ventana se reconstruye y la regla sigue seleccionada).
fn save_timeline_edit(name: &str, edits: &[(usize, u32)], shape: Shape) -> bool {
    let Some(path) = default_config_path() else {
        set_form_message("No se encontró la carpeta de configuración.");
        return false;
    };
    let result = std::fs::read_to_string(&path)
        .map_err(|e| format!("no se pudo leer {}: {e}", path.display()))
        .and_then(|original| {
            let nuevo = timeline::reescribir_cuando(&original, edits)?;
            write_with_backup(&path, &original, &nuevo)
        });
    let text = match shape {
        Shape::Pin { minute } => format!("Regla '{name}' movida a las {}.", timeline::hhmm(minute)),
        Shape::Band { from, to } => format!(
            "Regla '{name}' movida: {} a {}.",
            timeline::hhmm(from),
            timeline::hhmm(to)
        ),
    };
    match result {
        Ok(cfg) => {
            config_written(&path, &cfg, text);
            true
        }
        Err(e) => {
            set_form_message(&format!("No se pudo mover '{name}': {e}"));
            false
        }
    }
}

/// Una casilla cambió de estado: la marca/banda se atenúa o se enciende.
fn timeline_set_enabled(name: &str, enabled: bool) {
    let canvas = timeline_with(|st| {
        let mut changed = false;
        for it in st.items.iter_mut().filter(|it| it.name == name) {
            if it.enabled != enabled {
                it.enabled = enabled;
                changed = true;
            }
        }
        changed.then(|| (st.hwnd, st.rects.canvas))
    })
    .flatten();
    if let Some((hwnd, canvas)) = canvas {
        timeline_invalidate(hwnd, canvas);
    }
}

const WM_USER: u32 = 0x0400;
// Estilos de STATIC que el crate no expone.
const SS_LEFT: u32 = 0x0000;
const SS_RIGHT: u32 = 0x0002;
const SS_NOPREFIX: u32 = 0x0080;
const SS_CENTER: u32 = 0x0001;
const SS_NOTIFY: u32 = 0x0100;
const SS_CENTERIMAGE: u32 = 0x0200;
const ES_AUTOHSCROLL: u32 = 0x0080;
const ES_CENTER: u32 = 0x0001;
const ES_NUMBER: u32 = 0x2000;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const EM_SETSEL: u32 = 0x00B1;
/// Doble clic en un STATIC con `SS_NOTIFY`.
const STN_DBLCLK: u32 = 1;
/// Un cuadro de texto perdió el foco.
const EN_KILLFOCUS: u32 = 0x0200;
/// El texto de un cuadro cambió.
const EN_CHANGE: u32 = 0x0300;
const TBM_GETPOS: u32 = WM_USER;
const TBM_SETPOS: u32 = WM_USER + 5;
const TBM_SETRANGE: u32 = WM_USER + 6;

/// `SendMessageW` con `WPARAM`/`LPARAM` sin envolver; devuelve el resultado.
///
/// # Safety
/// `h` debe ser una ventana viva de este hilo y los parámetros válidos para `msg`.
pub(super) unsafe fn send_msg(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: delegado al llamador.
    unsafe { windows::Win32::UI::WindowsAndMessaging::SendMessageW(h, msg, Some(w), Some(l)) }
}

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn set_text(h: HWND, text: &str) {
    let t = wide(text);
    // SAFETY: `t` está terminado en NUL y vive durante la llamada.
    unsafe {
        let _ = SetWindowTextW(h, PCWSTR(t.as_ptr()));
    }
}

/// Marca o desmarca una casilla sin notificar al padre.
fn set_check(h: HWND, on: bool) {
    // SAFETY: control vivo; BM_SETCHECK no notifica al padre.
    unsafe {
        send_msg(h, BM_SETCHECK, WPARAM(usize::from(on)), LPARAM(0));
    }
}

/// DPI efectivo y rectángulos (monitor, zona de trabajo) donde está `anchor`.
fn monitor_geometry(anchor: (i32, i32)) -> (u32, LRect, LRect) {
    // SAFETY: llamadas Win32 con estructuras locales inicializadas.
    unsafe {
        let hmon = MonitorFromPoint(
            POINT {
                x: anchor.0,
                y: anchor.1,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let (mut dx, mut dy) = (BASE_DPI, BASE_DPI);
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_err() {
            dx = BASE_DPI;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let conv = |r: RECT| LRect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            (dx.max(1), conv(mi.rcMonitor), conv(mi.rcWork))
        } else {
            let full = LRect::from_size(0, 0, 1920, 1080);
            (dx.max(1), full, full)
        }
    }
}

/// Fuente del sistema (la de los cuadros de diálogo) al DPI dado; con
/// `big` es el doble de alta y en negrita (dígitos del reloj).
pub(super) fn system_font(dpi: u32, big: bool) -> Option<HFONT> {
    let mut ncm = NONCLIENTMETRICSW {
        cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: `ncm` es local, con `cbSize` correcto.
    unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            ncm.cbSize,
            Some(&mut ncm as *mut _ as *mut _),
            0,
            dpi,
        )
        .ok()?;
        let mut lf = ncm.lfMessageFont;
        if big {
            lf.lfHeight = lf.lfHeight.saturating_mul(2);
            lf.lfWeight = 700;
        }
        let f = CreateFontIndirectW(&lf);
        if f.is_invalid() {
            None
        } else {
            Some(f)
        }
    }
}

fn register_class(kind: Kind) {
    use std::sync::Once;
    static POPUP: Once = Once::new();
    static SETTINGS: Once = Once::new();
    let once = match kind {
        Kind::Popup => &POPUP,
        Kind::Settings => &SETTINGS,
    };
    once.call_once(|| {
        // SAFETY: clase con wndproc estática y nombre literal.
        unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return;
            };
            let wc = match kind {
                Kind::Popup => WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(panel_proc),
                    hInstance: module.into(),
                    lpszClassName: w!("MBrightNessPanel"),
                    ..Default::default()
                },
                Kind::Settings => WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(settings_proc),
                    hInstance: module.into(),
                    lpszClassName: w!("MBrightNessSettings"),
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    ..Default::default()
                },
            };
            RegisterClassExW(&wc);
        }
    });
}

/// Crea la ventana `kind` con todos sus controles (sin mostrarla) y deja
/// registrado su `PaintInfo`. Es el único sitio que construye el contenido.
///
/// * `Popup`: monitores, "Mover juntos", sección Automatización y "Ajustes".
/// * `Settings` (T17): SOLO automatizaciones — lista de reglas con su botón
///   "Eliminar" y el formulario "Nueva regla" con relojes digitales.
///
/// `anchor` es el punto de pantalla que decide monitor y DPI; para el panel
/// además fija la posición junto al icono.
fn build_window(kind: Kind, anchor: (i32, i32)) -> Option<PanelState> {
    let monitors = tray::monitors_snapshot();
    let (host, link_all, tema) = with_state(|s| (s.hwnd, s.link_all, s.handle.tema()))?;
    // La ventana de ajustes no lleva monitores: modelo vacío.
    let model = if kind == Kind::Popup {
        PanelModel::from_monitors(&monitors, link_all)
    } else {
        PanelModel::from_monitors(&[], link_all)
    };
    let theme = system_theme();
    let look = Look::new(theme, &tema);
    let palette = look.palette;
    let (dpi, monitor, work) = monitor_geometry(anchor);
    let (auto_cfg, profile_names) =
        with_state(|s| (s.handle.auto_config(), s.handle.profile_names())).unwrap_or_default();
    let buttons = profile_buttons(&profile_names);
    let rule_rows = auto_cfg.rule_rows();
    let rules_shown = rule_rows.len().min(MAX_RULES_SHOWN);
    let rules_hidden = rule_rows.len() - rules_shown;
    let popup_layout = (kind == Kind::Popup).then(|| {
        panel_layout_full(
            model.rows.len(),
            dpi,
            Some(AutoSpec {
                profiles: buttons.len(),
                rules: rules_shown,
                rules_hidden,
            }),
            true,
        )
    });
    let settings_lay =
        (kind == Kind::Settings).then(|| settings_layout(dpi, rules_shown, rules_hidden));
    let (width, height) = match (&popup_layout, &settings_lay) {
        (Some(l), _) => (l.width, l.height),
        (_, Some(l)) => (l.width, l.height),
        _ => return None,
    };
    let mut times = Vec::with_capacity(ids::CLOCKS);
    for (h, m) in CLOCK_DEFAULTS {
        times.push(ClockTime::new(h, m)?);
    }

    register_class(kind);
    // SAFETY: todas las ventanas hijas se crean sobre `hwnd` y mueren con él;
    // las cadenas anchas viven hasta el final de cada llamada; el estado no
    // está prestado durante las llamadas (las wndproc caen a DefWindowProcW).
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        let hinst = module.into();
        let hwnd = match kind {
            Kind::Popup => {
                let pos = place_panel(
                    (width, height),
                    anchor,
                    detect_edge(monitor, work),
                    work,
                    dpi,
                );
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    w!("MBrightNessPanel"),
                    w!("MBrightNess"),
                    WS_POPUP | WS_CLIPCHILDREN,
                    pos.0,
                    pos.1,
                    width,
                    height,
                    Some(host),
                    None,
                    Some(hinst),
                    None,
                )
                .ok()?
            }
            Kind::Settings => {
                // El área cliente mide lo que el layout; se agrega el marco.
                let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
                let mut frame = RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                };
                let _ = AdjustWindowRectExForDpi(&mut frame, style, false, WINDOW_EX_STYLE(0), dpi);
                let (ww, wh) = (frame.right - frame.left, frame.bottom - frame.top);
                // Centrada en la zona de trabajo del monitor del cursor.
                let x = work.left + ((work.width() - ww) / 2).max(0);
                let y = work.top + ((work.height() - wh) / 2).max(0);
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("MBrightNessSettings"),
                    SETTINGS_TITLE,
                    style,
                    x,
                    y,
                    ww,
                    wh,
                    None,
                    None,
                    Some(hinst),
                    None,
                )
                .ok()?
            }
        };

        let font = system_font(dpi, false);
        let big_font = (kind == Kind::Settings)
            .then(|| system_font(dpi, true))
            .flatten();
        let font_wparam = WPARAM(
            font.map(|f| f.0 as usize)
                .unwrap_or_else(|| GetStockObject(DEFAULT_GUI_FONT).0 as usize),
        );
        let big_wparam = WPARAM(big_font.map_or(font_wparam.0, |f| f.0 as usize));
        // Los controles nativos usan su estilo oscuro según el fondo final.
        let dark = is_dark(palette.background);
        let child =
            |class: PCWSTR, text: &str, style: WINDOW_STYLE, r: &LRect, id: usize| -> HWND {
                let t = wide(text);
                let h = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    PCWSTR(t.as_ptr()),
                    WS_CHILD | WS_VISIBLE | style,
                    r.left,
                    r.top,
                    r.width(),
                    r.height(),
                    Some(hwnd),
                    Some(HMENU(id as *mut _)),
                    Some(hinst),
                    None,
                )
                .unwrap_or_default();
                send_msg(h, WM_SETFONT, font_wparam, LPARAM(1));
                h
            };
        let to_rect = |r: &LRect| RECT {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        };
        let label = |text: &str, r: &LRect| {
            child(
                w!("STATIC"),
                text,
                WINDOW_STYLE(SS_LEFT | SS_NOPREFIX),
                r,
                0,
            )
        };
        // Con colores de botón propios los botones se dibujan a mano (skin).
        let push = WINDOW_STYLE(if look.custom_buttons {
            skin::BS_OWNERDRAW
        } else {
            BS_PUSHBUTTON as u32
        }) | WS_TABSTOP;
        let check_style = WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP;

        let mut sliders = Vec::new();
        let mut pct_labels = Vec::new();
        let mut disabled_hwnds = Vec::new();
        let mut separators = Vec::new();
        let mut themed = Vec::new();
        let mut checks = Vec::new();
        let mut accent_hwnds = Vec::new();
        let mut error_hwnds = Vec::new();
        let mut swatches = Vec::new();
        let mut appearance_ctl = None;
        let mut check = HWND::default();
        let mut auto_panel = None;
        let mut form_ctl = None;

        // ── Panel emergente: monitores, "Mover juntos", Automatización, "Ajustes".
        if let Some(layout) = &popup_layout {
            if model.rows.is_empty() {
                let r = &layout.rows[0];
                let area = LRect {
                    right: r.percent.right,
                    ..r.label
                };
                let h = label("No se detectaron monitores", &area);
                disabled_hwnds.push(h.0 as isize);
            }
            for (i, row) in model.rows.iter().enumerate() {
                let r = &layout.rows[i];
                let name = label(&row.label, &r.label);
                let pct = child(
                    w!("STATIC"),
                    &row.percent_text(),
                    WINDOW_STYLE(SS_RIGHT | SS_NOPREFIX),
                    &r.percent,
                    0,
                );
                let slider = child(
                    TRACKBAR_CLASS,
                    "",
                    WINDOW_STYLE(TBS_HORZ | TBS_NOTICKS) | WS_TABSTOP,
                    &r.slider,
                    ids::SLIDER_BASE + i,
                );
                send_msg(slider, TBM_SETRANGE, WPARAM(1), LPARAM(100 << 16));
                send_msg(slider, TBM_SETPOS, WPARAM(1), LPARAM(row.percent as isize));
                if !row.enabled {
                    let _ = EnableWindow(slider, false);
                    disabled_hwnds.push(name.0 as isize);
                    disabled_hwnds.push(pct.0 as isize);
                }
                if dark {
                    let _ = SetWindowTheme(slider, w!("DarkMode_Explorer"), PCWSTR::null());
                }
                sliders.push(slider);
                pct_labels.push(pct);
            }
            check = child(
                w!("BUTTON"),
                "Mover juntos",
                check_style,
                &layout.check,
                ids::CHECK,
            );
            set_check(check, model.link_all);
            themed.push(check);
            checks.push(check);

            // Sección "Automatización" (T13).
            if let Some(a) = &layout.auto {
                separators.push(to_rect(&a.separator));
                let title = label("Automatización", &a.title);
                if tema.acento.is_some() {
                    accent_hwnds.push(title.0 as isize);
                }
                let (status, pending) = initial_status();
                let view = build_view(&auto_cfg, status, Local::now());
                let status_h = label(&view.status, &a.status);
                let current_h = label(&view.current, &a.current);
                let next_h = label(&view.next, &a.next);
                let pause_h = child(w!("BUTTON"), view.pause_label, push, &a.pause, ids::PAUSE);
                let apply_h = child(w!("BUTTON"), "Aplicar ahora", push, &a.apply, ids::APPLY);
                themed.extend([pause_h, apply_h]);
                if let Some(cap) = &a.profiles_caption {
                    label("Perfiles", cap);
                }
                for (b, r) in buttons.iter().zip(&a.profiles) {
                    themed.push(child(
                        w!("BUTTON"),
                        &b.label.replace('&', "&&"),
                        push,
                        r,
                        ids::PROFILE_BASE + b.index,
                    ));
                }
                if let Some(cap) = &a.rules_caption {
                    label("Reglas", cap);
                }
                let mut rules = Vec::new();
                for (i, (row, r)) in rule_rows.iter().zip(&a.rules).enumerate() {
                    let check = child(
                        w!("BUTTON"),
                        &row.name.replace('&', "&&"),
                        check_style,
                        &r.check,
                        ids::RULE_BASE + i,
                    );
                    set_check(check, row.enabled);
                    let detail = label(&row.detail(), &r.detail);
                    if !row.enabled {
                        disabled_hwnds.push(detail.0 as isize);
                    }
                    themed.push(check);
                    checks.push(check);
                    rules.push(RuleCtl {
                        name: row.name.clone(),
                        check,
                        delete: HWND::default(),
                        detail,
                        enabled: row.enabled,
                    });
                }
                if let Some(more) = &a.more {
                    let h = label(
                        &format!("+{rules_hidden} reglas más (en config.toml)"),
                        more,
                    );
                    disabled_hwnds.push(h.0 as isize);
                }
                auto_panel = Some(AutoPanel {
                    live: true,
                    cfg: auto_cfg.clone(),
                    status,
                    pending,
                    shown: [
                        view.status,
                        view.current,
                        view.next,
                        view.pause_label.to_string(),
                    ],
                    status_h,
                    current_h,
                    next_h,
                    pause_h,
                    rules,
                });
            }

            // Botón "Ajustes" al pie del panel emergente (T14).
            if let Some(r) = &layout.settings {
                themed.push(child(w!("BUTTON"), "Ajustes", push, r, ids::SETTINGS));
            }
        }

        // ── Ventana de ajustes (T17): lista de reglas + "Eliminar" + formulario.
        if let Some(sl) = &settings_lay {
            let title = label("Automatizaciones", &sl.title);
            if tema.acento.is_some() {
                accent_hwnds.push(title.0 as isize);
            }
            if let Some(r) = &sl.empty {
                let h = label("No hay automatizaciones", r);
                disabled_hwnds.push(h.0 as isize);
            }
            let mut rules = Vec::new();
            for (i, (row, r)) in rule_rows.iter().zip(&sl.rules).enumerate() {
                let check = child(
                    w!("BUTTON"),
                    &row.name.replace('&', "&&"),
                    check_style,
                    &r.check,
                    ids::RULE_BASE + i,
                );
                set_check(check, row.enabled);
                let delete = child(
                    w!("BUTTON"),
                    "Eliminar",
                    push,
                    &r.delete,
                    ids::DELETE_BASE + i,
                );
                let detail = label(&row.detail(), &r.detail);
                if !row.enabled {
                    disabled_hwnds.push(detail.0 as isize);
                }
                themed.extend([check, delete]);
                checks.push(check);
                rules.push(RuleCtl {
                    name: row.name.clone(),
                    check,
                    delete,
                    detail,
                    enabled: row.enabled,
                });
            }
            if let Some(more) = &sl.more {
                let h = label(
                    &format!("+{rules_hidden} reglas más (en config.toml)"),
                    more,
                );
                disabled_hwnds.push(h.0 as isize);
            }

            // Sección "Apariencia" (T20): entre la lista y el formulario.
            let ap = &sl.appearance;
            separators.push(to_rect(&ap.separator));
            let ap_title = label("Apariencia", &ap.title);
            if tema.acento.is_some() {
                accent_hwnds.push(ap_title.0 as isize);
            }
            let shown = appearance::current_hex(theme, &tema);
            let current = palette.colors();
            let mut ctl = AppearanceCtl {
                edits: [HWND::default(); ROWS],
                swatches: [HWND::default(); ROWS],
                errors: [HWND::default(); ROWS],
                theme,
            };
            for (i, r) in ap.rows.iter().enumerate() {
                label(appearance::LABELS[i], &r.label);
                let sw = child(
                    w!("STATIC"),
                    "",
                    WINDOW_STYLE(skin::SS_OWNERDRAW),
                    &r.swatch,
                    0,
                );
                swatches.push((sw.0 as isize, current[i]));
                let edit = child(
                    w!("EDIT"),
                    &shown[i],
                    WINDOW_STYLE(ES_AUTOHSCROLL) | WS_BORDER | WS_TABSTOP,
                    &r.edit,
                    ids::THEME_EDIT_BASE + i,
                );
                send_msg(edit, EM_SETLIMITTEXT, WPARAM(LIMIT_COLOR), LPARAM(0));
                let err = label("", &r.error);
                error_hwnds.push(err.0 as isize);
                ctl.edits[i] = edit;
                ctl.swatches[i] = sw;
                ctl.errors[i] = err;
            }
            themed.push(child(
                w!("BUTTON"),
                "Tema por defecto",
                push,
                &ap.reset,
                ids::THEME_RESET,
            ));
            themed.push(child(
                w!("BUTTON"),
                "Guardar",
                push,
                &ap.save,
                ids::THEME_SAVE,
            ));
            appearance_ctl = Some(ctl);

            // Formulario "Nueva regla": se crea al final para que el orden de
            // tabulación quede después de la lista.
            let f = &sl.form;
            separators.push(to_rect(&f.separator));
            let form_title = label("Nueva regla", &f.title);
            if tema.acento.is_some() {
                accent_hwnds.push(form_title.0 as isize);
            }
            let field = |text: &str, fr: &FieldRects, limit: usize, initial: &str, id: usize| {
                label(text, &fr.label);
                let e = child(
                    w!("EDIT"),
                    initial,
                    WINDOW_STYLE(ES_AUTOHSCROLL) | WS_BORDER | WS_TABSTOP,
                    &fr.edit,
                    id,
                );
                send_msg(e, EM_SETLIMITTEXT, WPARAM(limit), LPARAM(0));
                e
            };
            let nombre = field("Nombre", &f.nombre, LIMIT_NOMBRE, "", ids::FORM_NOMBRE);
            let mut clock = |which: usize, text: &str, c: &ClockRects, time: ClockTime| {
                label(text, &c.label);
                let id = |part: usize| ids::clock_id(which, part);
                let big = |h: HWND| {
                    send_msg(h, WM_SETFONT, big_wparam, LPARAM(1));
                    h
                };
                for (glyph, r, part) in [
                    ("\u{25B2}", &c.hour_up, ids::CLK_HOUR_UP),
                    ("\u{25BC}", &c.hour_down, ids::CLK_HOUR_DOWN),
                    ("\u{25B2}", &c.minute_up, ids::CLK_MIN_UP),
                    ("\u{25BC}", &c.minute_down, ids::CLK_MIN_DOWN),
                ] {
                    themed.push(child(w!("BUTTON"), glyph, push, r, id(part)));
                }
                let digit_style =
                    WINDOW_STYLE(SS_CENTER | SS_CENTERIMAGE | SS_NOTIFY | SS_NOPREFIX) | WS_BORDER;
                let hour_h = big(child(
                    w!("STATIC"),
                    &time.hour_text(),
                    digit_style,
                    &c.hour,
                    id(ids::CLK_HOUR),
                ));
                big(child(
                    w!("STATIC"),
                    ":",
                    WINDOW_STYLE(SS_CENTER | SS_CENTERIMAGE | SS_NOPREFIX),
                    &c.colon,
                    0,
                ));
                let minute_h = big(child(
                    w!("STATIC"),
                    &time.minute_text(),
                    digit_style,
                    &c.minute,
                    id(ids::CLK_MIN),
                ));
                // Cuadros para escribir (doble clic): ocultos hasta entonces.
                let edit_style =
                    WINDOW_STYLE(ES_CENTER | ES_NUMBER | ES_AUTOHSCROLL) | WS_BORDER | WS_TABSTOP;
                let editor = |r: &LRect, part: usize| {
                    let e = big(child(w!("EDIT"), "", edit_style, r, id(part)));
                    send_msg(e, EM_SETLIMITTEXT, WPARAM(2), LPARAM(0));
                    let _ = ShowWindow(e, SW_HIDE);
                    e
                };
                let hour_edit = editor(&c.hour, ids::CLK_HOUR_EDIT);
                let minute_edit = editor(&c.minute, ids::CLK_MIN_EDIT);
                ClockCtl {
                    time,
                    hour_h,
                    minute_h,
                    hour_edit,
                    minute_edit,
                    editing: None,
                }
            };
            let desde = clock(0, "Desde", &f.desde, times[0]);
            let hasta = clock(1, "Hasta", &f.hasta, times[1]);
            let brillo = field("Brillo %", &f.brillo, LIMIT_PCT, "", ids::FORM_BRILLO);
            let fuera = field("Fuera %", &f.fuera, LIMIT_PCT, "", ids::FORM_FUERA);
            let dias = field(
                "Días",
                &f.dias,
                LIMIT_DIAS,
                FORM_DEFAULT_DAYS,
                ids::FORM_DIAS,
            );
            themed.push(child(
                w!("BUTTON"),
                "Crear",
                push,
                &f.create,
                ids::FORM_CREATE,
            ));
            let message = label("", &f.message);
            form_ctl = Some(FormCtl {
                nombre,
                brillo,
                fuera,
                dias,
                clocks: [desde, hasta],
                message,
            });
            auto_panel = Some(AutoPanel {
                live: false,
                cfg: auto_cfg.clone(),
                status: EngineStatus::default(),
                pending: None,
                shown: Default::default(),
                status_h: HWND::default(),
                current_h: HWND::default(),
                next_h: HWND::default(),
                pause_h: HWND::default(),
                rules,
            });
        }

        if dark {
            for h in themed {
                let _ = SetWindowTheme(h, w!("DarkMode_Explorer"), PCWSTR::null());
            }
        }
        if look.custom_text {
            // Las casillas con estilo visual ignoran el color del texto.
            for h in checks {
                let _ = SetWindowTheme(h, w!(""), w!(""));
            }
        }

        let brush = CreateSolidBrush(COLORREF(palette.background.colorref()));
        PAINT.with(|p| {
            if let Ok(mut p) = p.try_borrow_mut() {
                p.retain(|(w, _)| *w != hwnd.0 as isize);
                p.push((
                    hwnd.0 as isize,
                    PaintInfo {
                        brush,
                        text: palette.text.colorref(),
                        disabled: palette.text_disabled.colorref(),
                        background: palette.background.colorref(),
                        border: palette.border.colorref(),
                        frame: kind == Kind::Popup,
                        disabled_hwnds,
                        host: host.0 as isize,
                        separators,
                        buttons: ButtonColors {
                            bg: palette.button_bg,
                            text: palette.button_text,
                            disabled: palette.text_disabled,
                            border: palette.border,
                            accent: palette.accent,
                        },
                        accent: palette.accent.colorref(),
                        accent_hwnds,
                        error: skin::error_color(dark).colorref(),
                        error_hwnds,
                        swatches,
                    },
                ));
            }
        });
        Some(PanelState {
            hwnd,
            model,
            throttles: RowThrottles::new(sliders.len()),
            sliders,
            pct_labels,
            check,
            brush,
            font,
            big_font,
            auto: auto_panel,
            form: form_ctl,
            appearance: appearance_ctl,
            tema,
        })
    }
}

/// Destruye la ventana de `p` y libera sus objetos GDI.
fn destroy_state(p: PanelState) {
    // SAFETY: `p.hwnd` es nuestro; los objetos GDI se borran después de
    // destruir la ventana que los usaba.
    unsafe {
        let _ = KillTimer(Some(p.hwnd), TIMER_FLUSH);
        let _ = KillTimer(Some(p.hwnd), TIMER_AUTO);
        let _ = DestroyWindow(p.hwnd);
        let _ = DeleteObject(HGDIOBJ(p.brush.0));
        for f in [p.font, p.big_font].into_iter().flatten() {
            let _ = DeleteObject(HGDIOBJ(f.0));
        }
    }
    PAINT.with(|c| {
        if let Ok(mut c) = c.try_borrow_mut() {
            c.retain(|(w, _)| *w != p.hwnd.0 as isize);
        }
    });
}

/// Envía como `Event::Manual` los valores que el throttle aún retiene.
fn flush_pending(p: &mut PanelState, events: &Sender<Event>) {
    let pending = p.throttles.flush_all(Instant::now());
    let actions = p.model.actions_for(&pending);
    if !actions.is_empty() {
        let _ = events.send(Event::Manual { actions });
    }
}

/// Abre el panel junto a `anchor` (posición del icono en pantalla).
pub(super) fn open(anchor: (i32, i32)) {
    let started = Instant::now();
    if with_state(|s| s.panel.is_some()).unwrap_or(true) {
        return;
    }
    let Some(p) = build_window(Kind::Popup, anchor) else {
        return;
    };
    let hwnd = p.hwnd;
    let first_enabled = p
        .model
        .rows
        .iter()
        .position(|r| r.enabled)
        .and_then(|i| p.sliders.get(i).copied());
    let has_auto = p.auto.is_some();
    with_state(|s| s.panel = Some(p));

    // SAFETY: `hwnd` y los controles son de esta ventana, viva y de este hilo.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        // Cuenta regresiva: 1 vez por segundo y solo mientras el panel está visible.
        if let Some(ms) = repaint_interval(has_auto, true) {
            SetTimer(Some(hwnd), TIMER_AUTO, ms, None);
        }
        let _ = SetForegroundWindow(hwnd);
        if let Some(h) = first_enabled {
            let _ = SetFocus(Some(h));
        }
    }
    notify_opened(started.elapsed());
}

fn notify_opened(elapsed: Duration) {
    if let Some(mut f) = with_state(|s| s.on_panel_opened.take()).flatten() {
        f(elapsed);
        with_state(|s| s.on_panel_opened = Some(f));
    }
}

/// Cierra el panel (si está abierto) y envía los valores pendientes.
pub(super) fn close() {
    let taken = with_state(|s| {
        let mut p = s.panel.take()?;
        flush_pending(&mut p, &s.events);
        s.link_all = p.model.link_all;
        s.last_close = Some(Instant::now());
        Some(p)
    })
    .flatten();
    if let Some(p) = taken {
        destroy_state(p);
    }
}

/// ¿La ventana de ajustes oculta quedó desfasada (reglas o perfiles
/// distintos)? Entonces se reconstruye al volver a abrirla.
fn settings_is_stale() -> bool {
    with_state(|s| {
        let fresh = s.handle.auto_config().layout_key();
        s.settings.as_ref().is_none_or(|p| {
            p.tema != s.handle.tema()
                || p.auto.as_ref().is_some_and(|a| a.cfg.layout_key() != fresh)
        })
    })
    .unwrap_or(false)
}

/// Abre (o trae al frente) la ventana de ajustes. Se crea la primera vez y
/// después solo se muestra/oculta; nunca se destruye hasta salir (T14).
pub(super) fn open_settings() {
    let Some(mut cmd) = with_state(|s| s.settings_win.apply(WinEvent::Open)) else {
        return;
    };
    if cmd == WinCmd::None {
        return;
    }
    // Una ventana oculta con datos viejos se rehace antes de mostrarla.
    if cmd == WinCmd::Show && settings_is_stale() {
        if let Some(p) = with_state(|s| s.settings.take()).flatten() {
            destroy_state(p);
        }
        cmd = WinCmd::Create;
    }
    if cmd == WinCmd::Create {
        let anchor = tray::cursor_pos();
        match build_window(Kind::Settings, anchor) {
            Some(p) => {
                with_state(|s| s.settings = Some(p));
            }
            None => {
                // No se pudo crear: queda como si nunca se hubiera pedido.
                with_state(|s| s.settings_win = Default::default());
                return;
            }
        }
    }
    let Some(hwnd) = with_state(|s| s.settings.as_ref().map(|p| p.hwnd)).flatten() else {
        return;
    };
    // Puesta al día con lo que cambió mientras estaba oculta (una sola vez;
    // la ventana de ajustes no tiene timer: en reposo no repinta nada).
    on_auto_tick(hwnd);
    // SAFETY: `hwnd` es la ventana de ajustes, viva y de este hilo.
    unsafe {
        let _ = ShowWindow(
            hwnd,
            if cmd == WinCmd::Restore {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        let _ = SetForegroundWindow(hwnd);
    }
}

/// `WM_CLOSE` de la ventana de ajustes: se oculta, no se destruye y no se
/// toca el bucle de mensajes (la app sigue en la bandeja).
fn on_settings_close(hwnd: HWND) {
    let cmd = with_state(|s| {
        let cmd = s.settings_win.apply(WinEvent::Close);
        if cmd == WinCmd::Hide {
            if let Some(p) = s.settings.as_mut() {
                flush_pending(p, &s.events);
            }
        }
        cmd
    });
    // Si el estado estaba ocupado igual se oculta: es lo que pidió el usuario.
    if matches!(cmd, Some(WinCmd::Hide) | None) {
        // SAFETY: `hwnd` es la ventana que recibió WM_CLOSE.
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_FLUSH);
            let _ = KillTimer(Some(hwnd), TIMER_AUTO);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// `WM_SIZE` de la ventana de ajustes: solo registra minimizar/restaurar.
fn on_settings_size(wparam: WPARAM) {
    let ev = if wparam.0 == SIZE_MINIMIZED {
        WinEvent::Minimized
    } else {
        WinEvent::Restored
    };
    with_state(|s| s.settings_win.apply(ev));
}

/// Destruye la ventana de ajustes al salir de la app (único caso).
pub(super) fn destroy_settings() {
    let cmd = with_state(|s| s.settings_win.apply(WinEvent::Quit)).unwrap_or(WinCmd::None);
    if cmd.destroys() {
        if let Some(p) = with_state(|s| s.settings.take()).flatten() {
            destroy_state(p);
        }
    }
}

/// Actualiza los porcentajes del panel abierto tras un cambio externo
/// (reglas, CLI). No hace nada mientras el usuario arrastra un slider.
pub(super) fn refresh_open_panel() {
    // SAFETY: GetCapture no tiene precondiciones.
    if unsafe { !GetCapture().is_invalid() } {
        return;
    }
    if with_state(|s| s.panel.is_none()).unwrap_or(true) {
        return;
    }
    let monitors = tray::monitors_snapshot();
    let updates = with_state(|s| {
        let mut out = Vec::new();
        // Los sliders solo existen en el panel emergente.
        for p in s.panel.iter_mut() {
            if monitors.len() != p.model.rows.len() {
                continue;
            }
            for (i, m) in monitors.iter().enumerate() {
                let pct = m.brightness.unwrap_or(0).min(100);
                let row = &mut p.model.rows[i];
                if row.enabled && row.percent != pct {
                    row.percent = pct;
                    out.push((p.sliders[i], p.pct_labels[i], pct, row.percent_text()));
                }
            }
        }
        Some(out)
    })
    .flatten()
    .unwrap_or_default();
    for (slider, label, pct, text) in updates {
        // SAFETY: handles de controles vivos de las ventanas abiertas.
        unsafe {
            send_msg(slider, TBM_SETPOS, WPARAM(1), LPARAM(pct as isize));
        }
        set_text(label, &text);
    }
}

/// Cambios a aplicar en los controles tras tocar un slider (se calculan con
/// el estado prestado y se aplican ya liberado).
struct SliderUpdate {
    texts: Vec<(HWND, String)>,
    positions: Vec<(HWND, u8)>,
    timer_ms: Option<u32>,
    panel: HWND,
}

fn on_slider(slider: HWND, pos: u8, ended: bool) {
    let update = with_state(|s| {
        let now = Instant::now();
        let p = s.panel.as_mut()?;
        let row = p.sliders.iter().position(|h| *h == slider)?;
        let affected = p.model.set_percent(row, pos);
        let mut changes: Vec<(usize, u8)> = Vec::new();
        let mut texts = Vec::new();
        let mut positions = Vec::new();
        for &i in &affected {
            let pct = p.model.rows[i].percent;
            texts.push((p.pct_labels[i], p.model.rows[i].percent_text()));
            if i != row {
                positions.push((p.sliders[i], pct));
            }
            if let Some(v) = p.throttles.push(now, i, pct) {
                changes.push((i, v));
            }
        }
        if ended {
            changes.extend(p.throttles.flush_all(now));
        }
        let actions = p.model.actions_for(&changes);
        if !actions.is_empty() {
            let _ = s.events.send(Event::Manual { actions });
        }
        let timer_ms = p
            .throttles
            .next_deadline(now)
            .map(|d| (d.as_millis() as u32).max(1));
        let panel = p.hwnd;
        Some(SliderUpdate {
            texts,
            positions,
            timer_ms,
            panel,
        })
    })
    .flatten();
    let Some(u) = update else { return };
    for (h, t) in &u.texts {
        set_text(*h, t);
    }
    // SAFETY: handles de controles vivos; TBM_SETPOS no notifica al padre.
    unsafe {
        for (h, pct) in &u.positions {
            send_msg(*h, TBM_SETPOS, WPARAM(1), LPARAM(*pct as isize));
        }
        if let Some(ms) = u.timer_ms {
            SetTimer(Some(u.panel), TIMER_FLUSH, ms, None);
        }
    }
}

fn on_timer(panel: HWND) {
    let next = with_state(|s| {
        let now = Instant::now();
        let p = by_hwnd(&mut s.panel, &mut s.settings, panel)?;
        let due = p.throttles.due(now);
        let actions = p.model.actions_for(&due);
        if !actions.is_empty() {
            let _ = s.events.send(Event::Manual { actions });
        }
        Some(
            p.throttles
                .next_deadline(now)
                .map(|d| (d.as_millis() as u32).max(1)),
        )
    })
    .flatten();
    // SAFETY: `panel` es la ventana que recibió WM_TIMER.
    unsafe {
        match next {
            Some(Some(ms)) => {
                SetTimer(Some(panel), TIMER_FLUSH, ms, None);
            }
            _ => {
                let _ = KillTimer(Some(panel), TIMER_FLUSH);
            }
        }
    }
}

fn on_check(check: HWND) {
    // SAFETY: `check` es el control que envió BN_CLICKED.
    let checked = unsafe { send_msg(check, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0 };
    let others = with_state(|s| {
        s.link_all = checked;
        let mut others = Vec::new();
        for p in states(&mut s.panel, &mut s.settings) {
            p.model.link_all = checked;
            if p.check != check && !p.check.is_invalid() {
                others.push(p.check);
            }
        }
        others
    })
    .unwrap_or_default();
    for h in others {
        set_check(h, checked);
    }
}

/// Estado del motor al abrir: espera un instante la respuesta y, si no llega,
/// la deja pendiente para el primer tick.
fn initial_status() -> (EngineStatus, Option<Receiver<IpcResponse>>) {
    let (tx, rx) = channel();
    let sent =
        with_state(|s| s.events.send(Event::Ipc(IpcRequest::Status, tx)).is_ok()).unwrap_or(false);
    if !sent {
        return (EngineStatus::default(), None);
    }
    match rx.recv_timeout(STATUS_WAIT) {
        Ok(resp) => match EngineStatus::from_response(&resp) {
            Some(st) => {
                with_state(|s| s.paused = st.paused);
                (st, None)
            }
            None => (EngineStatus::default(), None),
        },
        Err(_) => (EngineStatus::default(), Some(rx)),
    }
}

/// Reescribe solo los textos de la sección que cambiaron (no repinta el resto
/// de la ventana ni toca monitores/DDC), en las ventanas abiertas.
fn refresh_auto_texts() {
    let updates = with_state(|s| {
        let mut out = Vec::new();
        for a in autos(&mut s.panel, &mut s.settings).filter(|a| a.live) {
            let view = build_view(&a.cfg, a.status, Local::now());
            let new = [
                view.status,
                view.current,
                view.next,
                view.pause_label.to_string(),
            ];
            let targets = [a.status_h, a.current_h, a.next_h, a.pause_h];
            for ((shown, text), h) in a.shown.iter_mut().zip(new).zip(targets) {
                if *shown != text {
                    out.push((h, text.clone()));
                    *shown = text;
                }
            }
        }
        Some(out)
    })
    .flatten()
    .unwrap_or_default();
    for (h, text) in updates {
        set_text(h, &text);
    }
}

/// Marca (o desmarca) un control de texto como apagado y lo repinta.
fn set_grey(h: HWND, grey: bool) {
    // SAFETY: `h` es un control vivo de una ventana abierta.
    let parent = unsafe { GetParent(h).ok() };
    if let Some(parent) = parent {
        PAINT.with(|c| {
            if let Ok(mut c) = c.try_borrow_mut() {
                if let Some((_, info)) = c.iter_mut().find(|(w, _)| *w == parent.0 as isize) {
                    let id = h.0 as isize;
                    info.disabled_hwnds.retain(|x| *x != id);
                    if grey {
                        info.disabled_hwnds.push(id);
                    }
                }
            }
        });
    }
    // SAFETY: igual que arriba.
    unsafe {
        let _ = InvalidateRect(Some(h), None, true);
    }
}

/// Tick de 1 s de la ventana `win`: recoge el estado del motor, sincroniza las
/// reglas con la config recargada y actualiza los textos que cambiaron.
fn on_auto_tick(win: HWND) {
    let sync = with_state(|s| {
        let a = by_hwnd(&mut s.panel, &mut s.settings, win)?.auto.as_mut()?;
        // Solo el panel emergente muestra el estado del motor.
        if a.live {
            if let Some(st) = poll_status(a) {
                s.paused = st.paused;
            }
            if a.pending.is_none() {
                request_status(a, &s.events);
            }
        }
        let fresh = s.handle.auto_config();
        if fresh.layout_key() == a.cfg.layout_key() {
            a.cfg = fresh;
        }
        let mut changed = Vec::new();
        for r in &mut a.rules {
            let on = a.cfg.is_enabled(&r.name);
            if r.enabled != on {
                r.enabled = on;
                changed.push((r.check, r.detail, on));
            }
        }
        Some(changed)
    })
    .flatten()
    .unwrap_or_default();
    for (check, detail, on) in sync {
        set_check(check, on);
        set_grey(detail, !on);
    }
    refresh_auto_texts();
}

fn on_pause() {
    with_state(|s| {
        let paused = !s.paused;
        s.paused = paused;
        let _ = s.events.send(if paused {
            Event::PauseAuto
        } else {
            Event::ResumeAuto
        });
        for a in autos(&mut s.panel, &mut s.settings).filter(|a| a.live) {
            a.status.paused = paused;
            // Descarta una respuesta vieja y pide una nueva (el motor atiende en orden).
            request_status(a, &s.events);
        }
    });
    refresh_auto_texts();
}

fn on_apply() {
    let (tx, _rx) = channel();
    with_state(|s| {
        let _ = s.events.send(Event::Ipc(IpcRequest::Apply, tx));
    });
}

fn on_profile(index: usize) {
    with_state(|s| {
        if let Some(actions) = s.handle.profile_actions(index) {
            let _ = s.events.send(Event::Manual { actions });
        }
    });
}

/// Botón "Ajustes" del panel: abre la ventana y cierra el popup.
fn on_settings_button() {
    open_settings();
    // Cierre diferido: el popup no se destruye dentro de su propio WM_COMMAND.
    if let Some(host) = with_state(|s| s.hwnd) {
        // SAFETY: PostMessageW es segura; falla sin efecto si la ventana ya no existe.
        unsafe {
            let _ = PostMessageW(Some(host), WM_UI_CLOSE_PANEL, WPARAM(0), LPARAM(0));
        }
    }
}

fn on_rule(index: usize, check: HWND) {
    // SAFETY: `check` es el control que envió BN_CLICKED.
    let checked = unsafe { send_msg(check, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0 };
    let job = with_state(|s| {
        let name = states(&mut s.panel, &mut s.settings).find_map(|p| {
            let r = p.auto.as_ref()?.rules.get(index)?;
            (r.check == check).then(|| r.name.clone())
        })?;
        Some((name, s.handle.clone()))
    })
    .flatten();
    let Some((name, handle)) = job else { return };
    match handle.set_rule_enabled(&name, checked) {
        Ok(()) => {
            // La regla cambia en las dos ventanas (misma regla, mismo estado).
            let touched = with_state(|s| {
                let mut out = Vec::new();
                for a in autos(&mut s.panel, &mut s.settings) {
                    a.cfg.set_enabled(&name, checked);
                    for r in a.rules.iter_mut().filter(|r| r.name == name) {
                        r.enabled = checked;
                        out.push((r.check, r.detail));
                    }
                }
                let _ = s.events.send(Event::ConfigChanged);
                out
            })
            .unwrap_or_default();
            for (c, d) in touched {
                if c != check {
                    set_check(c, checked);
                }
                set_grey(d, !checked);
            }
            refresh_auto_texts();
        }
        Err(e) => {
            // No se pudo guardar: la casilla vuelve a su estado real.
            set_check(check, !checked);
            handle.notify(&e);
        }
    }
}

/// Texto de un cuadro de edición.
pub(super) fn read_text(h: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: `h` es un control vivo y `buf` es un búfer local.
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    let n = usize::try_from(n).unwrap_or(0);
    let units: Vec<u16> = buf.iter().copied().take(n).collect();
    String::from_utf16_lossy(&units)
}

/// Escribe `text` en la etiqueta de mensaje del formulario (si existe).
fn set_form_message(text: &str) {
    let h = with_state(|s| s.settings.as_ref()?.form.as_ref().map(|f| f.message)).flatten();
    if let Some(h) = h {
        set_text(h, text);
    }
}

/// Tras escribir `config.toml` (crear o eliminar una regla): deja lista la
/// lista de reglas, avisa al motor y pide reconstruir la ventana de ajustes
/// con `message` de éxito. El motor recarga el archivo por su lado con
/// `ConfigChanged`.
fn config_written(path: &std::path::Path, cfg: &Config, message: String) {
    let host = with_state(|s| {
        s.handle.set_auto(cfg, Some(disabled_path(path)));
        let _ = s.events.send(Event::ConfigChanged);
        s.hwnd
    });
    REBUILD_MESSAGE.with(|m| {
        if let Ok(mut m) = m.try_borrow_mut() {
            *m = Some(message);
        }
    });
    if let Some(host) = host {
        // Reconstrucción diferida: la ventana no se destruye dentro de su
        // propio WM_COMMAND.
        // SAFETY: PostMessageW es segura; falla sin efecto si la ventana ya no existe.
        unsafe {
            let _ = PostMessageW(Some(host), WM_UI_REBUILD_SETTINGS, WPARAM(0), LPARAM(0));
        }
    }
}

/// Botón "Crear" (o Enter fuera de un reloj): agrega el intervalo a
/// `config.toml`, recarga la config y reconstruye la ventana para listar la
/// regla nueva. Un error se muestra tal cual en la etiqueta y no cambia nada.
fn on_create_rule() {
    let fields = with_state(|s| {
        let f = s.settings.as_ref()?.form.as_ref()?;
        let [desde, hasta] = &f.clocks;
        Some((
            [f.nombre, f.brillo, f.fuera, f.dias],
            desde.time.text(),
            hasta.time.text(),
        ))
    })
    .flatten();
    let Some((edits, desde, hasta)) = fields else {
        return;
    };
    let [nombre, brillo, fuera, dias] = edits.map(read_text);
    let Some(path) = default_config_path() else {
        set_form_message("No se encontró la carpeta de configuración.");
        return;
    };
    let form = FormularioRegla {
        nombre: &nombre,
        desde: &desde,
        hasta: &hasta,
        brillo: &brillo,
        fuera: &fuera,
        dias: &dias,
    };
    match guardar_intervalo(&path, &form) {
        Ok(cfg) => config_written(&path, &cfg, format!("Regla '{}' creada.", nombre.trim())),
        Err(e) => set_form_message(&e),
    }
}

/// Botón "Eliminar" de la regla `index`: pide confirmación ("¿Eliminar la
/// regla 'X'?  Sí / No", por defecto No) y, si se acepta, quita el bloque de
/// `config.toml` (con respaldo `.bak`) y reconstruye la lista. Si falla, el
/// error real (con la línea) queda en la etiqueta del formulario y el archivo
/// no cambia.
fn on_delete_rule(index: usize) {
    let found = with_state(|s| {
        let p = s.settings.as_ref()?;
        let r = p.auto.as_ref()?.rules.get(index)?;
        Some((p.hwnd, r.name.clone()))
    })
    .flatten();
    let Some((win, name)) = found else { return };
    let question =
        format!("¿Eliminar la regla '{name}'?\n\nSe guarda un respaldo en config.toml.bak.");
    let caption = "MBrightNess — Eliminar regla";
    // Cuadro propio con el tema (T20); `MessageBoxW` solo si no se pudo crear.
    // El estado no está prestado: el bucle modal despacha mensajes.
    let tema = with_state(|s| s.handle.tema()).unwrap_or_default();
    let look = Look::new(system_theme(), &tema);
    let accepted = confirm::ask(win, caption, &question, &look).unwrap_or_else(|| {
        let text = wide(&question);
        let caption = wide(caption);
        // SAFETY: los búferes están terminados en NUL y viven durante la llamada.
        let answer = unsafe {
            MessageBoxW(
                Some(win),
                PCWSTR(text.as_ptr()),
                PCWSTR(caption.as_ptr()),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
            )
        };
        answer == IDYES
    });
    if !accepted {
        return;
    }
    let Some(path) = default_config_path() else {
        set_form_message("No se encontró la carpeta de configuración.");
        return;
    };
    match borrar_regla(&path, &name) {
        Ok(cfg) => config_written(&path, &cfg, format!("Regla '{name}' eliminada.")),
        Err(e) => set_form_message(&format!("No se pudo eliminar '{name}': {e}")),
    }
}

/// Controles de "Apariencia" de la ventana de ajustes (si existe).
fn appearance_ctl() -> Option<AppearanceCtl> {
    with_state(|s| s.settings.as_ref()?.appearance).flatten()
}

/// Cambia el texto de `h` solo si es distinto (evita repintar de más).
fn set_text_if_changed(h: HWND, text: &str) {
    if read_text(h) != text {
        set_text(h, text);
    }
}

/// Cambia el color de la muestra `h` y la repinta solo si cambió.
fn set_swatch(h: HWND, color: Rgb) {
    // SAFETY: `h` es un control vivo de la ventana de ajustes.
    let Some(parent) = (unsafe { GetParent(h).ok() }) else {
        return;
    };
    let changed = PAINT.with(|c| {
        let Ok(mut c) = c.try_borrow_mut() else {
            return false;
        };
        let Some((_, info)) = c.iter_mut().find(|(w, _)| *w == parent.0 as isize) else {
            return false;
        };
        match info.swatches.iter_mut().find(|(w, _)| *w == h.0 as isize) {
            Some((_, old)) if *old != color => {
                *old = color;
                true
            }
            _ => false,
        }
    });
    if changed {
        // SAFETY: igual que arriba.
        unsafe {
            let _ = InvalidateRect(Some(h), None, false);
        }
    }
}

/// Muestra `hex` en la fila `row` (campo y muestra), sin tocar el error.
fn show_color(ap: &AppearanceCtl, row: usize, hex: &str) {
    set_text_if_changed(ap.edits[row], hex);
    if let Ok(c) = appearance::parse_field(hex) {
        set_swatch(ap.swatches[row], Rgb(c[0], c[1], c[2]));
    }
}

/// Notificación del campo de color `row`: al escribir, la muestra sigue el
/// valor si es válido; al salir del campo se muestra el motivo si no lo es.
fn on_theme_edit(row: usize, code: u32) {
    let Some(ap) = appearance_ctl() else { return };
    let typed = read_text(ap.edits[row]);
    match (code, appearance::parse_field(&typed)) {
        (EN_CHANGE, Ok(c)) => {
            set_swatch(ap.swatches[row], Rgb(c[0], c[1], c[2]));
            set_text_if_changed(ap.errors[row], "");
        }
        (EN_KILLFOCUS, Err(e)) => set_text_if_changed(ap.errors[row], &e),
        _ => {}
    }
}

/// ¿El foco está en un campo de color? (Enter guarda el tema.)
fn theme_edit_has_focus() -> bool {
    let Some(ap) = appearance_ctl() else {
        return false;
    };
    // SAFETY: GetFocus no tiene precondiciones.
    let focus = unsafe { GetFocus() };
    ap.edits.contains(&focus)
}

/// "Guardar" (o Enter en un campo) y "Tema por defecto": reescribe solo
/// `[tema]` con respaldo `.bak`. Si cambia, la ventana se rehace ya con los
/// colores nuevos; si no cambia, no se escribe ni se repinta.
fn on_theme_apply(reset: bool) {
    let Some(ap) = appearance_ctl() else { return };
    let Some(path) = default_config_path() else {
        set_form_message("No se encontró la carpeta de configuración.");
        return;
    };
    let Some(actual) = with_state(|s| s.handle.tema()) else {
        return;
    };
    let outcome = if reset {
        appearance::restore_default(&path, &actual)
    } else {
        let inputs = ap.edits.map(read_text);
        appearance::save(&path, &inputs, ap.theme, &actual)
    };
    match outcome {
        SaveOutcome::Invalid(errors) => {
            for (h, e) in ap.errors.iter().zip(&errors) {
                set_text_if_changed(*h, e.as_deref().unwrap_or(""));
            }
        }
        SaveOutcome::Unchanged => {
            for h in ap.errors {
                set_text_if_changed(h, "");
            }
            if reset {
                // Puede haber texto escrito sin guardar: vuelve al defecto.
                for (i, hex) in appearance::default_hex(ap.theme).iter().enumerate() {
                    show_color(&ap, i, hex);
                }
            }
            set_form_message("El tema no cambió.");
        }
        SaveOutcome::Saved(cfg) => {
            let msg = if reset {
                "Tema por defecto restaurado."
            } else {
                "Tema guardado."
            };
            config_written(&path, &cfg, msg.to_owned());
        }
        SaveOutcome::Failed(e) => set_form_message(&format!("No se pudo guardar el tema: {e}")),
    }
}

/// Aplica `f` al reloj `which` de la ventana de ajustes (si existe).
fn with_clock<R>(which: usize, f: impl FnOnce(&mut ClockCtl) -> R) -> Option<R> {
    with_state(|s| {
        let c = s.settings.as_mut()?.form.as_mut()?.clocks.get_mut(which)?;
        Some(f(c))
    })
    .flatten()
}

/// Notificación de un control del reloj `which`: flechas (clic), dígitos
/// (doble clic para escribir) y cuadros de texto (perdieron el foco).
fn on_clock_notify(which: usize, part: usize, code: u32) {
    match part {
        ids::CLK_HOUR_UP | ids::CLK_HOUR_DOWN | ids::CLK_MIN_UP | ids::CLK_MIN_DOWN
            if code == BN_CLICKED =>
        {
            clock_step(which, part)
        }
        ids::CLK_HOUR | ids::CLK_MIN if code == STN_DBLCLK => clock_edit_begin(which, part),
        ids::CLK_HOUR_EDIT | ids::CLK_MIN_EDIT if code == EN_KILLFOCUS => {
            clock_edit_end(which, true)
        }
        _ => {}
    }
}

/// Flechas ↑/↓: hora ±1, minuto ±5 (con envoltura 23:55 ↔ 00:00).
fn clock_step(which: usize, part: usize) {
    let shown = with_clock(which, |c| {
        let old = c.time;
        c.time = match part {
            ids::CLK_HOUR_UP => old.hour_up(),
            ids::CLK_HOUR_DOWN => old.hour_down(),
            ids::CLK_MIN_UP => old.minute_up(),
            _ => old.minute_down(),
        };
        (old, c.time, c.hour_h, c.minute_h)
    });
    if let Some((old, new, hour_h, minute_h)) = shown {
        // Solo se reescribe lo que cambió.
        if old.hour() != new.hour() {
            set_text(hour_h, &new.hour_text());
        }
        if old.minute() != new.minute() {
            set_text(minute_h, &new.minute_text());
        }
    }
}

/// Doble clic en un dígito: muestra el cuadro de texto encima, con foco y
/// todo seleccionado.
fn clock_edit_begin(which: usize, part: usize) {
    // Si se estaba escribiendo otra parte, se confirma primero.
    finish_any_edit(true);
    let target = with_clock(which, |c| {
        c.editing = Some(part);
        if part == ids::CLK_HOUR {
            (c.hour_h, c.hour_edit, c.time.hour_text())
        } else {
            (c.minute_h, c.minute_edit, c.time.minute_text())
        }
    });
    let Some((digits, edit, text)) = target else {
        return;
    };
    set_text(edit, &text);
    // SAFETY: `digits` y `edit` son controles vivos de la ventana de ajustes.
    unsafe {
        let _ = ShowWindow(digits, SW_HIDE);
        let _ = ShowWindow(edit, SW_SHOW);
        let _ = SetFocus(Some(edit));
        send_msg(edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
    }
}

/// Termina la escritura del reloj `which`: con `commit` toma lo escrito
/// (se redondea a múltiplo de 5 en los minutos; si no es válido, se conserva
/// la hora anterior) y vuelve a mostrar los dígitos grandes.
fn clock_edit_end(which: usize, commit: bool) {
    // `editing` pasa a `None` antes de ocultar el cuadro: el EN_KILLFOCUS que
    // provoca ocultarlo ya no encuentra nada que terminar.
    let state = with_clock(which, |c| {
        let part = c.editing.take()?;
        Some((
            part,
            c.hour_h,
            c.minute_h,
            c.hour_edit,
            c.minute_edit,
            c.time,
        ))
    })
    .flatten();
    let Some((part, hour_h, minute_h, hour_edit, minute_edit, time)) = state else {
        return;
    };
    let hour = part == ids::CLK_HOUR;
    let (digits, edit) = if hour {
        (hour_h, hour_edit)
    } else {
        (minute_h, minute_edit)
    };
    let typed = read_text(edit);
    let new = commit
        .then(|| {
            if hour {
                time.with_hour_text(&typed)
            } else {
                time.with_minute_text(&typed)
            }
        })
        .flatten()
        .unwrap_or(time);
    with_clock(which, |c| c.time = new);
    // SAFETY: `digits` y `edit` son controles vivos de la ventana de ajustes.
    unsafe {
        let _ = ShowWindow(edit, SW_HIDE);
        let _ = ShowWindow(digits, SW_SHOW);
    }
    set_text(hour_h, &new.hour_text());
    set_text(minute_h, &new.minute_text());
}

/// Termina la escritura que esté en curso en cualquier reloj. `true` si había
/// alguna (Enter/Esc la consumen en vez de crear la regla).
fn finish_any_edit(commit: bool) -> bool {
    let active = with_state(|s| {
        let f = s.settings.as_ref()?.form.as_ref()?;
        f.clocks.iter().position(|c| c.editing.is_some())
    })
    .flatten();
    match active {
        Some(which) => {
            clock_edit_end(which, commit);
            true
        }
        None => false,
    }
}

/// Rehace la ventana de ajustes en el mismo sitio (tras crear o eliminar una
/// regla) para que la lista esté al día, y muestra el mensaje de éxito.
pub(super) fn rebuild_settings() {
    let Some(old) = with_state(|s| {
        let mut p = s.settings.take()?;
        flush_pending(&mut p, &s.events);
        Some(p)
    })
    .flatten() else {
        return;
    };
    let mut r = RECT::default();
    // SAFETY: `old.hwnd` es nuestra ventana, aún viva.
    let visible = unsafe {
        let _ = GetWindowRect(old.hwnd, &mut r);
        IsWindowVisible(old.hwnd).as_bool()
    };
    destroy_state(old);
    let Some(p) = build_window(Kind::Settings, (r.left, r.top)) else {
        // No se pudo rehacer: se vuelve a crear al abrirla de nuevo.
        with_state(|s| s.settings_win = Default::default());
        return;
    };
    let hwnd = p.hwnd;
    let first_edit = p.form.as_ref().map(|f| f.nombre);
    with_state(|s| s.settings = Some(p));
    if let Some(text) = REBUILD_MESSAGE.with(|m| m.try_borrow_mut().ok().and_then(|mut m| m.take()))
    {
        set_form_message(&text);
    }
    // SAFETY: `hwnd` es la ventana recién creada, viva y de este hilo.
    unsafe {
        let _ = SetWindowPos(hwnd, None, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
        if visible {
            // Sin timer: la ventana de ajustes no repinta sola.
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            if let Some(h) = first_edit {
                let _ = SetFocus(Some(h));
            }
        }
    }
    on_auto_tick(hwnd);
}

/// Navegación por teclado (Tab, Mayús+Tab, Enter) dentro de la ventana de
/// ajustes: la misma `IsDialogMessageW` que usa Windows para los diálogos,
/// sobre los controles con `WS_TABSTOP` que ya tenía. `true` = mensaje consumido.
pub(super) fn settings_dialog_message(msg: &MSG) -> bool {
    // Solo mensajes de teclado (WM_KEYFIRST a WM_KEYLAST = 0x100 a 0x109).
    if msg.message.wrapping_sub(0x0100) > 9 {
        return false;
    }
    let Some(win) = with_state(|s| s.settings.as_ref().map(|p| p.hwnd)).flatten() else {
        return false;
    };
    // SAFETY: `win` es la ventana de ajustes viva y `msg` un mensaje del bucle.
    unsafe {
        (msg.hwnd == win || IsChild(win, msg.hwnd).as_bool())
            && IsDialogMessageW(win, msg).as_bool()
    }
}

fn paint_colors(win: HWND, hdc: HDC, hwnd_ctl: isize) -> Option<LRESULT> {
    paint_read(win.0 as isize, |info| {
        let color = if info.disabled_hwnds.contains(&hwnd_ctl) {
            info.disabled
        } else if info.error_hwnds.contains(&hwnd_ctl) {
            info.error
        } else if info.accent_hwnds.contains(&hwnd_ctl) {
            info.accent
        } else {
            info.text
        };
        // SAFETY: `hdc` lo entrega Windows para este mensaje.
        unsafe {
            SetTextColor(hdc, COLORREF(color));
            SetBkColor(hdc, COLORREF(info.background));
        }
        LRESULT(info.brush.0 as isize)
    })
}

unsafe extern "system" fn panel_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    window_proc(Kind::Popup, hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn settings_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    window_proc(Kind::Settings, hwnd, msg, wparam, lparam)
}

/// `wndproc` común: los clics, sliders y toggles son los mismos para el panel
/// y la ventana de ajustes; solo difieren el cierre y la pérdida de foco.
fn window_proc(kind: Kind, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            if let Some(b) = paint_read(hwnd.0 as isize, |i| i.brush) {
                let mut r = RECT::default();
                // SAFETY: el HDC llega en wparam y `r` es local.
                unsafe {
                    let _ = GetClientRect(hwnd, &mut r);
                    FillRect(HDC(wparam.0 as *mut _), &r, b);
                }
                return LRESULT(1);
            }
            // SAFETY: reenvío estándar.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_PAINT => {
            let look = paint_read(hwnd.0 as isize, |i| {
                (i.border, i.frame, i.separators.clone())
            });
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: par BeginPaint/EndPaint con estructura local; el pincel
            // temporal se borra antes de salir.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                if let Some((color, frame, separators)) = look {
                    let b = CreateSolidBrush(COLORREF(color));
                    if frame {
                        let mut r = RECT::default();
                        let _ = GetClientRect(hwnd, &mut r);
                        FrameRect(hdc, &r, b);
                    }
                    for sep in &separators {
                        FillRect(hdc, sep, b);
                    }
                    let _ = DeleteObject(HGDIOBJ(b.0));
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT => {
            match paint_colors(hwnd, HDC(wparam.0 as *mut _), lparam.0) {
                Some(r) => r,
                // SAFETY: reenvío estándar.
                None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
        }
        WM_DRAWITEM => {
            // SAFETY: durante este mensaje `lparam` apunta a un DRAWITEMSTRUCT válido.
            let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            let drawn = paint_read(hwnd.0 as isize, |i| match dis.CtlType.0 {
                skin::ODT_BUTTON => {
                    skin::draw_button(dis, &i.buttons);
                    true
                }
                skin::ODT_STATIC => {
                    let id = dis.hwndItem.0 as isize;
                    if let Some((_, c)) = i.swatches.iter().find(|(w, _)| *w == id) {
                        skin::draw_swatch(dis, *c, i.buttons.border);
                    }
                    true
                }
                _ => false,
            });
            if drawn == Some(true) {
                LRESULT(1)
            } else {
                // SAFETY: reenvío estándar.
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_HSCROLL => {
            let slider = HWND(lparam.0 as *mut _);
            // SAFETY: `slider` es el trackbar que notificó.
            let raw = unsafe { send_msg(slider, TBM_GETPOS, WPARAM(0), LPARAM(0)).0 };
            let ended = (wparam.0 & 0xFFFF) as u32 == TB_ENDTRACK;
            on_slider(slider, raw.clamp(0, 100) as u8, ended);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if (ids::THEME_EDIT_BASE..ids::THEME_EDIT_BASE + ids::THEME_ROWS).contains(&id) {
                on_theme_edit(id - ids::THEME_EDIT_BASE, code);
            } else if let Some((which, part)) = ids::clock_part(id) {
                on_clock_notify(which, part, code);
            } else if code == BN_CLICKED {
                match id {
                    ids::CHECK => on_check(HWND(lparam.0 as *mut _)),
                    ids::PAUSE => on_pause(),
                    ids::APPLY => on_apply(),
                    ids::SETTINGS => on_settings_button(),
                    ids::FORM_CREATE => on_create_rule(),
                    ids::THEME_RESET => on_theme_apply(true),
                    ids::THEME_SAVE => on_theme_apply(false),
                    // Enter: confirma la hora que se está escribiendo o, si no
                    // hay ninguna, crea la regla. Esc: descarta lo escrito.
                    ID_OK => {
                        if theme_edit_has_focus() {
                            on_theme_apply(false);
                        } else if !finish_any_edit(true) {
                            on_create_rule();
                        }
                    }
                    ID_CANCEL => {
                        finish_any_edit(false);
                    }
                    i if (ids::PROFILE_BASE..ids::PROFILE_BASE + MAX_PROFILES_SHOWN)
                        .contains(&i) =>
                    {
                        on_profile(i - ids::PROFILE_BASE)
                    }
                    i if (ids::RULE_BASE..ids::RULE_BASE + MAX_RULES_SHOWN).contains(&i) => {
                        on_rule(i - ids::RULE_BASE, HWND(lparam.0 as *mut _))
                    }
                    i if (ids::DELETE_BASE..ids::DELETE_BASE + MAX_RULES_SHOWN).contains(&i) => {
                        on_delete_rule(i - ids::DELETE_BASE)
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_FLUSH {
                on_timer(hwnd);
            } else if wparam.0 == TIMER_AUTO {
                on_auto_tick(hwnd);
            }
            LRESULT(0)
        }
        WM_ACTIVATE if kind == Kind::Popup => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                // Cierre diferido: no se destruye la ventana dentro de su
                // propio WM_ACTIVATE.
                let host = paint_read(hwnd.0 as isize, |i| i.host);
                if let Some(h) = host {
                    // SAFETY: PostMessageW es segura; falla sin efecto si la
                    // ventana anfitriona ya no existe.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(h as *mut _)),
                            WM_UI_CLOSE_PANEL,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
            LRESULT(0)
        }
        // La X / Alt+F4 de la ventana de ajustes la oculta, nunca la destruye.
        WM_CLOSE if kind == Kind::Settings => {
            on_settings_close(hwnd);
            LRESULT(0)
        }
        WM_SIZE if kind == Kind::Settings => {
            on_settings_size(wparam);
            // SAFETY: reenvío estándar.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        // SAFETY: reenvío estándar de mensajes no tratados.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
