//! Tema claro/oscuro del panel (RNF-12): sigue `AppsUseLightTheme` del
//! registro de Windows, con los colores de `[tema]` (T20) encima.

use brillo_core::config::Tema;

/// Color RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Valor `COLORREF` de Win32 (`0x00BBGGRR`).
    pub const fn colorref(self) -> u32 {
        self.0 as u32 | (self.1 as u32) << 8 | (self.2 as u32) << 16
    }
}

impl Rgb {
    /// Punto medio entre `self` y `other`.
    pub const fn mix(self, other: Rgb) -> Rgb {
        Rgb(
            ((self.0 as u16 + other.0 as u16) / 2) as u8,
            ((self.1 as u16 + other.1 as u16) / 2) as u8,
            ((self.2 as u16 + other.2 as u16) / 2) as u8,
        )
    }
}

/// Modo de color de Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    /// Aplicaciones en modo claro.
    Light,
    /// Aplicaciones en modo oscuro.
    Dark,
}

impl Theme {
    /// Interpreta `AppsUseLightTheme`: 0 = oscuro; cualquier otro valor o
    /// clave ausente = claro (valor por defecto de Windows).
    pub fn from_apps_use_light(value: Option<u32>) -> Theme {
        match value {
            Some(0) => Theme::Dark,
            _ => Theme::Light,
        }
    }
}

/// Colores del panel para un tema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// Fondo.
    pub background: Rgb,
    /// Texto normal.
    pub text: Rgb,
    /// Texto de controles deshabilitados.
    pub text_disabled: Rgb,
    /// Borde de 1 px (el panel no usa borde de ventana).
    pub border: Rgb,
    /// Acento: marcas, títulos de sección y foco (T20).
    pub accent: Rgb,
    /// Fondo de los botones (T20).
    pub button_bg: Rgb,
    /// Letras de los botones (T20).
    pub button_text: Rgb,
}

impl Palette {
    /// Paleta del tema dado (colores de los flyouts de Windows 11).
    pub fn for_theme(theme: Theme) -> Palette {
        match theme {
            Theme::Light => Palette {
                background: Rgb(243, 243, 243),
                text: Rgb(0, 0, 0),
                text_disabled: Rgb(140, 140, 140),
                border: Rgb(200, 200, 200),
                accent: Rgb(0, 103, 192),
                button_bg: Rgb(253, 253, 253),
                button_text: Rgb(0, 0, 0),
            },
            Theme::Dark => Palette {
                background: Rgb(32, 32, 32),
                text: Rgb(255, 255, 255),
                text_disabled: Rgb(130, 130, 130),
                border: Rgb(70, 70, 70),
                accent: Rgb(96, 205, 255),
                button_bg: Rgb(45, 45, 45),
                button_text: Rgb(255, 255, 255),
            },
        }
    }

    /// Los seis colores configurables en el orden de `Tema::CLAVES`
    /// (fondo, texto, acento, botón fondo, botón texto, borde).
    pub fn colors(&self) -> [Rgb; 6] {
        [
            self.background,
            self.text,
            self.accent,
            self.button_bg,
            self.button_text,
            self.border,
        ]
    }

    /// Paleta con los colores de `[tema]` encima (T20). Lo que `tema` no
    /// define queda como está. Si cambia el fondo o el texto, el texto
    /// deshabilitado se recalcula a medio camino entre ambos.
    pub fn with_tema(self, tema: &Tema) -> Palette {
        let rgb = |c: Option<[u8; 3]>, d: Rgb| c.map_or(d, |c| Rgb(c[0], c[1], c[2]));
        let mut p = Palette {
            background: rgb(tema.fondo, self.background),
            text: rgb(tema.texto, self.text),
            text_disabled: self.text_disabled,
            border: rgb(tema.borde, self.border),
            accent: rgb(tema.acento, self.accent),
            button_bg: rgb(tema.boton_fondo, self.button_bg),
            button_text: rgb(tema.boton_texto, self.button_text),
        };
        if tema.fondo.is_some() || tema.texto.is_some() {
            p.text_disabled = p.text.mix(p.background);
        }
        p
    }
}

/// Lee el tema actual de Windows desde el registro (HKCU, sin administrador).
#[cfg(windows)]
pub fn system_theme() -> Theme {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `data` y `size` son locales válidos y `size` es el tamaño real
    // del búfer de salida; las cadenas son literales terminadas en NUL.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    Theme::from_apps_use_light(if status.0 == 0 { Some(data) } else { None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registro_a_tema() {
        assert_eq!(Theme::from_apps_use_light(Some(0)), Theme::Dark);
        assert_eq!(Theme::from_apps_use_light(Some(1)), Theme::Light);
        assert_eq!(Theme::from_apps_use_light(None), Theme::Light);
    }

    #[test]
    fn colorref_es_bgr() {
        assert_eq!(Rgb(0x11, 0x22, 0x33).colorref(), 0x0033_2211);
    }

    #[test]
    fn tema_vacio_no_cambia_la_paleta() {
        for t in [Theme::Light, Theme::Dark] {
            let p = Palette::for_theme(t);
            assert_eq!(p.with_tema(&Tema::default()), p);
        }
    }

    #[test]
    fn tema_pisa_solo_lo_definido() {
        let base = Palette::for_theme(Theme::Dark);
        let tema = Tema {
            fondo: Some([0x0F, 0x11, 0x15]),
            boton_fondo: Some([1, 2, 3]),
            ..Tema::default()
        };
        let p = base.with_tema(&tema);
        assert_eq!(p.background, Rgb(0x0F, 0x11, 0x15));
        assert_eq!(p.button_bg, Rgb(1, 2, 3));
        assert_eq!(p.text, base.text);
        assert_eq!(p.border, base.border);
        assert_eq!(p.text_disabled, base.text.mix(p.background));
        // Solo cambiar el borde no toca el texto deshabilitado.
        let b = base.with_tema(&Tema {
            borde: Some([9, 9, 9]),
            ..Tema::default()
        });
        assert_eq!(b.text_disabled, base.text_disabled);
    }

    #[test]
    fn paletas_son_distintas_y_con_contraste() {
        let l = Palette::for_theme(Theme::Light);
        let d = Palette::for_theme(Theme::Dark);
        assert_ne!(l, d);
        assert!(l.background.0 > l.text.0);
        assert!(d.background.0 < d.text.0);
        assert_ne!(l.text, l.text_disabled);
        assert_ne!(d.text, d.text_disabled);
    }
}
