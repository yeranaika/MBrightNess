//! Eventos del sistema → `Event` del motor (RF-09, RF-15, RF-21, T5).
//!
//! Una ventana oculta (de nivel superior, porque las ventanas "solo mensajes"
//! no reciben difusiones del sistema) en su propio hilo con bucle de mensajes
//! traduce:
//!
//! | Origen                                   | Evento                      |
//! |------------------------------------------|-----------------------------|
//! | `WM_WTSSESSION_CHANGE` / `WTS_SESSION_UNLOCK` | `Event::Unlock`        |
//! | `WM_POWERBROADCAST` / `PBT_APMRESUMEAUTOMATIC` | `Event::Resume`       |
//! | `WM_DISPLAYCHANGE`                       | `Event::DisplayChange`      |
//! | `WM_HOTKEY`                              | `Event::Hotkey { id }`      |
//! | `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` | `Event::Foreground { exe }` |
//!
//! La traducción de códigos ([`translate_message`]), el nombre del ejecutable
//! ([`exe_name_from_path`]) y el filtro de repetidos ([`ForegroundFilter`]) son
//! puros y se prueban en Linux. [`EventSource`] (solo Windows) es la ventana.
//!
//! Cada evento deja una línea en el log (`describe`), que es lo que verifica
//! la prueba manual de T11.

use brillo_core::engine::Event;

/// `WM_DISPLAYCHANGE`.
pub const WM_DISPLAYCHANGE: u32 = 0x007E;
/// `WM_POWERBROADCAST`.
pub const WM_POWERBROADCAST: u32 = 0x0218;
/// `WM_HOTKEY`.
pub const WM_HOTKEY: u32 = 0x0312;
/// `WM_WTSSESSION_CHANGE`.
pub const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
/// `wParam` de `WM_WTSSESSION_CHANGE` al desbloquear la sesión.
pub const WTS_SESSION_UNLOCK: usize = 0x8;
/// `wParam` de `WM_POWERBROADCAST` al reanudar automáticamente de suspensión.
pub const PBT_APMRESUMEAUTOMATIC: usize = 0x12;

/// Traduce un mensaje de ventana a un `Event` del motor (o `None` si no interesa).
pub fn translate_message(msg: u32, wparam: usize, _lparam: isize) -> Option<Event> {
    match msg {
        WM_WTSSESSION_CHANGE if wparam == WTS_SESSION_UNLOCK => Some(Event::Unlock),
        WM_POWERBROADCAST if wparam == PBT_APMRESUMEAUTOMATIC => Some(Event::Resume),
        WM_DISPLAYCHANGE => Some(Event::DisplayChange),
        WM_HOTKEY => Some(Event::Hotkey { id: wparam as u32 }),
        _ => None,
    }
}

/// Nombre del ejecutable (último componente) de una ruta de Windows o Unix;
/// `None` si queda vacío.
pub fn exe_name_from_path(path: &str) -> Option<String> {
    let name = path.rsplit(['\\', '/']).next()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Línea de log de un evento del sistema (sin datos sensibles).
pub fn describe(ev: &Event) -> String {
    match ev {
        Event::Unlock => "evento del sistema: desbloqueo de sesión".to_owned(),
        Event::Resume => "evento del sistema: vuelta de suspensión".to_owned(),
        Event::DisplayChange => "evento del sistema: cambio de monitores".to_owned(),
        Event::Hotkey { id } => format!("evento del sistema: atajo pulsado (id {id})"),
        Event::Foreground { exe } => format!("evento del sistema: primer plano '{exe}'"),
        _ => "evento del sistema".to_owned(),
    }
}

/// Evita avisar dos veces seguidas la misma app en primer plano
/// (sin distinguir mayúsculas).
#[derive(Clone, Debug, Default)]
pub struct ForegroundFilter {
    last: Option<String>,
}

impl ForegroundFilter {
    /// Crea un filtro sin historial.
    pub fn new() -> Self {
        Self::default()
    }

    /// Devuelve `Some(exe)` solo si cambió respecto del último aceptado.
    pub fn accept(&mut self, exe: String) -> Option<String> {
        if self
            .last
            .as_deref()
            .is_some_and(|l| l.eq_ignore_ascii_case(&exe))
        {
            return None;
        }
        self.last = Some(exe.clone());
        Some(exe)
    }
}

#[cfg(windows)]
pub use win::{EventOptions, EventSource};

#[cfg(windows)]
mod win {
    use super::*;
    use std::io;
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::thread::{self, JoinHandle};

    use brillo_core::log::Logger;
    use windows::core::{w, Owned, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::RemoteDesktop::{
        WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetWindowThreadProcessId, PostMessageW, PostQuitMessage, RegisterClassW, TranslateMessage,
        CW_USEDEFAULT, EVENT_SYSTEM_FOREGROUND, MSG, WINDOW_EX_STYLE, WINEVENT_OUTOFCONTEXT,
        WINEVENT_SKIPOWNPROCESS, WM_APP, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_OVERLAPPED,
    };

    use crate::hotkeys::{register_all, unregister_all, HotkeyBinding};

    /// Mensaje interno: volver a registrar los atajos desde `Shared::pending`.
    const WM_APP_SET_HOTKEYS: u32 = WM_APP + 1;

    /// Función de aviso al usuario (globo); la conecta la integración (T10).
    pub type Notifier = Arc<dyn Fn(&str) + Send + Sync>;

    /// Opciones y ganchos de [`EventSource::start`].
    #[derive(Clone, Default)]
    pub struct EventOptions {
        /// Log para dejar una línea por evento y por aviso.
        pub log: Option<Arc<Logger>>,
        /// Aviso al usuario (p. ej. globo) cuando un atajo no se pudo registrar.
        pub notify: Option<Notifier>,
        /// Se llama cuando otra instancia pide mostrar el panel (RF-21).
        pub show_panel: Option<Arc<dyn Fn() + Send + Sync>>,
    }

    /// Estado compartido con el procedimiento de ventana (no hay `GWLP_USERDATA`
    /// que valga para el gancho de foco, así que es global; solo una fuente por proceso).
    struct Ctx {
        tx: Sender<Event>,
        opts: EventOptions,
        pending: Option<Vec<HotkeyBinding>>,
        registered: Vec<u32>,
        filter: ForegroundFilter,
        show_msg: u32,
    }

    static CTX: Mutex<Option<Ctx>> = Mutex::new(None);

    fn ctx() -> MutexGuard<'static, Option<Ctx>> {
        CTX.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn log_line(opts: &EventOptions, warn: bool, msg: &str) {
        if let Some(l) = &opts.log {
            let _ = if warn { l.warn(msg) } else { l.info(msg) };
        }
    }

    /// Fuente de eventos del sistema: ventana oculta + hilo de mensajes.
    pub struct EventSource {
        hwnd: isize,
        thread: Option<JoinHandle<()>>,
    }

    impl EventSource {
        /// Crea la ventana, registra atajos, sesión y gancho de foco.
        ///
        /// Un atajo ocupado o inválido NO es error: se registra en el log, se
        /// avisa por `opts.notify` y la app sigue con el resto.
        pub fn start(
            tx: Sender<Event>,
            bindings: Vec<HotkeyBinding>,
            opts: EventOptions,
        ) -> io::Result<EventSource> {
            {
                let mut g = ctx();
                if g.is_some() {
                    return Err(io::Error::other("EventSource ya está iniciada"));
                }
                *g = Some(Ctx {
                    tx,
                    opts,
                    pending: Some(bindings),
                    registered: Vec::new(),
                    filter: ForegroundFilter::new(),
                    show_msg: crate::single::show_panel_message(),
                });
            }
            let (ready_tx, ready_rx) = mpsc::channel::<Result<isize, String>>();
            let spawned = thread::Builder::new()
                .name("brillo-events".into())
                .spawn(move || thread_main(ready_tx));
            let handle = match spawned {
                Ok(h) => h,
                Err(e) => {
                    *ctx() = None;
                    return Err(e);
                }
            };
            match ready_rx.recv() {
                Ok(Ok(hwnd)) => Ok(EventSource {
                    hwnd,
                    thread: Some(handle),
                }),
                Ok(Err(msg)) => {
                    let _ = handle.join();
                    *ctx() = None;
                    Err(io::Error::other(msg))
                }
                Err(_) => {
                    let _ = handle.join();
                    *ctx() = None;
                    Err(io::Error::other("el hilo de eventos terminó al iniciar"))
                }
            }
        }

        /// Reemplaza los atajos registrados (p. ej. tras recargar la config).
        pub fn set_hotkeys(&self, bindings: Vec<HotkeyBinding>) {
            if let Some(c) = ctx().as_mut() {
                c.pending = Some(bindings);
            }
            // SAFETY: la ventana pertenece al hilo de eventos; PostMessage es seguro entre hilos.
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(self.hwnd as *mut _)),
                    WM_APP_SET_HOTKEYS,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }

        /// Cierra la ventana y espera al hilo.
        pub fn stop(mut self) {
            self.shutdown();
        }

        fn shutdown(&mut self) {
            if let Some(t) = self.thread.take() {
                // SAFETY: ver `set_hotkeys`.
                let _ = unsafe {
                    PostMessageW(
                        Some(HWND(self.hwnd as *mut _)),
                        WM_CLOSE,
                        WPARAM(0),
                        LPARAM(0),
                    )
                };
                let _ = t.join();
                *ctx() = None;
            }
        }
    }

    impl Drop for EventSource {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    fn thread_main(ready: Sender<Result<isize, String>>) {
        // SAFETY: llamadas Win32 de creación de ventana en el hilo que la poseerá.
        unsafe {
            let hinst = match GetModuleHandleW(PCWSTR::null()) {
                Ok(h) => h,
                Err(e) => {
                    let _ = ready.send(Err(format!("GetModuleHandleW: {e}")));
                    return;
                }
            };
            let class = w!("BrilloTrayEventos");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: class,
                ..Default::default()
            };
            // Si la clase ya existe (reinicio de la fuente) RegisterClassW devuelve 0: se ignora.
            RegisterClassW(&wc);
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("BrilloTray eventos"),
                WS_OVERLAPPED,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                0,
                0,
                None,
                None,
                Some(hinst.into()),
                None,
            ) {
                Ok(h) => h,
                Err(e) => {
                    let _ = ready.send(Err(format!("CreateWindowExW: {e}")));
                    return;
                }
            };

            let opts = ctx().as_ref().map(|c| c.opts.clone()).unwrap_or_default();

            let session = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION).is_ok();
            if !session {
                log_line(
                    &opts,
                    true,
                    "no se pudo registrar la notificación de sesión (no se detectará el desbloqueo)",
                );
            }
            let hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            if hook.is_invalid() {
                log_line(
                    &opts,
                    true,
                    "no se pudo instalar el gancho de primer plano (reglas app: inactivas)",
                );
            }

            apply_hotkeys(hwnd);
            let _ = ready.send(Ok(hwnd.0 as isize));

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            if !hook.is_invalid() {
                let _ = UnhookWinEvent(hook);
            }
            if session {
                let _ = WTSUnRegisterSessionNotification(hwnd);
            }
        }
    }

    /// Registra los atajos pendientes (liberando antes los anteriores).
    fn apply_hotkeys(hwnd: HWND) {
        let (bindings, old, opts) = {
            let mut g = ctx();
            let Some(c) = g.as_mut() else { return };
            let Some(b) = c.pending.take() else { return };
            (b, std::mem::take(&mut c.registered), c.opts.clone())
        };
        unregister_all(hwnd, &old);
        let failures = register_all(hwnd, &bindings);
        let failed: Vec<u32> = failures.iter().map(|f| f.id).collect();
        for f in &failures {
            let msg = format!("atajo {}: {}", f.id, f.message);
            log_line(&opts, true, &msg);
            if let Some(n) = &opts.notify {
                n(&msg);
            }
        }
        let ok: Vec<u32> = bindings
            .iter()
            .map(|b| b.id)
            .filter(|id| !failed.contains(id))
            .collect();
        log_line(
            &opts,
            false,
            &format!("atajos registrados: {} de {}", ok.len(), bindings.len()),
        );
        if let Some(c) = ctx().as_mut() {
            c.registered = ok;
        }
    }

    fn dispatch(ev: Event) {
        let g = ctx();
        if let Some(c) = g.as_ref() {
            log_line(&c.opts, false, &describe(&ev));
            let _ = c.tx.send(ev);
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if let Some(ev) = translate_message(msg, wparam.0, lparam.0) {
            dispatch(ev);
            return LRESULT(0);
        }
        match msg {
            WM_APP_SET_HOTKEYS => {
                apply_hotkeys(hwnd);
                return LRESULT(0);
            }
            WM_CLOSE => {
                // SAFETY: destruimos nuestra propia ventana desde su hilo.
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            }
            WM_DESTROY => {
                let ids = {
                    let mut g = ctx();
                    g.as_mut()
                        .map(|c| std::mem::take(&mut c.registered))
                        .unwrap_or_default()
                };
                unregister_all(hwnd, &ids);
                // SAFETY: termina el bucle de mensajes de este hilo.
                unsafe { PostQuitMessage(0) };
                return LRESULT(0);
            }
            _ => {}
        }
        let (show_msg, cb, opts) = {
            let g = ctx();
            match g.as_ref() {
                Some(c) => (c.show_msg, c.opts.show_panel.clone(), c.opts.clone()),
                None => (0, None, EventOptions::default()),
            }
        };
        if msg == show_msg && show_msg != 0 {
            log_line(&opts, false, "otra instancia pidió mostrar el panel");
            if let Some(cb) = cb {
                cb();
            }
            return LRESULT(0);
        }
        // SAFETY: reenvío estándar de mensajes no tratados.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// Ruta completa del ejecutable de un proceso, si se puede consultar.
    fn process_image_path(pid: u32) -> Option<String> {
        // SAFETY: OpenProcess con acceso mínimo; el handle se cierra con `Owned`.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        // SAFETY: handle recién abierto, nos pertenece.
        let h: Owned<HANDLE> = unsafe { Owned::new(h) };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` y `len` válidos durante la llamada.
        unsafe {
            QueryFullProcessImageNameW(*h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
        }
        .ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }

    unsafe extern "system" fn win_event_proc(
        _hook: HWINEVENTHOOK,
        _event: u32,
        hwnd: HWND,
        _id_object: i32,
        _id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if hwnd.0.is_null() {
            return;
        }
        let mut pid = 0u32;
        // SAFETY: `hwnd` viene del sistema; `pid` es válido.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 {
            return;
        }
        let Some(exe) = process_image_path(pid).and_then(|p| exe_name_from_path(&p)) else {
            return;
        };
        let accepted = {
            let mut g = ctx();
            g.as_mut().and_then(|c| c.filter.accept(exe))
        };
        if let Some(exe) = accepted {
            dispatch(Event::Foreground { exe });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is(ev: Option<Event>, f: impl Fn(&Event) -> bool) -> bool {
        ev.as_ref().is_some_and(f)
    }

    #[test]
    fn desbloqueo() {
        assert!(is(
            translate_message(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK, 1),
            |e| matches!(e, Event::Unlock)
        ));
    }

    #[test]
    fn otros_cambios_de_sesion_se_ignoran() {
        // WTS_SESSION_LOCK = 7, WTS_SESSION_LOGON = 5
        assert!(translate_message(WM_WTSSESSION_CHANGE, 7, 1).is_none());
        assert!(translate_message(WM_WTSSESSION_CHANGE, 5, 1).is_none());
    }

    #[test]
    fn reanudar_solo_automatico() {
        assert!(is(
            translate_message(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC, 0),
            |e| matches!(e, Event::Resume)
        ));
        // PBT_APMSUSPEND = 4, PBT_APMRESUMESUSPEND = 7
        assert!(translate_message(WM_POWERBROADCAST, 4, 0).is_none());
        assert!(translate_message(WM_POWERBROADCAST, 7, 0).is_none());
    }

    #[test]
    fn cambio_de_monitores() {
        assert!(is(
            translate_message(WM_DISPLAYCHANGE, 32, 0x0780_0438),
            |e| matches!(e, Event::DisplayChange)
        ));
    }

    #[test]
    fn atajo_lleva_su_id() {
        for id in [1u32, 2, 100, 105] {
            assert!(is(
                translate_message(WM_HOTKEY, id as usize, 0),
                |e| matches!(e, Event::Hotkey { id: i } if *i == id)
            ));
        }
    }

    #[test]
    fn mensajes_ajenos_se_ignoran() {
        assert!(translate_message(0x000F, 0, 0).is_none()); // WM_PAINT
        assert!(translate_message(0, 0, 0).is_none());
    }

    #[test]
    fn nombre_del_ejecutable() {
        assert_eq!(
            exe_name_from_path(r"C:\Games\Elden Ring\eldenring.exe").as_deref(),
            Some("eldenring.exe")
        );
        assert_eq!(exe_name_from_path("/usr/bin/foo").as_deref(), Some("foo"));
        assert_eq!(
            exe_name_from_path("notepad.exe").as_deref(),
            Some("notepad.exe")
        );
        assert_eq!(exe_name_from_path(""), None);
        assert_eq!(exe_name_from_path(r"C:\dir\"), None);
    }

    #[test]
    fn filtro_de_primer_plano_ignora_repetidos() {
        let mut f = ForegroundFilter::new();
        assert_eq!(f.accept("a.exe".into()).as_deref(), Some("a.exe"));
        assert_eq!(f.accept("A.EXE".into()), None);
        assert_eq!(f.accept("b.exe".into()).as_deref(), Some("b.exe"));
        assert_eq!(f.accept("a.exe".into()).as_deref(), Some("a.exe"));
    }

    #[test]
    fn cada_evento_tiene_linea_de_log() {
        assert!(describe(&Event::Unlock).contains("desbloqueo"));
        assert!(describe(&Event::Resume).contains("suspensión"));
        assert!(describe(&Event::DisplayChange).contains("monitores"));
        assert!(describe(&Event::Hotkey { id: 2 }).contains("id 2"));
        assert!(describe(&Event::Foreground {
            exe: "x.exe".into()
        })
        .contains("x.exe"));
    }
}
