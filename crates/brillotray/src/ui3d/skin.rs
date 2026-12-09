//! Dibujo propio de controles con el tema de `[tema]` (T20c). Solo Windows.
//!
//! Los botones y casillas nativos no admiten color: cuando el tema define
//! colores de botón, los botones se crean `BS_OWNERDRAW` y se pintan aquí.
//! También dibuja las muestras de color de "Apariencia".

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, DrawTextW, FillRect, FrameRect, SelectObject, SetBkMode,
    SetTextColor, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HGDIOBJ, TRANSPARENT,
};
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;

use super::panel::{read_text, send_msg};
use super::theme::Rgb;

/// `BS_OWNERDRAW`: el padre dibuja el botón (`WM_DRAWITEM`).
pub(super) const BS_OWNERDRAW: u32 = 0x0B;
/// `SS_OWNERDRAW`: el padre dibuja la etiqueta (`WM_DRAWITEM`).
pub(super) const SS_OWNERDRAW: u32 = 0x0D;
/// `DRAWITEMSTRUCT::CtlType` de un botón.
pub(super) const ODT_BUTTON: u32 = 4;
/// `DRAWITEMSTRUCT::CtlType` de una etiqueta.
pub(super) const ODT_STATIC: u32 = 5;
const ODS_SELECTED: u32 = 0x0001;
const ODS_DISABLED: u32 = 0x0004;
const ODS_FOCUS: u32 = 0x0010;
const WM_GETFONT: u32 = 0x0031;

/// Colores con que se dibuja un botón.
#[derive(Clone, Copy, Debug)]
pub(super) struct ButtonColors {
    pub bg: Rgb,
    pub text: Rgb,
    pub disabled: Rgb,
    pub border: Rgb,
    /// Borde del botón con el foco.
    pub accent: Rgb,
}

/// ¿Es oscuro `bg`? Decide si los controles nativos usan su estilo oscuro.
pub(super) fn is_dark(bg: Rgb) -> bool {
    let lum = u32::from(bg.0) * 299 + u32::from(bg.1) * 587 + u32::from(bg.2) * 114;
    lum / 1000 < 128
}

/// Color de los mensajes de error, según el fondo sea oscuro o claro.
pub(super) fn error_color(dark: bool) -> Rgb {
    if dark {
        Rgb(255, 120, 120)
    } else {
        Rgb(176, 32, 32)
    }
}

fn fill(dis: &DRAWITEMSTRUCT, color: Rgb) {
    // SAFETY: `hDC` lo entrega Windows para este `WM_DRAWITEM`; el pincel se
    // borra antes de salir.
    unsafe {
        let b = CreateSolidBrush(COLORREF(color.colorref()));
        FillRect(dis.hDC, &dis.rcItem, b);
        let _ = DeleteObject(HGDIOBJ(b.0));
    }
}

fn frame(dis: &DRAWITEMSTRUCT, color: Rgb) {
    // SAFETY: igual que `fill`.
    unsafe {
        let b = CreateSolidBrush(COLORREF(color.colorref()));
        FrameRect(dis.hDC, &dis.rcItem, b);
        let _ = DeleteObject(HGDIOBJ(b.0));
    }
}

/// Dibuja un botón: fondo, borde (acento con el foco) y texto centrado.
pub(super) fn draw_button(dis: &DRAWITEMSTRUCT, c: &ButtonColors) {
    let state = dis.itemState.0;
    let disabled = state & ODS_DISABLED != 0;
    let bg = if state & ODS_SELECTED != 0 {
        c.bg.mix(c.text)
    } else {
        c.bg
    };
    fill(dis, bg);
    frame(
        dis,
        if state & ODS_FOCUS != 0 {
            c.accent
        } else {
            c.border
        },
    );
    let text = read_text(dis.hwndItem);
    let mut units: Vec<u16> = text.encode_utf16().collect();
    let mut r: RECT = dis.rcItem;
    // SAFETY: `hDC` es válido durante el mensaje; la fuente del control se
    // selecciona y se restaura antes de salir.
    unsafe {
        let font = send_msg(
            dis.hwndItem,
            WM_GETFONT,
            windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(0),
        )
        .0;
        let old = (font != 0).then(|| SelectObject(dis.hDC, HGDIOBJ(font as *mut _)));
        SetBkMode(dis.hDC, TRANSPARENT);
        SetTextColor(
            dis.hDC,
            COLORREF(if disabled { c.disabled } else { c.text }.colorref()),
        );
        DrawTextW(
            dis.hDC,
            &mut units,
            &mut r,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if let Some(old) = old {
            SelectObject(dis.hDC, old);
        }
    }
}

/// Dibuja una muestra de color con su borde.
pub(super) fn draw_swatch(dis: &DRAWITEMSTRUCT, color: Rgb, border: Rgb) {
    fill(dis, color);
    frame(dis, border);
}
