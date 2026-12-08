//! Icono de bandeja (`Shell_NotifyIconW`), menú contextual y bucle de
//! mensajes del hilo UI. Solo Windows.
//!
//! Regla de oro de este módulo: el estado vive en un `RefCell` de hilo y
//! **nunca** se mantiene prestado mientras se llama a Win32 (casi toda llamada
//! puede reentrar en una `wndproc`). Las `wndproc` usan `try_borrow_mut` y, si
//! el estado está ocupado, caen a `DefWindowProcW`.

use std::cell::RefCell;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use brillo_core::engine::Event;
use brillo_core::ipc::IpcRequest;
use brillo_core::model::MonitorInfo;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_WARNING,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_POPUPOPEN, NOTIFYICONDATAW,
    NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, TrackPopupMenu,
    TranslateMessage, HICON, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG, SM_CXSMICON, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONUP, WM_NULL,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use super::icon::create_sun_icon;
use super::model::{menu_entries, tooltip, MenuAction, MenuEntry};
use super::window_state::WinState;
use super::{panel, UiContext, UiError, UiHandle, UiMessage};

/// Mensaje de devolución de llamada del icono.
const WM_TRAY: u32 = WM_APP + 1;
const WM_UI_REFRESH: u32 = WM_APP + 2;
const WM_UI_SHOW: u32 = WM_APP + 3;
const WM_UI_QUIT: u32 = WM_APP + 4;
const WM_UI_NOTIFY: u32 = WM_APP + 6;
/// Lo envía el panel al perder el foco (cierre diferido, sin reentrada).
pub(super) const WM_UI_CLOSE_PANEL: u32 = WM_APP + 5;
/// Rehacer la ventana de ajustes tras crear una regla (T15).
pub(super) const WM_UI_REBUILD_SETTINGS: u32 = WM_APP + 7;
/// `NIN_KEYSELECT`: icono activado con el teclado (no está en el crate).
const NIN_KEYSELECT: u32 = 0x401;
const TRAY_UID: u32 = 1;
/// Tras cerrarse el panel por perder foco, un clic en el icono dentro de este
/// plazo es el mismo clic que lo cerró: no se reabre.
const REOPEN_GUARD: Duration = Duration::from_millis(300);

pub(super) struct UiState {
    pub(super) events: std::sync::mpsc::Sender<Event>,
    pub(super) monitors: Option<Box<dyn FnMut() -> Vec<MonitorInfo>>>,
    pub(super) on_action: Option<Box<dyn FnMut(MenuAction)>>,
    pub(super) autostart: Option<Box<dyn FnMut() -> bool>>,
    pub(super) on_panel_opened: Option<Box<dyn FnMut(Duration)>>,
    pub(super) handle: UiHandle,
    pub(super) hwnd: HWND,
    icon: Option<HICON>,
    taskbar_created: u32,
    pub(super) paused: bool,
    pub(super) panel: Option<panel::PanelState>,
    /// Ventana de ajustes independiente (T14): se crea una vez y se oculta.
    pub(super) settings: Option<panel::PanelState>,
    /// Ciclo de vida de la ventana de ajustes (lógica pura).
    pub(super) settings_win: WinState,
    pub(super) last_close: Option<Instant>,
    /// Estado de "Mover juntos" (se conserva entre aperturas).
    pub(super) link_all: bool,
}

thread_local! {
    static STATE: RefCell<Option<UiState>> = const { RefCell::new(None) };
}

/// Ejecuta `f` con el estado si no está prestado; si no, devuelve `None`.
pub(super) fn with_state<R>(f: impl FnOnce(&mut UiState) -> R) -> Option<R> {
    STATE.with(|s| {
        let mut guard = s.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    })
}

/// Envía un mensaje de la API pública a la ventana anfitriona.
pub(super) fn post(hwnd: isize, msg: UiMessage) {
    let m = match msg {
        UiMessage::Refresh => WM_UI_REFRESH,
        UiMessage::ShowPanel => WM_UI_SHOW,
        UiMessage::Quit => WM_UI_QUIT,
        UiMessage::Notify => WM_UI_NOTIFY,
    };
    // SAFETY: PostMessageW es segura entre hilos; si la ventana ya no existe
    // simplemente falla y se ignora.
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), m, WPARAM(0), LPARAM(0));
    }
}

/// Lista de monitores actual, llamando al cierre de la integración sin tener
/// el estado prestado.
pub(super) fn monitors_snapshot() -> Vec<MonitorInfo> {
    let Some(mut f) = with_state(|s| s.monitors.take()).flatten() else {
        return Vec::new();
    };
    let list = f();
    with_state(|s| s.monitors = Some(f));
    list
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn icon_size() -> u32 {
    // SAFETY: GetSystemMetrics no tiene precondiciones.
    let px = unsafe { GetSystemMetrics(SM_CXSMICON) };
    if px > 0 {
        px as u32
    } else {
        16
    }
}

fn notify_data(hwnd: HWND, icon: Option<HICON>, tip: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: WM_TRAY,
        ..Default::default()
    };
    if let Some(i) = icon {
        nid.uFlags |= NIF_ICON;
        nid.hIcon = i;
    }
    for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
        *dst = src;
    }
    // Garantiza el NUL final aunque el texto llene el búfer.
    if let Some(last) = nid.szTip.last_mut() {
        *last = 0;
    }
    nid
}

fn add_icon(hwnd: HWND, icon: Option<HICON>, tip: &str) {
    let mut nid = notify_data(hwnd, icon, tip);
    // SAFETY: `nid` es una estructura local completamente inicializada.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
    }
}

/// Actualiza el tooltip con el brillo actual de cada monitor.
pub(super) fn refresh_tooltip() {
    let mons = monitors_snapshot();
    let tip = tooltip(&mons);
    if let Some((hwnd, icon)) = with_state(|s| (s.hwnd, s.icon)) {
        let nid = notify_data(hwnd, icon, &tip);
        // SAFETY: estructura local válida.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

/// Muestra como globo todos los avisos que otros hilos dejaron pendientes.
fn show_pending_notices() {
    let Some((hwnd, icon, handle)) = with_state(|s| (s.hwnd, s.icon, s.handle.clone())) else {
        return;
    };
    for text in handle.take_notices() {
        let mut nid = notify_data(hwnd, icon, "");
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_WARNING;
        for (dst, src) in nid.szInfoTitle.iter_mut().zip("MBrightNess".encode_utf16()) {
            *dst = src;
        }
        for (dst, src) in nid.szInfo.iter_mut().zip(text.encode_utf16()) {
            *dst = src;
        }
        // Garantiza el NUL final aunque el texto llene el búfer.
        if let Some(last) = nid.szInfo.last_mut() {
            *last = 0;
        }
        // SAFETY: estructura local completamente inicializada.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

fn send(event: Event) {
    with_state(|s| {
        let _ = s.events.send(event);
    });
}

fn dispatch(action: MenuAction, anchor: (i32, i32)) {
    match action {
        MenuAction::OpenPanel => panel::open(anchor),
        MenuAction::OpenSettings => panel::open_settings(),
        MenuAction::TogglePause => {
            let paused = with_state(|s| {
                s.paused = !s.paused;
                s.paused
            })
            .unwrap_or(false);
            send(if paused {
                Event::PauseAuto
            } else {
                Event::ResumeAuto
            });
        }
        MenuAction::ApplyNow => {
            let (tx, _rx) = channel();
            send(Event::Ipc(IpcRequest::Apply, tx));
        }
        MenuAction::Profile(i) => {
            let actions = with_state(|s| s.handle.profile_actions(i)).flatten();
            if let Some(actions) = actions {
                send(Event::Manual { actions });
            }
        }
        MenuAction::Quit => {
            send(Event::Quit);
            // SAFETY: sin precondiciones; termina el bucle de mensajes.
            unsafe { PostQuitMessage(0) };
        }
        MenuAction::EditRules | MenuAction::OpenLogs | MenuAction::ToggleAutostart => {
            if let Some(mut f) = with_state(|s| s.on_action.take()).flatten() {
                f(action);
                with_state(|s| s.on_action = Some(f));
            }
        }
    }
}

fn autostart_enabled() -> bool {
    let Some(mut f) = with_state(|s| s.autostart.take()).flatten() else {
        return false;
    };
    let v = f();
    with_state(|s| s.autostart = Some(f));
    v
}

fn show_menu(hwnd: HWND, anchor: (i32, i32)) {
    let (names, paused) = match with_state(|s| (s.handle.profile_names(), s.paused)) {
        Some(v) => v,
        None => return,
    };
    let entries = menu_entries(&names, paused, autostart_enabled());
    // SAFETY: menú creado y destruido aquí; las cadenas anchas viven hasta
    // después de AppendMenuW (que las copia). TrackPopupMenu es modal y
    // reentra en nuestras wndproc, por eso el estado no está prestado.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for e in &entries {
            match e {
                MenuEntry::Separator => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                MenuEntry::Item {
                    action,
                    label,
                    checked,
                } => {
                    let text = wide(label);
                    let flags = if *checked {
                        MF_STRING | MF_CHECKED
                    } else {
                        MF_STRING
                    };
                    let _ = AppendMenuW(menu, flags, action.cmd() as usize, PCWSTR(text.as_ptr()));
                }
            }
        }
        // Obligatorio para que el menú se cierre al hacer clic fuera.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            anchor.0,
            anchor.1,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        if cmd.0 > 0 {
            if let Some(action) = MenuAction::from_cmd(cmd.0 as u32) {
                dispatch(action, anchor);
            }
        }
    }
}

pub(super) fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    // SAFETY: `p` es un POINT local válido.
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// Coordenadas de pantalla que Windows pone en `wParam` con `NOTIFYICON_VERSION_4`.
fn anchor_from_wparam(wparam: WPARAM) -> (i32, i32) {
    let v = wparam.0 as u32;
    ((v & 0xFFFF) as i16 as i32, (v >> 16) as i16 as i32)
}

fn on_tray_message(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let event = (lparam.0 as u32) & 0xFFFF;
    let anchor = {
        let a = anchor_from_wparam(wparam);
        if a == (0, 0) {
            cursor_pos()
        } else {
            a
        }
    };
    match event {
        WM_LBUTTONUP | NIN_KEYSELECT => {
            let blocked = with_state(|s| {
                s.panel.is_some() || s.last_close.is_some_and(|t| t.elapsed() < REOPEN_GUARD)
            })
            .unwrap_or(true);
            if !blocked {
                panel::open(anchor);
            }
        }
        WM_CONTEXTMENU => show_menu(hwnd, anchor),
        NIN_POPUPOPEN => refresh_tooltip(),
        _ => {}
    }
}

unsafe extern "system" fn host_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY => {
            on_tray_message(hwnd, wparam, lparam);
            LRESULT(0)
        }
        WM_UI_REFRESH => {
            refresh_tooltip();
            panel::refresh_open_panel();
            LRESULT(0)
        }
        WM_UI_SHOW => {
            let a = cursor_pos();
            if with_state(|s| s.panel.is_none()).unwrap_or(false) {
                panel::open(a);
            }
            LRESULT(0)
        }
        WM_UI_CLOSE_PANEL => {
            panel::close();
            LRESULT(0)
        }
        WM_UI_REBUILD_SETTINGS => {
            panel::rebuild_settings();
            LRESULT(0)
        }
        WM_UI_NOTIFY => {
            show_pending_notices();
            LRESULT(0)
        }
        WM_UI_QUIT => {
            // SAFETY: sin precondiciones.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        m if with_state(|s| m == s.taskbar_created).unwrap_or(false) => {
            // El Explorador se reinició: hay que volver a poner el icono.
            let (icon, tip) = (
                with_state(|s| s.icon).flatten(),
                tooltip(&monitors_snapshot()),
            );
            add_icon(hwnd, icon, &tip);
            LRESULT(0)
        }
        // SAFETY: reenvío estándar de mensajes no tratados.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Crea el icono y corre el bucle de mensajes hasta "Salir".
pub(super) fn run(ctx: UiContext) -> Result<(), UiError> {
    // SAFETY: llamadas Win32 con argumentos válidos; todo el estado de la UI
    // se crea y se destruye en este hilo.
    unsafe {
        // Respaldo del manifiesto (T8): si ya hay una conciencia de DPI fijada
        // la llamada falla y se ignora.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        });

        let module = GetModuleHandleW(None).map_err(|e| UiError(e.to_string()))?;
        let class = w!("MBrightNessHost");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(host_proc),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(UiError("no se pudo registrar la clase de ventana".into()));
        }
        // Ventana de nivel superior oculta (no "message-only"): así recibe el
        // mensaje de difusión TaskbarCreated.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            w!("MBrightNess"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            None,
        )
        .map_err(|e| UiError(e.to_string()))?;

        let icon = create_sun_icon(icon_size());
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        let ctx_handle = ctx.handle.clone();
        STATE.with(|s| {
            *s.borrow_mut() = Some(UiState {
                events: ctx.events,
                monitors: Some(ctx.monitors),
                on_action: Some(ctx.on_action),
                autostart: Some(ctx.autostart),
                on_panel_opened: Some(ctx.on_panel_opened),
                handle: ctx.handle,
                hwnd,
                icon,
                taskbar_created,
                paused: false,
                panel: None,
                settings: None,
                settings_win: WinState::default(),
                last_close: None,
                link_all: false,
            });
        });
        ctx_handle.set_hwnd(hwnd.0 as isize);

        add_icon(hwnd, icon, &tooltip(&monitors_snapshot()));
        // Avisos que llegaron antes de que existiera el icono (p. ej. config con errores).
        show_pending_notices();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            // Esc cierra el panel aunque el foco esté en un hijo (RF-06).
            if msg.message == WM_KEYDOWN
                && msg.wParam.0 == VK_ESCAPE.0 as usize
                && with_state(|s| s.panel.is_some()).unwrap_or(false)
            {
                panel::close();
                continue;
            }
            // Tab/Enter en el formulario de la ventana de ajustes (T15).
            if panel::settings_dialog_message(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Limpieza: panel, ventana de ajustes (única vez que se destruye),
        // icono de bandeja, icono GDI y ventana.
        panel::close();
        panel::destroy_settings();
        ctx_handle.set_hwnd(0);
        let nid = notify_data(hwnd, None, "");
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        if let Some(i) = icon {
            let _ = DestroyIcon(i);
        }
        let _ = DestroyWindow(hwnd);
        STATE.with(|s| *s.borrow_mut() = None);
    }
    Ok(())
}
