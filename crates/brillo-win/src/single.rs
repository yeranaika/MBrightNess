//! Instancia única (RF-21, T5).
//!
//! Mutex con nombre por usuario y sesión (`Local\`). Si ya existe, la segunda
//! instancia avisa a la primera con un mensaje de ventana registrado
//! (`RegisterWindowMessageW`) y termina; la primera lo recibe en la ventana de
//! eventos ([`crate::events`]) y muestra el panel.

/// Nombre del mensaje de ventana registrado.
pub const SHOW_PANEL_MESSAGE_NAME: &str = "BrilloTray.ShowPanel";

/// Nombre del mutex para un usuario (solo caracteres seguros), p. ej. `Local\BrilloTray-yera`.
pub fn mutex_name(user: &str) -> String {
    let safe: String = user
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe = if safe.is_empty() {
        "user".to_owned()
    } else {
        safe
    };
    format!("Local\\BrilloTray-{safe}")
}

#[cfg(windows)]
pub use win::{notify_existing, show_panel_message, SingleInstance};

#[cfg(windows)]
mod win {
    use super::*;
    use std::io;

    use windows::core::{Owned, HSTRING};
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE, LPARAM, WPARAM};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{
        PostMessageW, RegisterWindowMessageW, HWND_BROADCAST,
    };

    /// Resultado de intentar ser la única instancia.
    pub enum SingleInstance {
        /// Somos la primera: mantener este valor vivo mientras corra la app.
        First(Guard),
        /// Ya hay otra instancia corriendo.
        AlreadyRunning,
    }

    /// Mantiene el mutex abierto; al soltarse lo cierra.
    pub struct Guard {
        _mutex: Owned<HANDLE>,
    }

    impl SingleInstance {
        /// Crea (o detecta) el mutex del usuario actual.
        pub fn acquire() -> io::Result<SingleInstance> {
            let user = std::env::var("USERNAME").unwrap_or_default();
            Self::acquire_named(&mutex_name(&user))
        }

        /// Igual que [`SingleInstance::acquire`] con un nombre explícito.
        pub fn acquire_named(name: &str) -> io::Result<SingleInstance> {
            let wname = HSTRING::from(name);
            // SAFETY: nombre válido terminado en NUL (HSTRING); sin atributos de seguridad.
            let h = unsafe { CreateMutexW(None, false, &wname) }.map_err(io::Error::other)?;
            // SAFETY: lee el último error inmediatamente después de CreateMutexW.
            let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            // SAFETY: el handle recién creado/abierto nos pertenece.
            let owned = unsafe { Owned::new(h) };
            if exists {
                Ok(SingleInstance::AlreadyRunning)
            } else {
                Ok(SingleInstance::First(Guard { _mutex: owned }))
            }
        }
    }

    /// Código del mensaje registrado "mostrar panel" (el mismo en todos los procesos).
    pub fn show_panel_message() -> u32 {
        // SAFETY: cadena constante terminada en NUL.
        unsafe { RegisterWindowMessageW(&HSTRING::from(SHOW_PANEL_MESSAGE_NAME)) }
    }

    /// Pide a la instancia que ya corre que muestre su panel.
    pub fn notify_existing() -> io::Result<()> {
        // SAFETY: difusión de un mensaje registrado sin datos.
        unsafe {
            PostMessageW(
                Some(HWND_BROADCAST),
                show_panel_message(),
                WPARAM(0),
                LPARAM(0),
            )
        }
        .map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nombre_con_usuario() {
        assert_eq!(mutex_name("yera"), "Local\\BrilloTray-yera");
    }

    #[test]
    fn nombre_sanea_caracteres() {
        assert_eq!(
            mutex_name("Juan Pérez\\x"),
            "Local\\BrilloTray-Juan_P_rez_x"
        );
    }

    #[test]
    fn nombre_vacio_usa_user() {
        assert_eq!(mutex_name(""), "Local\\BrilloTray-user");
    }
}
