//! ID estable de monitor (RF-02), lógica pura y probada en Linux.
//!
//! El ID se arma con fabricante EDID + código de producto + conector, por
//! ejemplo `SAM-7123-DP1`. Los datos salen de `QueryDisplayConfig` /
//! `DisplayConfigGetDeviceInfo` (ver `ddc.rs`); aquí solo se formatean.

/// Decodifica el fabricante EDID (3 letras comprimidas en 16 bits).
///
/// Windows entrega `edidManufactureId` con los bytes del EDID leídos en
/// little-endian, así que se prueba primero el valor con los bytes
/// intercambiados y, si no da tres letras válidas, el valor tal cual.
/// Devuelve `None` si ninguno de los dos es válido.
pub fn decode_manufacturer(raw: u16) -> Option<String> {
    [raw.swap_bytes(), raw].into_iter().find_map(decode_pnp)
}

/// Decodifica un código PNP de 3 letras (bit 15 = 0, 3 grupos de 5 bits, A=1).
fn decode_pnp(v: u16) -> Option<String> {
    if v & 0x8000 != 0 {
        return None;
    }
    let mut out = String::with_capacity(3);
    for shift in [10u16, 5, 0] {
        let n = u8::try_from((v >> shift) & 0x1F).ok()?;
        if !(1..=26).contains(&n) {
            return None;
        }
        out.push(char::from(b'A' + n - 1));
    }
    Some(out)
}

/// Etiqueta corta del tipo de conector a partir de
/// `DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY` (valor crudo).
pub fn connector_label(output_technology: i32) -> &'static str {
    match output_technology {
        0 => "VGA",
        1 => "SVID",
        2 => "COMP",
        3 => "CMPT",
        4 => "DVI",
        5 => "HDMI",
        6 => "LVDS",
        8 => "DJPN",
        9 => "SDI",
        10 => "DP",
        11 => "EDP",
        12 => "UDI",
        13 => "EUDI",
        14 => "SDTV",
        15 => "MIRA",
        16 => "IWIRE",
        17 => "IVIRT",
        18 => "DPUSB",
        i32::MIN => "INT",
        _ => "OTHER",
    }
}

/// Arma el ID estable `FAB-PPPP-CONECTORn` (RF-02).
///
/// `connector_instance` viene en base 0 de Windows y se escribe en base 1
/// (`DP1`, `HDMI1`), como en los ejemplos de la especificación.
pub fn build_id(
    manufacture_id: u16,
    product_code: u16,
    output_technology: i32,
    connector_instance: u32,
) -> String {
    let manu = decode_manufacturer(manufacture_id).unwrap_or_else(|| "UNK".to_owned());
    format!(
        "{manu}-{product_code:04X}-{}{}",
        connector_label(output_technology),
        connector_instance.saturating_add(1)
    )
}

/// ID de último recurso cuando `QueryDisplayConfig` no entrega datos del
/// monitor: se arma con el nombre GDI (`\\.\DISPLAY2`) y el ordinal dentro del
/// `HMONITOR`. No sobrevive a cambios de monitor principal, pero evita perder
/// el monitor.
pub fn fallback_id(gdi_name: &str, ordinal: usize) -> String {
    let clean: String = gdi_name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    format!("UNK-0000-{clean}-{ordinal}")
}

/// Hace únicos los IDs repetidos (dos monitores idénticos que el sistema no
/// distingue): el segundo pasa a `ID-2`, el tercero a `ID-3`, y así.
pub fn dedup_ids(ids: &mut [String]) {
    for i in 1..ids.len() {
        let base = ids[i].clone();
        let mut n = 1;
        while ids[..i].contains(&ids[i]) {
            n += 1;
            ids[i] = format!("{base}-{n}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fabricante_con_bytes_intercambiados() {
        // "SAM" = 0x4C2D en el EDID; Windows lo entrega como 0x2D4C.
        assert_eq!(decode_manufacturer(0x2D4C).as_deref(), Some("SAM"));
    }

    #[test]
    fn fabricante_en_orden_directo_si_el_intercambiado_no_vale() {
        // 0x04A1 intercambiado = 0xA104 (bit 15 activo → inválido); directo
        // son 00001 00101 00001 = "AEA".
        assert_eq!(decode_manufacturer(0x04A1).as_deref(), Some("AEA"));
    }

    #[test]
    fn fabricante_invalido() {
        assert_eq!(decode_manufacturer(0x0000), None);
        assert_eq!(decode_manufacturer(0xFFFF), None);
    }

    #[test]
    fn gsm_se_decodifica() {
        // "GSM" = 00111 10011 01101 = 0x1E6D en EDID → 0x6D1E en Windows.
        assert_eq!(decode_manufacturer(0x6D1E).as_deref(), Some("GSM"));
    }

    #[test]
    fn etiquetas_de_conector() {
        assert_eq!(connector_label(10), "DP");
        assert_eq!(connector_label(5), "HDMI");
        assert_eq!(connector_label(4), "DVI");
        assert_eq!(connector_label(0), "VGA");
        assert_eq!(connector_label(i32::MIN), "INT");
        assert_eq!(connector_label(-1), "OTHER");
        assert_eq!(connector_label(99), "OTHER");
    }

    #[test]
    fn id_estable_formato_spec() {
        assert_eq!(build_id(0x2D4C, 0x7123, 10, 0), "SAM-7123-DP1");
        assert_eq!(build_id(0x6D1E, 0x5B7F, 5, 0), "GSM-5B7F-HDMI1");
        assert_eq!(build_id(0x2D4C, 0x7123, 10, 1), "SAM-7123-DP2");
    }

    #[test]
    fn id_con_fabricante_desconocido() {
        assert_eq!(build_id(0, 0x00AB, 5, 0), "UNK-00AB-HDMI1");
    }

    #[test]
    fn id_fallback() {
        assert_eq!(fallback_id(r"\\.\DISPLAY2", 0), "UNK-0000-DISPLAY2-0");
    }

    #[test]
    fn dedup_distingue_repetidos() {
        let mut ids = vec!["A-1".to_owned(), "B-1".to_owned(), "A-1".to_owned()];
        ids.push("A-1".to_owned());
        dedup_ids(&mut ids);
        assert_eq!(ids, ["A-1", "B-1", "A-1-2", "A-1-3"]);
    }

    #[test]
    fn dedup_sin_repetidos_no_cambia_nada() {
        let mut ids = vec!["A-1".to_owned(), "B-1".to_owned()];
        dedup_ids(&mut ids);
        assert_eq!(ids, ["A-1", "B-1"]);
    }
}
