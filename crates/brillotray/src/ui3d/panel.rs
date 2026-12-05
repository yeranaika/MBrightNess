//! Panel emergente sin bordes junto a la bandeja (RF-06): un `TRACKBAR_CLASS`
//! por monitor, su porcentaje y la casilla "Mover juntos". Solo Windows.
//!
//! * Se crea al abrir y se destruye al cerrar: así toma el DPI y el tema
//!   vigentes cada vez (RNF-11, RNF-12) y en reposo no ocupa nada (RNF-02).
//! * Todas las medidas salen de `layout` en píxeles físicos (PerMonitorV2).
//! * Los cambios del slider pasan por `RowThrottles` (RF-07): máximo un
//!   `Event::Manual` cada 100 ms por monitor, y el valor final siempre sale.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use brillo_core::engine::Event;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreateSolidBrush, DeleteObject, EndPaint, FillRect, FrameRect,
    GetMonitorInfoW, GetStockObject, MonitorFromPoint, SetBkColor, SetTextColor, DEFAULT_GUI_FONT,
    HBRUSH, HDC, HFONT, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    SetWindowTheme, TBS_HORZ, TBS_NOTICKS, TB_ENDTRACK, TRACKBAR_CLASS,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, SystemParametersInfoForDpi, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetCapture, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, KillTimer, PostMessageW,
    RegisterClassExW, SetForegroundWindow, SetTimer, SetWindowTextW, ShowWindow, BM_GETCHECK,
    BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, HMENU, NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS,
    SW_SHOW, WA_INACTIVE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_COMMAND, WM_CTLCOLORBTN,
    WM_CTLCOLORSTATIC, WM_ERASEBKGND, WM_HSCROLL, WM_PAINT, WM_SETFONT, WM_TIMER, WNDCLASSEXW,
    WS_CHILD, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
};

use super::layout::{detect_edge, panel_layout, place_panel, Rect as LRect, BASE_DPI};
use super::model::PanelModel;
use super::theme::{system_theme, Palette, Theme};
use super::throttle::RowThrottles;
use super::tray::{self, with_state, WM_UI_CLOSE_PANEL};

const TIMER_FLUSH: usize = 1;
const ID_CHECK: usize = 100;
const ID_SLIDER_BASE: usize = 200;

pub(super) struct PanelState {
    hwnd: HWND,
    pub(super) model: PanelModel,
    pub(super) throttles: RowThrottles,
    sliders: Vec<HWND>,
    pct_labels: Vec<HWND>,
    brush: HBRUSH,
    font: Option<HFONT>,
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
    disabled_hwnds: Vec<isize>,
    host: isize,
}

thread_local! {
    static PAINT: RefCell<Option<PaintInfo>> = const { RefCell::new(None) };
}

const WM_USER: u32 = 0x0400;
// Estilos de STATIC que el crate no expone.
const SS_LEFT: u32 = 0x0000;
const SS_RIGHT: u32 = 0x0002;
const SS_NOPREFIX: u32 = 0x0080;
const TBM_GETPOS: u32 = WM_USER;
const TBM_SETPOS: u32 = WM_USER + 5;
const TBM_SETRANGE: u32 = WM_USER + 6;

/// `SendMessageW` con `WPARAM`/`LPARAM` sin envolver; devuelve el resultado.
///
/// # Safety
/// `h` debe ser una ventana viva de este hilo y los parámetros válidos para `msg`.
unsafe fn send_msg(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: delegado al llamador.
    unsafe { windows::Win32::UI::WindowsAndMessaging::SendMessageW(h, msg, Some(w), Some(l)) }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn set_text(h: HWND, text: &str) {
    let t = wide(text);
    // SAFETY: `t` está terminado en NUL y vive durante la llamada.
    unsafe {
        let _ = SetWindowTextW(h, PCWSTR(t.as_ptr()));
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

/// Fuente del sistema (la de los cuadros de diálogo) al DPI dado.
fn system_font(dpi: u32) -> Option<HFONT> {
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
        let f = CreateFontIndirectW(&ncm.lfMessageFont);
        if f.is_invalid() {
            None
        } else {
            Some(f)
        }
    }
}

fn register_class() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: clase con wndproc estática y nombre literal.
        unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return;
            };
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(panel_proc),
                hInstance: module.into(),
                lpszClassName: w!("BrilloTrayPanel"),
                ..Default::default()
            };
            RegisterClassExW(&wc);
        }
    });
}

/// Abre el panel junto a `anchor` (posición del icono en pantalla).
pub(super) fn open(anchor: (i32, i32)) {
    let started = Instant::now();
    if with_state(|s| s.panel.is_some()).unwrap_or(true) {
        return;
    }
    let monitors = tray::monitors_snapshot();
    let Some((host, link_all)) = with_state(|s| (s.hwnd, s.link_all)) else {
        return;
    };
    let model = PanelModel::from_monitors(&monitors, link_all);
    let theme = system_theme();
    let palette = Palette::for_theme(theme);
    let (dpi, monitor, work) = monitor_geometry(anchor);
    let layout = panel_layout(model.rows.len(), dpi);
    let pos = place_panel(
        (layout.width, layout.height),
        anchor,
        detect_edge(monitor, work),
        work,
        dpi,
    );

    register_class();
    // SAFETY: todas las ventanas hijas se crean sobre `hwnd` y mueren con él;
    // las cadenas anchas viven hasta el final de cada llamada; el estado no
    // está prestado durante las llamadas (las wndproc caen a DefWindowProcW).
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let hinst = module.into();
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("BrilloTrayPanel"),
            w!("BrilloTray"),
            WS_POPUP | WS_CLIPCHILDREN,
            pos.0,
            pos.1,
            layout.width,
            layout.height,
            Some(host),
            None,
            Some(hinst),
            None,
        ) else {
            return;
        };

        let font = system_font(dpi);
        let font_wparam = WPARAM(
            font.map(|f| f.0 as usize)
                .unwrap_or_else(|| GetStockObject(DEFAULT_GUI_FONT).0 as usize),
        );
        let dark = theme == Theme::Dark;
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

        let mut sliders = Vec::new();
        let mut pct_labels = Vec::new();
        let mut disabled_hwnds = Vec::new();
        if model.rows.is_empty() {
            let r = &layout.rows[0];
            let area = LRect {
                right: r.percent.right,
                ..r.label
            };
            let h = child(
                w!("STATIC"),
                "No se detectaron monitores",
                WINDOW_STYLE(SS_LEFT | SS_NOPREFIX),
                &area,
                0,
            );
            disabled_hwnds.push(h.0 as isize);
        }
        for (i, row) in model.rows.iter().enumerate() {
            let r = &layout.rows[i];
            let name = child(
                w!("STATIC"),
                &row.label,
                WINDOW_STYLE(SS_LEFT | SS_NOPREFIX),
                &r.label,
                0,
            );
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
                ID_SLIDER_BASE + i,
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
        let check = child(
            w!("BUTTON"),
            "Mover juntos",
            WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP,
            &layout.check,
            ID_CHECK,
        );
        send_msg(
            check,
            BM_SETCHECK,
            WPARAM(usize::from(model.link_all)),
            LPARAM(0),
        );
        if dark {
            let _ = SetWindowTheme(check, w!("DarkMode_Explorer"), PCWSTR::null());
        }

        let brush = CreateSolidBrush(COLORREF(palette.background.colorref()));
        PAINT.with(|p| {
            *p.borrow_mut() = Some(PaintInfo {
                brush,
                text: palette.text.colorref(),
                disabled: palette.text_disabled.colorref(),
                background: palette.background.colorref(),
                border: palette.border.colorref(),
                disabled_hwnds,
                host: host.0 as isize,
            });
        });
        let first_enabled = model
            .rows
            .iter()
            .position(|r| r.enabled)
            .and_then(|i| sliders.get(i).copied());
        let rows = model.rows.len();
        with_state(|s| {
            s.panel = Some(PanelState {
                hwnd,
                model,
                throttles: RowThrottles::new(rows),
                sliders,
                pct_labels,
                brush,
                font,
            });
        });

        let _ = ShowWindow(hwnd, SW_SHOW);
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
        let pending = p.throttles.flush_all(Instant::now());
        let actions = p.model.actions_for(&pending);
        if !actions.is_empty() {
            let _ = s.events.send(Event::Manual { actions });
        }
        s.link_all = p.model.link_all;
        s.last_close = Some(Instant::now());
        Some(p)
    })
    .flatten();
    let Some(p) = taken else { return };
    // SAFETY: `p.hwnd` es nuestro; los objetos GDI se borran después de
    // destruir la ventana que los usaba.
    unsafe {
        let _ = KillTimer(Some(p.hwnd), TIMER_FLUSH);
        let _ = DestroyWindow(p.hwnd);
        let _ = DeleteObject(HGDIOBJ(p.brush.0));
        if let Some(f) = p.font {
            let _ = DeleteObject(HGDIOBJ(f.0));
        }
    }
    PAINT.with(|c| {
        if let Ok(mut c) = c.try_borrow_mut() {
            *c = None;
        }
    });
}

/// Actualiza porcentajes del panel abierto tras un cambio externo (reglas,
/// CLI). No hace nada mientras el usuario arrastra un slider.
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
        let p = s.panel.as_mut()?;
        if monitors.len() != p.model.rows.len() {
            return None;
        }
        let mut out = Vec::new();
        for (i, m) in monitors.iter().enumerate() {
            let pct = m.brightness.unwrap_or(0).min(100);
            let row = &mut p.model.rows[i];
            if row.enabled && row.percent != pct {
                row.percent = pct;
                out.push((p.sliders[i], p.pct_labels[i], pct, row.percent_text()));
            }
        }
        Some(out)
    })
    .flatten()
    .unwrap_or_default();
    for (slider, label, pct, text) in updates {
        // SAFETY: handles de controles vivos del panel abierto.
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
        Some(SliderUpdate {
            texts,
            positions,
            timer_ms,
            panel: p.hwnd,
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
        let p = s.panel.as_mut()?;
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
    with_state(|s| {
        s.link_all = checked;
        if let Some(p) = s.panel.as_mut() {
            p.model.link_all = checked;
        }
    });
}

fn paint_colors(hdc: HDC, hwnd_ctl: isize) -> Option<LRESULT> {
    PAINT.with(|c| {
        let c = c.try_borrow().ok()?;
        let info = c.as_ref()?;
        let color = if info.disabled_hwnds.contains(&hwnd_ctl) {
            info.disabled
        } else {
            info.text
        };
        // SAFETY: `hdc` lo entrega Windows para este mensaje.
        unsafe {
            SetTextColor(hdc, COLORREF(color));
            SetBkColor(hdc, COLORREF(info.background));
        }
        Some(LRESULT(info.brush.0 as isize))
    })
}

unsafe extern "system" fn panel_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            let brush = PAINT.with(|c| c.try_borrow().ok()?.as_ref().map(|i| i.brush));
            if let Some(b) = brush {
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
            let border = PAINT.with(|c| c.try_borrow().ok()?.as_ref().map(|i| i.border));
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: par BeginPaint/EndPaint con estructura local; el pincel
            // temporal se borra antes de salir.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                if let Some(color) = border {
                    let mut r = RECT::default();
                    let _ = GetClientRect(hwnd, &mut r);
                    let b = CreateSolidBrush(COLORREF(color));
                    FrameRect(hdc, &r, b);
                    let _ = DeleteObject(HGDIOBJ(b.0));
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            match paint_colors(HDC(wparam.0 as *mut _), lparam.0) {
                Some(r) => r,
                // SAFETY: reenvío estándar.
                None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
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
            if id == ID_CHECK && code == BN_CLICKED {
                on_check(HWND(lparam.0 as *mut _));
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_FLUSH {
                on_timer(hwnd);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                // Cierre diferido: no se destruye la ventana dentro de su
                // propio WM_ACTIVATE.
                let host = PAINT.with(|c| c.try_borrow().ok()?.as_ref().map(|i| i.host));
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
        // SAFETY: reenvío estándar de mensajes no tratados.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
