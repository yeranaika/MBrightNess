//! Icono de bandeja: un sol dibujado en código (BGRA), sin depender del
//! recurso `.ico` de T8. Sirve a cualquier tamaño, así que queda nítido a
//! 100/125/150 % (16, 20 y 24 px).

use std::f32::consts::PI;

/// Genera un sol amarillo de `size`×`size` píxeles en BGRA (alfa recto).
pub fn sun_bgra(size: u32) -> Vec<u8> {
    let n = size as usize;
    let mut out = vec![0u8; n * n * 4];
    let s = size as f32;
    let c = (s - 1.0) / 2.0;
    let disc_r = 0.26 * s;
    let (ray_in, ray_out, ray_half) = (0.34 * s, 0.48 * s, 0.05 * s);
    let octant = PI / 4.0;
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - c, y as f32 - c);
            let d = (dx * dx + dy * dy).sqrt();
            let mut cover = (disc_r - d + 0.5).clamp(0.0, 1.0);
            if d >= ray_in - 0.5 && d <= ray_out + 0.5 {
                let a = dy.atan2(dx).rem_euclid(octant);
                let across = a.min(octant - a) * d;
                let ray = (ray_half - across + 0.5).clamp(0.0, 1.0);
                cover = cover.max(ray);
            }
            let i = (y * n + x) * 4;
            out[i] = 7; // B
            out[i + 1] = 193; // G
            out[i + 2] = 255; // R
            out[i + 3] = (cover * 255.0).round() as u8;
        }
    }
    out
}

#[cfg(windows)]
pub use win::create_sun_icon;

#[cfg(windows)]
mod win {
    use super::sun_bgra;
    use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

    /// Crea un `HICON` de `size`×`size` px. El llamador lo libera con `DestroyIcon`.
    pub fn create_sun_icon(size: u32) -> Option<HICON> {
        let pixels = sun_bgra(size);
        let mask = vec![0u8; (size as usize).div_ceil(16) * 2 * size as usize];
        // SAFETY: los búferes viven hasta el fin de la función y tienen el
        // tamaño que declaran (32 bpp color; 1 bpp máscara alineada a 16 bits).
        // Los bitmaps se liberan siempre; CreateIconIndirect copia los datos.
        unsafe {
            let color = CreateBitmap(
                size as i32,
                size as i32,
                1,
                32,
                Some(pixels.as_ptr() as *const _),
            );
            let mono = CreateBitmap(
                size as i32,
                size as i32,
                1,
                1,
                Some(mask.as_ptr() as *const _),
            );
            let info = ICONINFO {
                fIcon: true.into(),
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mono,
                hbmColor: color,
            };
            let icon = CreateIconIndirect(&info).ok();
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(mono.into());
            icon
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tamano_correcto_a_cada_dpi() {
        for size in [16u32, 20, 24, 32] {
            assert_eq!(sun_bgra(size).len(), (size * size * 4) as usize);
        }
    }

    #[test]
    fn centro_opaco_y_esquina_transparente() {
        for size in [16u32, 20, 24] {
            let px = sun_bgra(size);
            let at = |x: u32, y: u32| px[((y * size + x) * 4 + 3) as usize];
            assert_eq!(at(size / 2, size / 2), 255, "centro a {size}px");
            assert_eq!(at(0, 0), 0, "esquina a {size}px");
        }
    }

    #[test]
    fn tiene_rayos_fuera_del_disco() {
        let size = 32u32;
        let px = sun_bgra(size);
        // Rayo hacia la derecha: punto a ~0,42·size del centro.
        let x = (size as f32 / 2.0 + 0.42 * size as f32) as u32;
        let y = size / 2;
        assert!(px[((y * size + x.min(size - 1)) * 4 + 3) as usize] > 128);
    }
}
