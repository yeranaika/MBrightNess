//! "Iniciar con Windows" (RF-20, T5): valor `BrilloTray` en
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. No requiere administrador.

use std::path::Path;

/// Subclave `Run` de HKCU.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Nombre del valor.
pub const VALUE_NAME: &str = "BrilloTray";

/// Dato del valor `Run` para un ejecutable: la ruta entre comillas.
pub fn run_value(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// ¿El dato guardado en el registro apunta a `exe`? (sin distinguir mayúsculas
/// ni comillas).
pub fn value_matches(stored: &str, exe: &Path) -> bool {
    let s = stored.trim().trim_matches('"');
    s.eq_ignore_ascii_case(&exe.display().to_string())
}

#[cfg(windows)]
pub use win::{disable, enable, is_enabled, set_enabled};

#[cfg(windows)]
mod win {
    use super::*;
    use std::io;

    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: clave abierta por nosotros.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }

    fn werr(e: windows::Win32::Foundation::WIN32_ERROR) -> io::Error {
        io::Error::from_raw_os_error(e.0 as i32)
    }

    fn open(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> io::Result<Option<Key>> {
        let sub = HSTRING::from(RUN_KEY);
        let mut h = HKEY::default();
        // SAFETY: cadena NUL-terminada y puntero de salida válido.
        let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &sub, None, access, &mut h) };
        if r == ERROR_SUCCESS {
            Ok(Some(Key(h)))
        } else if r == ERROR_FILE_NOT_FOUND {
            Ok(None)
        } else {
            Err(werr(r))
        }
    }

    /// Activa el inicio con Windows para `exe`.
    pub fn enable(exe: &Path) -> io::Result<()> {
        let sub = HSTRING::from(RUN_KEY);
        let mut h = HKEY::default();
        // SAFETY: crea o abre la subclave; punteros válidos.
        let r = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &sub,
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut h,
                None,
            )
        };
        if r != ERROR_SUCCESS {
            return Err(werr(r));
        }
        let key = Key(h);
        let data: Vec<u8> = run_value(exe)
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        let name = HSTRING::from(VALUE_NAME);
        // SAFETY: `data` es UTF-16 terminado en NUL, como pide REG_SZ.
        let r = unsafe { RegSetValueExW(key.0, &name, None, REG_SZ, Some(&data)) };
        if r == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(werr(r))
        }
    }

    /// Desactiva el inicio con Windows (no es error si no estaba activo).
    pub fn disable() -> io::Result<()> {
        let Some(key) = open(KEY_SET_VALUE)? else {
            return Ok(());
        };
        let name = HSTRING::from(VALUE_NAME);
        // SAFETY: clave y nombre válidos.
        let r = unsafe { RegDeleteValueW(key.0, &name) };
        if r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(werr(r))
        }
    }

    /// Activa o desactiva según `on`.
    pub fn set_enabled(on: bool, exe: &Path) -> io::Result<()> {
        if on {
            enable(exe)
        } else {
            disable()
        }
    }

    /// ¿Está activo el inicio con Windows apuntando a `exe`?
    pub fn is_enabled(exe: &Path) -> io::Result<bool> {
        let Some(key) = open(KEY_QUERY_VALUE)? else {
            return Ok(false);
        };
        let name = HSTRING::from(VALUE_NAME);
        let mut len = 0u32;
        // SAFETY: primera llamada solo para conocer el tamaño.
        let r = unsafe { RegQueryValueExW(key.0, &name, None, None, None, Some(&mut len)) };
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if r != ERROR_SUCCESS {
            return Err(werr(r));
        }
        let mut buf = vec![0u8; len as usize];
        // SAFETY: `buf` tiene `len` bytes.
        let r = unsafe {
            RegQueryValueExW(
                key.0,
                &name,
                None,
                None,
                Some(buf.as_mut_ptr()),
                Some(&mut len),
            )
        };
        if r != ERROR_SUCCESS {
            return Err(werr(r));
        }
        let units: Vec<u16> = buf[..len as usize]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|u| *u != 0)
            .collect();
        Ok(value_matches(&String::from_utf16_lossy(&units), exe))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valor_con_comillas() {
        assert_eq!(
            run_value(Path::new(r"C:\Program Files\BrilloTray\brillotray.exe")),
            r#""C:\Program Files\BrilloTray\brillotray.exe""#
        );
    }

    #[test]
    fn comparacion_tolerante() {
        let exe = Path::new(r"C:\a\b.exe");
        assert!(value_matches(r#""C:\a\b.exe""#, exe));
        assert!(value_matches(r"c:\A\B.EXE", exe));
        assert!(!value_matches(r#""C:\otro\b.exe""#, exe));
        assert!(!value_matches("", exe));
    }

    #[test]
    fn clave_es_la_de_run() {
        assert!(RUN_KEY.ends_with(r"CurrentVersion\Run"));
        assert_eq!(VALUE_NAME, "BrilloTray");
    }
}
