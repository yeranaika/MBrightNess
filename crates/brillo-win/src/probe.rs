//! Probe de compilación de T0 (supuestos 1 y 2 de `docs/SUPUESTOS.md`).
//!
//! Referencia, con sus firmas reales del crate `windows`, las funciones que
//! necesita T4:
//!
//! - `windows::Win32::Devices::Display`: `GetNumberOfPhysicalMonitorsFromHMONITOR`,
//!   `GetPhysicalMonitorsFromHMONITOR`, `DestroyPhysicalMonitor`,
//!   `GetMonitorBrightness`, `SetMonitorBrightness`,
//!   `GetVCPFeatureAndVCPFeatureReply`, `SetVCPFeature`,
//!   `GetDisplayConfigBufferSizes`, `QueryDisplayConfig`,
//!   `DisplayConfigGetDeviceInfo` + `DISPLAYCONFIG_TARGET_DEVICE_NAME`.
//! - `windows::Win32::Graphics::Gdi`: `HMONITOR`.
//!
//! Si este módulo compila con `cargo check --target x86_64-pc-windows-gnu`,
//! queda confirmado en qué módulo están y qué features las activan. No es el
//! backend real (eso es `ddc.rs`, de T4); su ejecución en el PC queda pendiente.

use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitor, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
    GetVCPFeatureAndVCPFeatureReply, QueryDisplayConfig, SetMonitorBrightness, SetVCPFeature,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, PHYSICAL_MONITOR, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Gdi::HMONITOR;

/// Código VCP de brillo (luminancia) en MCCS.
pub const VCP_BRIGHTNESS: u8 = 0x10;

/// Lectura de brillo de un monitor físico, por ambas vías (DDC alto nivel y VCP 0x10).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeBrightness {
    /// Descripción del monitor físico (UTF-16 decodificado).
    pub description: String,
    /// `(mín, actual, máx)` de `GetMonitorBrightness`, si respondió.
    pub high_level: Option<(u32, u32, u32)>,
    /// `(actual, máx)` de `GetVCPFeatureAndVCPFeatureReply(0x10)`, si respondió.
    pub vcp: Option<(u32, u32)>,
}

/// Datos de un destino de `QueryDisplayConfig` + `DisplayConfigGetDeviceInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeTarget {
    /// Nombre amigable EDID (`monitorFriendlyDeviceName`).
    pub friendly_name: String,
    /// Fabricante EDID (`edidManufactureId`, 3 letras comprimidas en 16 bits).
    pub edid_manufacture_id: u16,
    /// Código de producto EDID (`edidProductCodeId`).
    pub edid_product_code_id: u16,
    /// Instancia del conector (`connectorInstance`).
    pub connector_instance: u32,
    /// Tecnología de salida (`outputTechnology`, valor crudo).
    pub output_technology: i32,
}

fn utf16(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Lee el brillo de cada monitor físico de `hmonitor` y, si `write` trae un
/// valor, lo escribe con `SetMonitorBrightness` y, si falla, con `SetVCPFeature(0x10)`.
/// Siempre libera los handles con `DestroyPhysicalMonitor`.
pub fn probe_hmonitor(
    hmonitor: HMONITOR,
    write: Option<u32>,
) -> windows::core::Result<Vec<ProbeBrightness>> {
    let mut count = 0u32;
    // SAFETY: `count` es un puntero válido a u32 durante la llamada.
    unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count)? };
    let mut monitors = vec![PHYSICAL_MONITOR::default(); count as usize];
    // SAFETY: el slice tiene exactamente `count` elementos inicializados.
    unsafe { GetPhysicalMonitorsFromHMONITOR(hmonitor, &mut monitors)? };

    let mut out = Vec::with_capacity(monitors.len());
    for pm in &monitors {
        let h = pm.hPhysicalMonitor;
        let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
        // SAFETY: `h` es un handle físico válido hasta DestroyPhysicalMonitor;
        // los punteros apuntan a variables locales.
        let high_level = (unsafe { GetMonitorBrightness(h, &mut min, &mut cur, &mut max) } != 0)
            .then_some((min, cur, max));
        let (mut vcur, mut vmax) = (0u32, 0u32);
        // SAFETY: ídem; `pvct` es opcional y se omite.
        let vcp = (unsafe {
            GetVCPFeatureAndVCPFeatureReply(h, VCP_BRIGHTNESS, None, &mut vcur, Some(&mut vmax))
        } != 0)
            .then_some((vcur, vmax));
        if let Some(value) = write {
            // SAFETY: `h` sigue siendo válido.
            if unsafe { SetMonitorBrightness(h, value) } == 0 {
                // SAFETY: `h` sigue siendo válido.
                let _ = unsafe { SetVCPFeature(h, VCP_BRIGHTNESS, value) };
            }
        }
        out.push(ProbeBrightness {
            // `PHYSICAL_MONITOR` es `#[repr(packed(1))]`: se copia el campo antes
            // de tomar referencias (E0793).
            description: utf16(&{ pm.szPhysicalMonitorDescription }),
            high_level,
            vcp,
        });
    }
    for pm in &monitors {
        // SAFETY: cada handle se destruye una sola vez (RNF-10).
        unsafe { DestroyPhysicalMonitor(pm.hPhysicalMonitor)? };
    }
    Ok(out)
}

/// Enumera los destinos activos con `QueryDisplayConfig` y pide a cada uno
/// su nombre amigable y códigos EDID con `DisplayConfigGetDeviceInfo`.
pub fn probe_display_config() -> windows::core::Result<Vec<ProbeTarget>> {
    let (mut npaths, mut nmodes) = (0u32, 0u32);
    // SAFETY: punteros a variables locales.
    unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut npaths, &mut nmodes) }.ok()?;
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); npaths as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nmodes as usize];
    // SAFETY: los buffers tienen el tamaño informado en npaths/nmodes.
    let err = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut npaths,
            paths.as_mut_ptr(),
            &mut nmodes,
            modes.as_mut_ptr(),
            None,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(err.into());
    }
    paths.truncate(npaths as usize);

    let mut out = Vec::with_capacity(paths.len());
    for path in &paths {
        let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
        name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
        name.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
        name.header.adapterId = path.targetInfo.adapterId;
        name.header.id = path.targetInfo.id;
        // SAFETY: `header` es el primer campo de una estructura del tamaño indicado.
        let rc = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
        if rc != 0 {
            continue;
        }
        out.push(ProbeTarget {
            friendly_name: utf16(&name.monitorFriendlyDeviceName),
            edid_manufacture_id: name.edidManufactureId,
            edid_product_code_id: name.edidProductCodeId,
            connector_instance: name.connectorInstance,
            output_technology: name.outputTechnology.0,
        });
    }
    Ok(out)
}
