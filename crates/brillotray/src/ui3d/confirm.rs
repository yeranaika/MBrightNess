//! Cuadro de confirmación Sí/No con el tema (T20c). Solo Windows.
//!
//! `MessageBoxW` no admite colores, así que las confirmaciones usan esta
//! ventana modal propia, con la disposición de `layout::confirm_layout`.
//! "No" es el botón por defecto (foco inicial, Enter y Esc responden "No").

use std::cell::{Cell, RefCell};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, SetBkColor, SetTextColor, HBRUSH, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{SetWindowTheme, DRAWITEMSTRUCT};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowRect, IsDialogMessageW, LoadCursorW, PostQuitMessage, RegisterClassExW,
    SetForegroundWindow, ShowWindow, TranslateMessage, BS_PUSHBUTTON, HMENU, IDC_ARROW, MSG,
    SW_SHOW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN,
    WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_ERASEBKGND, WM_SETFONT, WNDCLASSEXW, WS_CAPTION, WS_CHILD,
    WS_EX_DLGMODALFRAME, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use super::appearance::Look;
use super::layout::{confirm_layout, BASE_DPI};
use super::panel::{send_msg, system_font, wide};
use super::skin::{is_dark, ButtonColors, BS_OWNERDRAW, ODT_BUTTON};

/// Ids de los botones (los mismos valores que `IDYES` / `IDNO`).
const ID_YES: usize = 6;
const ID_NO: usize = 7;
/// Enter y Esc dentro de un diálogo.
const ID_OK: usize = 1;
const ID_CANCEL: usize = 2;
const SS_LEFT: u32 = 0x0000;
const SS_NOPREFIX: u32 = 0x0080;

/// Lo que la `wndproc` del cuadro necesita para pintar.
struct Dialog {
    brush: HBRUSH,
    text: u32,
    background: u32,
    buttons: ButtonColors,
    yes: HWND,
}

thread_local! {
    static DIALOG: RefCell<Option<Dialog>> = const { RefCell::new(None) };
    /// Respuesta dada; `None` mientras el cuadro sigue abierto.
    static ANSWER: Cell<Option<bool>> = const { Cell::new(None) };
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
                lpfnWndProc: Some(confirm_proc),
                hInstance: module.into(),
                lpszClassName: w!("BrilloTrayConfirm"),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassExW(&wc);
        }
    });
}

/// Pregunta Sí/No sobre `owner` con los colores de `look`. `Some(true)` si
/// el usuario acepta; `None` si no se pudo crear el cuadro (el llamador
/// puede caer a `MessageBoxW`).
pub(super) fn ask(owner: HWND, caption: &str, text: &str, look: &Look) -> Option<bool> {
    register_class();
    // SAFETY: todo cuelga de la ventana `hwnd`, creada y destruida aquí; las
    // cadenas anchas viven durante cada llamada; el estado de la app no está
    // prestado (el bucle modal despacha mensajes de otras ventanas).
    unsafe {
        let dpi = match GetDpiForWindow(owner) {
            0 => BASE_DPI,
            d => d,
        };
        let lay = confirm_layout(dpi);
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: lay.width,
            bottom: lay.height,
        };
        let _ = AdjustWindowRectExForDpi(&mut frame, style, false, WS_EX_DLGMODALFRAME, dpi);
        let (ww, wh) = (frame.right - frame.left, frame.bottom - frame.top);
        let mut o = RECT::default();
        let _ = GetWindowRect(owner, &mut o);
        let x = o.left + ((o.right - o.left) - ww) / 2;
        let y = o.top + ((o.bottom - o.top) - wh) / 2;
        let module = GetModuleHandleW(None).ok()?;
        let hinst = module.into();
        let title = wide(caption);
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            w!("BrilloTrayConfirm"),
            PCWSTR(title.as_ptr()),
            style,
            x,
            y,
            ww,
            wh,
            Some(owner),
            None,
            Some(hinst),
            None,
        )
        .ok()?;

        let palette = look.palette;
        let font = system_font(dpi, false);
        let font_w = WPARAM(font.map_or(0, |f| f.0 as usize));
        let child =
            |class: PCWSTR, text: &str, style: WINDOW_STYLE, r: &super::layout::Rect, id| {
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
                send_msg(h, WM_SETFONT, font_w, LPARAM(1));
                h
            };
        child(
            w!("STATIC"),
            &text.replace('\n', "\r\n"),
            WINDOW_STYLE(SS_LEFT | SS_NOPREFIX),
            &lay.text,
            0,
        );
        let push = WINDOW_STYLE(if look.custom_buttons {
            BS_OWNERDRAW
        } else {
            BS_PUSHBUTTON as u32
        }) | WS_TABSTOP;
        let yes = child(w!("BUTTON"), "Sí", push, &lay.yes, ID_YES);
        let no = child(w!("BUTTON"), "No", push, &lay.no, ID_NO);
        if is_dark(palette.background) && !look.custom_buttons {
            for h in [yes, no] {
                let _ = SetWindowTheme(h, w!("DarkMode_Explorer"), PCWSTR::null());
            }
        }

        let brush = CreateSolidBrush(COLORREF(palette.background.colorref()));
        DIALOG.with(|d| {
            *d.borrow_mut() = Some(Dialog {
                brush,
                text: palette.text.colorref(),
                background: palette.background.colorref(),
                buttons: ButtonColors {
                    bg: palette.button_bg,
                    text: palette.button_text,
                    disabled: palette.text_disabled,
                    border: palette.border,
                    accent: palette.accent,
                },
                yes,
            });
        });
        ANSWER.with(|a| a.set(None));

        let _ = EnableWindow(owner, false);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(no));
        let mut msg = MSG::default();
        while ANSWER.with(Cell::get).is_none() {
            let r = GetMessageW(&mut msg, None, 0, 0).0;
            if r == 0 {
                // WM_QUIT: se reenvía para que el bucle principal también salga.
                PostQuitMessage(msg.wParam.0 as i32);
                ANSWER.with(|a| a.set(Some(false)));
                break;
            }
            if r < 0 {
                ANSWER.with(|a| a.set(Some(false)));
                break;
            }
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // Se rehabilita el dueño antes de destruir para no perder la activación.
        let _ = EnableWindow(owner, true);
        let _ = DestroyWindow(hwnd);
        let _ = SetForegroundWindow(owner);
        DIALOG.with(|d| d.borrow_mut().take());
        let _ = DeleteObject(HGDIOBJ(brush.0));
        if let Some(f) = font {
            let _ = DeleteObject(HGDIOBJ(f.0));
        }
        Some(ANSWER.with(Cell::get).unwrap_or(false))
    }
}

fn answer(yes: bool) {
    ANSWER.with(|a| a.set(Some(yes)));
}

unsafe extern "system" fn confirm_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            let brush = DIALOG.with(|d| d.try_borrow().ok()?.as_ref().map(|d| d.brush));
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
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hit = DIALOG.with(|d| {
                let d = d.try_borrow().ok()?;
                let d = d.as_ref()?;
                // SAFETY: `hdc` lo entrega Windows para este mensaje.
                unsafe {
                    SetTextColor(HDC(wparam.0 as *mut _), COLORREF(d.text));
                    SetBkColor(HDC(wparam.0 as *mut _), COLORREF(d.background));
                }
                Some(LRESULT(d.brush.0 as isize))
            });
            // SAFETY: reenvío estándar si no hay estado.
            hit.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
        WM_DRAWITEM => {
            // SAFETY: `lparam` apunta a un DRAWITEMSTRUCT válido durante el mensaje.
            let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            let drawn = DIALOG.with(|d| {
                let d = d.try_borrow().ok()?;
                let d = d.as_ref()?;
                (dis.CtlType.0 == ODT_BUTTON).then(|| super::skin::draw_button(dis, &d.buttons))
            });
            if drawn.is_some() {
                LRESULT(1)
            } else {
                // SAFETY: reenvío estándar.
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_COMMAND => {
            match wparam.0 & 0xFFFF {
                ID_YES => answer(true),
                ID_NO | ID_CANCEL => answer(false),
                // Enter: el botón con el foco; sin foco conocido, "No".
                ID_OK => {
                    // SAFETY: GetFocus no tiene precondiciones.
                    let focus = unsafe { GetFocus() };
                    let yes = DIALOG.with(|d| {
                        d.try_borrow()
                            .ok()
                            .and_then(|d| d.as_ref().map(|d| d.yes))
                            .is_some_and(|h| h == focus)
                    });
                    answer(yes);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            answer(false);
            LRESULT(0)
        }
        // SAFETY: reenvío estándar de mensajes no tratados.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
