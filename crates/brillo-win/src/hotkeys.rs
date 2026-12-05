//! Atajos globales (RF-15, T5).
//!
//! - [`parse_hotkey`]: `"Ctrl+Alt+Up"` → modificadores + código de tecla
//!   virtual. Es puro (sin API de Windows) y por eso se prueba en Linux.
//! - [`bindings_from_config`]: lista de atajos a registrar con el ID que espera
//!   el motor (`1` subir, `2` bajar, `100 + i` regla número `i`).
//! - [`register_all`] (solo Windows): `RegisterHotKey` sobre la ventana de
//!   mensajes; un atajo ocupado se reporta, no aborta.

use std::fmt;

use brillo_core::config::Config;
use brillo_core::engine::{HOTKEY_DOWN, HOTKEY_RULE_BASE, HOTKEY_UP};
use brillo_core::model::Trigger;

/// Modificador Alt (`MOD_ALT`).
pub const MOD_ALT: u32 = 0x0001;
/// Modificador Ctrl (`MOD_CONTROL`).
pub const MOD_CONTROL: u32 = 0x0002;
/// Modificador Shift (`MOD_SHIFT`).
pub const MOD_SHIFT: u32 = 0x0004;
/// Modificador Windows (`MOD_WIN`).
pub const MOD_WIN: u32 = 0x0008;
/// `MOD_NOREPEAT`: no repetir `WM_HOTKEY` al mantener pulsado.
pub const MOD_NOREPEAT: u32 = 0x4000;

/// Atajo ya interpretado: máscara de modificadores y tecla virtual.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    /// Máscara de `MOD_*` (sin `MOD_NOREPEAT`).
    pub modifiers: u32,
    /// Código de tecla virtual (`VK_*`).
    pub vk: u32,
}

/// Error al interpretar un atajo; el mensaje ya está listo para el log o un globo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyError(pub String);

impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HotkeyError {}

/// Interpreta `"Ctrl+Alt+Up"` (sin distinguir mayúsculas).
///
/// Modificadores: `Ctrl`/`Control`, `Alt`, `Shift`/`Mayus`, `Win`/`Windows`/`Super`.
/// Teclas: letras, dígitos, `F1`..`F24`, flechas, `Home`, `End`, `PageUp`,
/// `PageDown`, `Insert`, `Delete`, `Space`, `Enter`, `Tab`, `Esc`, `Backspace`.
pub fn parse_hotkey(s: &str) -> Result<Hotkey, HotkeyError> {
    let mal = |motivo: String| Err(HotkeyError(format!("atajo inválido '{s}': {motivo}")));
    if s.trim().is_empty() {
        return mal("está vacío".into());
    }
    let partes: Vec<&str> = s.split('+').map(str::trim).collect();
    let Some((tecla, mods)) = partes.split_last() else {
        return mal("está vacío".into());
    };
    if tecla.is_empty() {
        return mal("falta la tecla".into());
    }
    if mods.iter().any(|m| m.is_empty()) {
        return mal("hay partes vacías entre los '+'".into());
    }
    if mods.is_empty() {
        return mal("falta al menos un modificador (Ctrl, Alt, Shift o Win)".into());
    }
    let mut modifiers = 0u32;
    for m in mods {
        let bit = match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => MOD_CONTROL,
            "alt" => MOD_ALT,
            "shift" | "mayus" => MOD_SHIFT,
            "win" | "windows" | "super" => MOD_WIN,
            _ => return mal(format!("modificador desconocido '{m}'")),
        };
        if modifiers & bit != 0 {
            return mal(format!("modificador repetido '{m}'"));
        }
        modifiers |= bit;
    }
    match key_code(tecla) {
        Some(vk) => Ok(Hotkey { modifiers, vk }),
        None => mal(format!("tecla desconocida '{tecla}'")),
    }
}

/// Código de tecla virtual de un nombre de tecla (ya recortado), si existe.
fn key_code(tecla: &str) -> Option<u32> {
    let t = tecla.to_ascii_lowercase();
    if let Some(n) = t.strip_prefix('f') {
        if !n.starts_with('0') {
            if let Ok(n) = n.parse::<u32>() {
                if (1..=24).contains(&n) {
                    return Some(0x70 + n - 1); // VK_F1 = 0x70
                }
            }
        }
    }
    let named = match t.as_str() {
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "insert" => 0x2D,
        "delete" => 0x2E,
        "space" => 0x20,
        "enter" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "backspace" => 0x08,
        _ => 0,
    };
    if named != 0 {
        return Some(named);
    }
    let b = t.as_bytes();
    if b.len() == 1 && b[0].is_ascii_alphanumeric() {
        // VK de letras y dígitos = ASCII en mayúsculas.
        return Some(u32::from(b[0].to_ascii_uppercase()));
    }
    None
}

/// Un atajo a registrar: ID para `Event::Hotkey` y combinación en texto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyBinding {
    /// ID con que se registra (`RegisterHotKey`) y que llega en `Event::Hotkey`.
    pub id: u32,
    /// Combinación tal cual está en la config, por ejemplo `"Ctrl+Alt+Up"`.
    pub combo: String,
}

/// Atajos de una config: `[atajos] subir/bajar` (IDs 1 y 2) y las reglas con
/// `Trigger::Hotkey` (ID `100 + i`, `i` = posición en `Config::reglas`).
/// Las reglas deshabilitadas no registran atajo.
pub fn bindings_from_config(cfg: &Config) -> Vec<HotkeyBinding> {
    let mut out = vec![
        HotkeyBinding {
            id: HOTKEY_UP,
            combo: cfg.atajos.subir.clone(),
        },
        HotkeyBinding {
            id: HOTKEY_DOWN,
            combo: cfg.atajos.bajar.clone(),
        },
    ];
    for (i, rule) in cfg.reglas.iter().enumerate() {
        if let (true, Trigger::Hotkey { combo }) = (rule.enabled, &rule.trigger) {
            out.push(HotkeyBinding {
                id: HOTKEY_RULE_BASE + i as u32,
                combo: combo.clone(),
            });
        }
    }
    out
}

/// Resultado de registrar un atajo que no pudo registrarse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyFailure {
    /// ID del atajo.
    pub id: u32,
    /// Motivo legible (combinación inválida o atajo ya tomado).
    pub message: String,
}

#[cfg(windows)]
pub use win::{register_all, unregister_all};

#[cfg(windows)]
mod win {
    use super::*;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
    };

    /// Registra todos los atajos sobre `hwnd`. Devuelve los que fallaron
    /// (combinación inválida o ya tomada por otra app); el resto queda activo.
    pub fn register_all(hwnd: HWND, bindings: &[HotkeyBinding]) -> Vec<HotkeyFailure> {
        let mut failures = Vec::new();
        for b in bindings {
            let hk = match parse_hotkey(&b.combo) {
                Ok(hk) => hk,
                Err(e) => {
                    failures.push(HotkeyFailure {
                        id: b.id,
                        message: e.to_string(),
                    });
                    continue;
                }
            };
            // SAFETY: `hwnd` es una ventana viva de este hilo; el ID es único por llamada.
            let res = unsafe {
                RegisterHotKey(
                    Some(hwnd),
                    b.id as i32,
                    HOT_KEY_MODIFIERS(hk.modifiers | MOD_NOREPEAT),
                    hk.vk,
                )
            };
            if let Err(e) = res {
                failures.push(HotkeyFailure {
                    id: b.id,
                    message: format!("atajo '{}' no disponible (¿ya está en uso?): {e}", b.combo),
                });
            }
        }
        failures
    }

    /// Libera los atajos registrados con estos IDs (los que no existan se ignoran).
    pub fn unregister_all(hwnd: HWND, ids: &[u32]) {
        for id in ids {
            // SAFETY: `hwnd` es de este hilo; si el ID no estaba registrado solo devuelve error.
            let _ = unsafe { UnregisterHotKey(Some(hwnd), *id as i32) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brillo_core::config::parse;

    fn ok(s: &str) -> Hotkey {
        match parse_hotkey(s) {
            Ok(h) => h,
            Err(e) => panic!("'{s}' debía ser válido: {e}"),
        }
    }

    fn err(s: &str) -> String {
        match parse_hotkey(s) {
            Ok(h) => panic!("'{s}' debía fallar, dio {h:?}"),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn ctrl_alt_up() {
        assert_eq!(
            ok("Ctrl+Alt+Up"),
            Hotkey {
                modifiers: MOD_CONTROL | MOD_ALT,
                vk: 0x26
            }
        );
    }

    #[test]
    fn ctrl_alt_down() {
        assert_eq!(ok("Ctrl+Alt+Down").vk, 0x28);
    }

    #[test]
    fn mayusculas_y_espacios() {
        assert_eq!(ok(" ctrl + ALT + up "), ok("Ctrl+Alt+Up"));
    }

    #[test]
    fn sinonimos_de_modificadores() {
        assert_eq!(
            ok("Control+Mayus+Super+x").modifiers,
            MOD_CONTROL | MOD_SHIFT | MOD_WIN
        );
        assert_eq!(ok("Windows+Alt+x").modifiers, MOD_WIN | MOD_ALT);
    }

    #[test]
    fn letras_digitos_y_f() {
        assert_eq!(ok("Win+Shift+b").vk, 0x42);
        assert_eq!(ok("Ctrl+7").vk, 0x37);
        assert_eq!(ok("Alt+F1").vk, 0x70);
        assert_eq!(ok("Alt+F12").vk, 0x7B);
        assert_eq!(ok("Alt+F24").vk, 0x87);
        assert_eq!(ok("Win+Shift+Space").modifiers, MOD_WIN | MOD_SHIFT);
    }

    #[test]
    fn teclas_con_nombre() {
        for (n, vk) in [
            ("left", 0x25),
            ("right", 0x27),
            ("home", 0x24),
            ("end", 0x23),
            ("pageup", 0x21),
            ("pagedown", 0x22),
            ("insert", 0x2D),
            ("delete", 0x2E),
            ("space", 0x20),
            ("enter", 0x0D),
            ("tab", 0x09),
            ("esc", 0x1B),
            ("escape", 0x1B),
            ("backspace", 0x08),
        ] {
            assert_eq!(ok(&format!("Ctrl+{n}")).vk, vk, "{n}");
        }
    }

    #[test]
    fn falta_la_tecla() {
        assert_eq!(err("Ctrl+"), "atajo inválido 'Ctrl+': falta la tecla");
        assert_eq!(
            err("Ctrl+Alt+"),
            "atajo inválido 'Ctrl+Alt+': falta la tecla"
        );
    }

    #[test]
    fn falta_modificador() {
        assert!(err("Up").contains("falta al menos un modificador"));
    }

    #[test]
    fn vacio() {
        assert_eq!(err(""), "atajo inválido '': está vacío");
        assert_eq!(err("   "), "atajo inválido '   ': está vacío");
    }

    #[test]
    fn modificador_desconocido_o_repetido() {
        assert!(err("Foo+Up").contains("modificador desconocido 'Foo'"));
        assert!(err("Ctrl+Control+Up").contains("modificador repetido 'Control'"));
    }

    #[test]
    fn tecla_desconocida() {
        assert!(err("Ctrl+Banana").contains("tecla desconocida 'Banana'"));
        assert!(err("Ctrl+F25").contains("tecla desconocida"));
        assert!(err("Ctrl+F0").contains("tecla desconocida"));
        assert!(err("Ctrl+F01").contains("tecla desconocida"));
    }

    #[test]
    fn partes_vacias() {
        assert!(err("Ctrl++Up").contains("partes vacías"));
    }

    #[test]
    fn bindings_siguen_la_convencion_de_ids() {
        let texto = r#"
[[regla]]
nombre = "a"
cuando = "07:30"
brillo = { todos = 80 }

[[regla]]
nombre = "b"
cuando = "atajo:Ctrl+Alt+B"
brillo = { todos = 10 }

[[regla]]
nombre = "c"
cuando = "atajo:Ctrl+Alt+C"
brillo = { todos = 20 }
"#;
        let cfg = match parse(texto) {
            Ok(c) => c,
            Err(e) => panic!("config de prueba inválida: {e:?}"),
        };
        let b = bindings_from_config(&cfg);
        assert_eq!(b.len(), 4);
        assert_eq!((b[0].id, b[0].combo.as_str()), (1, "Ctrl+Alt+Up"));
        assert_eq!((b[1].id, b[1].combo.as_str()), (2, "Ctrl+Alt+Down"));
        assert_eq!((b[2].id, b[2].combo.as_str()), (101, "Ctrl+Alt+B"));
        assert_eq!((b[3].id, b[3].combo.as_str()), (102, "Ctrl+Alt+C"));
        for x in &b {
            assert!(parse_hotkey(&x.combo).is_ok());
        }
    }
}
