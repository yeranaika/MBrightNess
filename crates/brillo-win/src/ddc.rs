//! Backend DDC/CI de MBrightNess (T4; RF-01 a RF-05, RNF-10).
//!
//! El módulo tiene dos partes:
//!
//! - **Lógica pura** (compila y se prueba en Linux): escala porcentaje ↔ rango
//!   VCP, política de reintentos con timeout por monitor, y el trait [`VcpIo`]
//!   que abstrae las cuatro llamadas de bajo nivel. Permite probar RF-04 con
//!   un monitor simulado que falla N veces.
//! - **Backend Windows** (`#[cfg(windows)]`): [`DdcBackend`], que implementa
//!   `BrightnessBackend` con `EnumDisplayMonitors` +
//!   `GetPhysicalMonitorsFromHMONITOR`, el ID estable de `QueryDisplayConfig`
//!   (ver [`crate::ids`]) y un guard RAII que llama a `DestroyPhysicalMonitor`
//!   en todos los caminos.

use std::time::{Duration, Instant};

/// Código VCP de brillo (luminancia) en MCCS.
pub const VCP_BRIGHTNESS: u8 = 0x10;
/// Intentos máximos por operación (RF-04).
pub const MAX_ATTEMPTS: u32 = 3;
/// Espera entre intentos (RF-04).
pub const RETRY_DELAY: Duration = Duration::from_millis(50);
/// Tiempo máximo que se dedica a una operación sobre un monitor.
pub const MONITOR_TIMEOUT: Duration = Duration::from_millis(500);

/// Valor de `SetThreadExecutionState`: mantener el estado hasta nuevo aviso.
pub const ES_CONTINUOUS_BITS: u32 = 0x8000_0000;
/// Valor de `SetThreadExecutionState`: el sistema no debe suspenderse.
pub const ES_SYSTEM_REQUIRED_BITS: u32 = 0x0000_0001;

/// Estado de ejecución a restituir tras escribir, dado el que devolvió
/// `SetThreadExecutionState` al activar `ES_CONTINUOUS | ES_SYSTEM_REQUIRED`.
///
/// Si el hilo ya tenía un estado continuo se vuelve a ese; si no (o la llamada
/// falló y devolvió 0) se limpia con `ES_CONTINUOUS` solo.
pub fn execution_state_to_restore(previous: u32) -> u32 {
    if previous & ES_CONTINUOUS_BITS != 0 {
        previous
    } else {
        ES_CONTINUOUS_BITS
    }
}

/// Lectura cruda de brillo de un monitor, en unidades VCP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawBrightness {
    /// Valor mínimo que acepta el monitor.
    pub min: u32,
    /// Valor actual.
    pub cur: u32,
    /// Valor máximo que acepta el monitor.
    pub max: u32,
}

impl RawBrightness {
    /// Valor actual como porcentaje 0..=100.
    pub fn pct(&self) -> u8 {
        raw_to_pct(self.cur, self.min, self.max)
    }
}

/// Convierte un porcentaje 0..=100 al rango real `[min, max]` del monitor
/// (RF-03). Porcentajes mayores que 100 se acotan a 100.
pub fn pct_to_raw(pct: u8, min: u32, max: u32) -> u32 {
    let span = u64::from(max.saturating_sub(min));
    let pct = u64::from(pct.min(100));
    // El redondeo al más cercano mantiene `raw_to_pct(pct_to_raw(p)) == p`
    // cuando el rango tiene al menos 100 pasos.
    let offset = (pct * span + 50) / 100;
    min.saturating_add(u32::try_from(offset).unwrap_or(u32::MAX))
}

/// Convierte un valor crudo del monitor a porcentaje 0..=100 (RF-03).
/// Un rango degenerado (`max <= min`) da 0.
pub fn raw_to_pct(raw: u32, min: u32, max: u32) -> u8 {
    if max <= min {
        return 0;
    }
    let span = u64::from(max - min);
    let off = u64::from(raw.clamp(min, max) - min);
    let pct = (off * 100 + span / 2) / span;
    u8::try_from(pct.min(100)).unwrap_or(100)
}

/// Política de reintentos de una operación DDC (RF-04).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Intentos totales (el primero incluido).
    pub attempts: u32,
    /// Espera entre intentos.
    pub delay: Duration,
    /// Tiempo máximo total; si la siguiente espera lo superaría, se rinde.
    pub budget: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        RetryPolicy {
            attempts: MAX_ATTEMPTS,
            delay: RETRY_DELAY,
            budget: MONITOR_TIMEOUT,
        }
    }
}

/// Por qué se rindió [`retry`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryError {
    /// Se agotaron los intentos sin éxito.
    Exhausted,
    /// Se acabó el tiempo por monitor antes de agotar los intentos.
    Timeout,
}

/// Ejecuta `op` hasta que devuelva `Some`, con la política dada. `sleep`
/// espera entre intentos (inyectable para las pruebas).
///
/// Una llamada bloqueada dentro de `op` no se puede interrumpir: el timeout
/// se comprueba entre intentos.
pub fn retry<T>(
    policy: &RetryPolicy,
    mut op: impl FnMut() -> Option<T>,
    mut sleep: impl FnMut(Duration),
) -> Result<T, RetryError> {
    let start = Instant::now();
    for attempt in 1..=policy.attempts {
        if let Some(v) = op() {
            return Ok(v);
        }
        if attempt == policy.attempts {
            break;
        }
        if start.elapsed().saturating_add(policy.delay) >= policy.budget {
            return Err(RetryError::Timeout);
        }
        sleep(policy.delay);
    }
    Err(RetryError::Exhausted)
}

/// Las cuatro llamadas de bajo nivel sobre un monitor físico. Cada una
/// devuelve `None`/`false` si la API del sistema falló.
pub trait VcpIo {
    /// `GetMonitorBrightness`: `(mín, actual, máx)`.
    fn get_brightness(&self) -> Option<RawBrightness>;
    /// `GetVCPFeatureAndVCPFeatureReply(0x10)`: `(actual, máx)`.
    fn get_vcp(&self) -> Option<(u32, u32)>;
    /// `SetMonitorBrightness`.
    fn set_brightness(&self, raw: u32) -> bool;
    /// `SetVCPFeature(0x10)`.
    fn set_vcp(&self, raw: u32) -> bool;
}

/// Un intento de lectura: alto nivel y, si falla o trae un rango inútil, VCP 0x10.
pub fn read_raw(io: &dyn VcpIo) -> Option<RawBrightness> {
    if let Some(r) = io.get_brightness().filter(|r| r.max > r.min) {
        return Some(r);
    }
    io.get_vcp()
        .filter(|&(_, max)| max > 0)
        .map(|(cur, max)| RawBrightness { min: 0, cur, max })
}

/// Un intento de escritura: `SetMonitorBrightness` y, si falla, VCP 0x10 (RF-04).
pub fn write_raw(io: &dyn VcpIo, raw: u32) -> bool {
    io.set_brightness(raw) || io.set_vcp(raw)
}

/// Lee el brillo con reintentos (RF-04).
pub fn read_with_retry(
    io: &dyn VcpIo,
    policy: &RetryPolicy,
    sleep: impl FnMut(Duration),
) -> Result<RawBrightness, RetryError> {
    retry(policy, || read_raw(io), sleep)
}

/// Escribe el brillo con reintentos (RF-04).
pub fn write_with_retry(
    io: &dyn VcpIo,
    raw: u32,
    policy: &RetryPolicy,
    sleep: impl FnMut(Duration),
) -> Result<(), RetryError> {
    retry(policy, || write_raw(io, raw).then_some(()), sleep)
}

#[cfg(windows)]
pub use imp::DdcBackend;

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::thread;

    use brillo_core::backend::{BackendError, BrightnessBackend};
    use brillo_core::model::{MonitorId, MonitorInfo};
    use windows::Win32::Devices::Display::{
        DestroyPhysicalMonitor, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
        GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
        GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, QueryDisplayConfig,
        SetMonitorBrightness, SetVCPFeature, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DISPLAYCONFIG_TARGET_DEVICE_NAME, PHYSICAL_MONITOR, QDC_ONLY_ACTIVE_PATHS,
    };
    use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
    };
    use windows::Win32::System::Power::{SetThreadExecutionState, EXECUTION_STATE};

    use super::{
        execution_state_to_restore, pct_to_raw, read_with_retry, write_with_retry, RawBrightness,
        RetryError, RetryPolicy, VcpIo, ES_CONTINUOUS_BITS, ES_SYSTEM_REQUIRED_BITS,
        VCP_BRIGHTNESS,
    };
    use crate::ids;

    fn utf16(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    /// Operaciones DDC sobre un handle de monitor físico.
    struct WinIo(HANDLE);

    impl VcpIo for WinIo {
        fn get_brightness(&self) -> Option<RawBrightness> {
            let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
            // SAFETY: el handle es válido mientras viva el `PhysicalGuard` que
            // lo creó; los punteros apuntan a variables locales.
            let ok = unsafe { GetMonitorBrightness(self.0, &mut min, &mut cur, &mut max) };
            (ok != 0).then_some(RawBrightness { min, cur, max })
        }

        fn get_vcp(&self) -> Option<(u32, u32)> {
            let (mut cur, mut max) = (0u32, 0u32);
            // SAFETY: ídem; `pvct` es opcional y se omite.
            let ok = unsafe {
                GetVCPFeatureAndVCPFeatureReply(
                    self.0,
                    VCP_BRIGHTNESS,
                    None,
                    &mut cur,
                    Some(&mut max),
                )
            };
            (ok != 0).then_some((cur, max))
        }

        fn set_brightness(&self, raw: u32) -> bool {
            // SAFETY: handle válido (ver arriba).
            unsafe { SetMonitorBrightness(self.0, raw) != 0 }
        }

        fn set_vcp(&self, raw: u32) -> bool {
            // SAFETY: handle válido (ver arriba).
            unsafe { SetVCPFeature(self.0, VCP_BRIGHTNESS, raw) != 0 }
        }
    }

    /// Handles físicos de un `HMONITOR`. Su `Drop` llama a
    /// `DestroyPhysicalMonitor` en cada handle, también en caminos de error
    /// (RNF-10).
    struct PhysicalGuard {
        monitors: Vec<PHYSICAL_MONITOR>,
    }

    impl PhysicalGuard {
        fn open(hmonitor: isize) -> Result<Self, String> {
            let hm = HMONITOR(hmonitor as *mut c_void);
            let mut count = 0u32;
            // SAFETY: `count` es un puntero válido a u32 durante la llamada.
            unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hm, &mut count) }
                .map_err(|e| e.to_string())?;
            // El guard se crea antes de llenar el arreglo: si la llamada falla
            // a medias, el `Drop` ignora los handles nulos.
            let mut guard = PhysicalGuard {
                monitors: vec![PHYSICAL_MONITOR::default(); count as usize],
            };
            if count > 0 {
                // SAFETY: el slice tiene exactamente `count` elementos inicializados.
                unsafe { GetPhysicalMonitorsFromHMONITOR(hm, &mut guard.monitors) }
                    .map_err(|e| e.to_string())?;
            }
            Ok(guard)
        }

        fn io(&self, index: usize) -> Option<WinIo> {
            self.monitors
                .get(index)
                .map(|pm| WinIo(pm.hPhysicalMonitor))
        }
    }

    impl Drop for PhysicalGuard {
        fn drop(&mut self) {
            for pm in &self.monitors {
                let h = { pm.hPhysicalMonitor };
                if !h.is_invalid() {
                    // SAFETY: cada handle se destruye una sola vez, aquí.
                    let _ = unsafe { DestroyPhysicalMonitor(h) };
                }
            }
        }
    }

    /// Mantiene el sistema despierto mientras se escribe y restituye el estado
    /// anterior al soltarse.
    struct ExecutionStateGuard {
        previous: u32,
    }

    impl ExecutionStateGuard {
        fn new() -> Self {
            // SAFETY: llamada sin punteros; solo afecta al hilo actual.
            let previous = unsafe {
                SetThreadExecutionState(EXECUTION_STATE(
                    ES_CONTINUOUS_BITS | ES_SYSTEM_REQUIRED_BITS,
                ))
            };
            ExecutionStateGuard {
                previous: previous.0,
            }
        }
    }

    impl Drop for ExecutionStateGuard {
        fn drop(&mut self) {
            // SAFETY: llamada sin punteros; solo afecta al hilo actual.
            unsafe {
                SetThreadExecutionState(EXECUTION_STATE(execution_state_to_restore(self.previous)));
            }
        }
    }

    unsafe extern "system" fn collect_monitor(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> windows::core::BOOL {
        // SAFETY: `data` es el `*mut Vec<isize>` que pasa `enumerate_hmonitors`,
        // vivo durante toda la enumeración.
        let list = unsafe { &mut *(data.0 as *mut Vec<isize>) };
        list.push(hmonitor.0 as isize);
        windows::core::BOOL(1)
    }

    fn enumerate_hmonitors() -> Result<Vec<isize>, String> {
        let mut list: Vec<isize> = Vec::new();
        // SAFETY: el puntero a `list` solo se usa dentro de la llamada.
        let ok = unsafe {
            EnumDisplayMonitors(
                None,
                None,
                Some(collect_monitor),
                LPARAM(&mut list as *mut Vec<isize> as isize),
            )
        };
        if ok.as_bool() {
            Ok(list)
        } else {
            Err("EnumDisplayMonitors falló".to_owned())
        }
    }

    /// Nombre GDI (`\\.\DISPLAY1`) del `HMONITOR`.
    fn gdi_name(hmonitor: isize) -> Option<String> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `MONITORINFOEXW` empieza con un `MONITORINFO` y `cbSize` indica
        // el tamaño de la estructura extendida.
        let ok = unsafe {
            GetMonitorInfoW(
                HMONITOR(hmonitor as *mut c_void),
                &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
            )
        };
        ok.as_bool().then(|| utf16(&info.szDevice))
    }

    /// Un destino activo de `QueryDisplayConfig`.
    struct TargetData {
        gdi_name: String,
        friendly: String,
        manufacture_id: u16,
        product_code: u16,
        output_technology: i32,
        connector_instance: u32,
    }

    /// Destinos activos en orden de ruta. Si el sistema falla devuelve vacío:
    /// los monitores se listan igual, con ID de respaldo.
    fn query_targets() -> Vec<TargetData> {
        let (mut npaths, mut nmodes) = (0u32, 0u32);
        // SAFETY: punteros a variables locales.
        if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut npaths, &mut nmodes) }
            != ERROR_SUCCESS
        {
            return Vec::new();
        }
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
            return Vec::new();
        }
        paths.truncate(npaths as usize);

        let mut out = Vec::with_capacity(paths.len());
        for path in &paths {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.adapterId = path.sourceInfo.adapterId;
            src.header.id = path.sourceInfo.id;
            // SAFETY: `header` es el primer campo de una estructura del tamaño indicado.
            if unsafe { DisplayConfigGetDeviceInfo(&mut src.header) } != 0 {
                continue;
            }

            let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            name.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            name.header.adapterId = path.targetInfo.adapterId;
            name.header.id = path.targetInfo.id;
            // SAFETY: ídem.
            if unsafe { DisplayConfigGetDeviceInfo(&mut name.header) } != 0 {
                continue;
            }
            out.push(TargetData {
                gdi_name: utf16(&src.viewGdiDeviceName),
                friendly: utf16(&name.monitorFriendlyDeviceName),
                manufacture_id: name.edidManufactureId,
                product_code: name.edidProductCodeId,
                output_technology: name.outputTechnology.0,
                connector_instance: name.connectorInstance,
            });
        }
        out
    }

    /// Un monitor conocido, con lo necesario para volver a abrirlo.
    struct Entry {
        id: MonitorId,
        name: String,
        manufacturer: String,
        connector: String,
        hmonitor: isize,
        phys_index: usize,
        range: Option<(u32, u32)>,
        ddc: bool,
        brightness: Option<u8>,
    }

    /// Backend DDC/CI real (RF-01 a RF-05).
    ///
    /// Guarda en caché el `HMONITOR` y el rango VCP de cada monitor; los handles
    /// físicos se abren y se destruyen en cada operación (RNF-10). Si un
    /// `HMONITOR` quedó obsoleto, la operación refresca la lista y reintenta.
    #[derive(Default)]
    pub struct DdcBackend {
        entries: Vec<Entry>,
        policy: RetryPolicy,
    }

    /// Datos extra de un monitor, para diagnóstico (`examples/ddc_probe.rs`).
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct MonitorDetail {
        /// ID estable.
        pub id: MonitorId,
        /// Nombre amigable.
        pub name: String,
        /// Fabricante EDID de 3 letras (`"UNK"` si no se pudo decodificar).
        pub manufacturer: String,
        /// Tipo de conector (`"DP"`, `"HDMI"`, ...).
        pub connector: String,
        /// Rango VCP `(mín, máx)` conocido, si se pudo leer.
        pub range: Option<(u32, u32)>,
    }

    impl DdcBackend {
        /// Crea el backend; la primera operación enumera los monitores.
        pub fn new() -> Self {
            Self::default()
        }

        /// Datos extra de los monitores conocidos tras el último `list`.
        pub fn details(&self) -> Vec<MonitorDetail> {
            self.entries
                .iter()
                .map(|e| MonitorDetail {
                    id: e.id.clone(),
                    name: e.name.clone(),
                    manufacturer: e.manufacturer.clone(),
                    connector: e.connector.clone(),
                    range: e.range,
                })
                .collect()
        }

        /// Enumera los monitores y reconstruye la caché (RF-01, RF-02).
        fn refresh(&mut self) -> Result<(), BackendError> {
            let targets = query_targets();
            let hmonitors = enumerate_hmonitors().map_err(BackendError::Io)?;
            let policy = self.policy;
            let mut raw: Vec<(String, Entry)> = Vec::new();

            for hm in hmonitors {
                // Un monitor que falla no detiene a los otros (RNF-09).
                let Ok(guard) = PhysicalGuard::open(hm) else {
                    continue;
                };
                let gdi = gdi_name(hm).unwrap_or_default();
                let group: Vec<&TargetData> =
                    targets.iter().filter(|t| t.gdi_name == gdi).collect();
                for (i, pm) in guard.monitors.iter().enumerate() {
                    let description = utf16(&{ pm.szPhysicalMonitorDescription });
                    let target = group.get(i);
                    let (id, name, manufacturer, connector) = match target {
                        Some(t) => (
                            ids::build_id(
                                t.manufacture_id,
                                t.product_code,
                                t.output_technology,
                                t.connector_instance,
                            ),
                            if t.friendly.is_empty() {
                                description.clone()
                            } else {
                                t.friendly.clone()
                            },
                            ids::decode_manufacturer(t.manufacture_id)
                                .unwrap_or_else(|| "UNK".to_owned()),
                            ids::connector_label(t.output_technology).to_owned(),
                        ),
                        None => (
                            ids::fallback_id(&gdi, i),
                            description.clone(),
                            "UNK".to_owned(),
                            "OTHER".to_owned(),
                        ),
                    };
                    let read = guard
                        .io(i)
                        .and_then(|io| read_with_retry(&io, &policy, thread::sleep).ok());
                    raw.push((
                        id.clone(),
                        Entry {
                            id: MonitorId(id),
                            name,
                            manufacturer,
                            connector,
                            hmonitor: hm,
                            phys_index: i,
                            range: read.map(|r| (r.min, r.max)),
                            ddc: read.is_some(),
                            brightness: read.map(|r| r.pct()),
                        },
                    ));
                }
                // `guard` se suelta aquí: DestroyPhysicalMonitor en cada vuelta.
            }

            raw.sort_by(|a, b| a.0.cmp(&b.0));
            let mut ids: Vec<String> = raw.iter().map(|(id, _)| id.clone()).collect();
            ids::dedup_ids(&mut ids);
            self.entries = raw
                .into_iter()
                .zip(ids)
                .map(|((_, mut e), id)| {
                    e.id = MonitorId(id);
                    e
                })
                .collect();
            Ok(())
        }

        /// Abre los handles físicos del monitor `id`; si la caché está obsoleta
        /// refresca una vez. Devuelve el índice en `entries` y el guard.
        fn open_for(&mut self, id: &MonitorId) -> Result<(usize, PhysicalGuard), BackendError> {
            for attempt in 0..2 {
                if let Some(idx) = self.entries.iter().position(|e| &e.id == id) {
                    let e = &self.entries[idx];
                    if let Ok(g) = PhysicalGuard::open(e.hmonitor) {
                        if e.phys_index < g.monitors.len() {
                            return Ok((idx, g));
                        }
                    }
                }
                if attempt == 0 {
                    self.refresh()?;
                }
            }
            Err(BackendError::NotFound(id.clone()))
        }

        fn map_retry_error(id: &MonitorId, e: RetryError) -> BackendError {
            match e {
                RetryError::Exhausted => BackendError::NoDdc(id.clone()),
                RetryError::Timeout => {
                    BackendError::Io(format!("tiempo agotado (500 ms) en el monitor {id}"))
                }
            }
        }
    }

    impl BrightnessBackend for DdcBackend {
        fn list(&mut self) -> Result<Vec<MonitorInfo>, BackendError> {
            self.refresh()?;
            Ok(self
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| MonitorInfo {
                    index: u8::try_from(i + 1).unwrap_or(u8::MAX),
                    id: e.id.clone(),
                    alias: None,
                    name: e.name.clone(),
                    ddc: e.ddc,
                    brightness: e.brightness,
                })
                .collect())
        }

        fn get(&mut self, id: &MonitorId) -> Result<u8, BackendError> {
            let (idx, guard) = self.open_for(id)?;
            let io = guard
                .io(self.entries[idx].phys_index)
                .ok_or_else(|| BackendError::NotFound(id.clone()))?;
            let result = read_with_retry(&io, &self.policy, thread::sleep);
            let entry = &mut self.entries[idx];
            match result {
                Ok(raw) => {
                    entry.range = Some((raw.min, raw.max));
                    entry.ddc = true;
                    entry.brightness = Some(raw.pct());
                    Ok(raw.pct())
                }
                Err(e) => {
                    if e == RetryError::Exhausted {
                        entry.ddc = false;
                        entry.brightness = None;
                    }
                    Err(Self::map_retry_error(id, e))
                }
            }
        }

        fn set(&mut self, id: &MonitorId, pct: u8) -> Result<(), BackendError> {
            if pct > 100 {
                return Err(BackendError::Io(format!("brillo fuera de rango: {pct}")));
            }
            // Evita que el sistema se suspenda a mitad de la escritura; el
            // estado se restituye al salir, también por error.
            let _awake = ExecutionStateGuard::new();
            let (idx, guard) = self.open_for(id)?;
            let io = guard
                .io(self.entries[idx].phys_index)
                .ok_or_else(|| BackendError::NotFound(id.clone()))?;
            let policy = self.policy;

            let range = match self.entries[idx].range {
                Some(r) => r,
                None => {
                    let raw = read_with_retry(&io, &policy, thread::sleep)
                        .map_err(|e| Self::map_retry_error(id, e))?;
                    self.entries[idx].range = Some((raw.min, raw.max));
                    (raw.min, raw.max)
                }
            };
            let raw = pct_to_raw(pct, range.0, range.1);
            let entry = &mut self.entries[idx];
            match write_with_retry(&io, raw, &policy, thread::sleep) {
                Ok(()) => {
                    entry.ddc = true;
                    entry.brightness = Some(pct);
                    Ok(())
                }
                Err(e) => Err(Self::map_retry_error(id, e)),
            }
        }
    }
}

#[cfg(windows)]
pub use imp::MonitorDetail;

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Monitor simulado: cada operación falla mientras queden fallos programados.
    struct FakeIo {
        range: Option<RawBrightness>,
        vcp: Option<(u32, u32)>,
        set_brightness_failures: Cell<u32>,
        set_vcp_failures: Cell<u32>,
        written: Cell<Option<u32>>,
        calls: Cell<u32>,
    }

    impl FakeIo {
        fn new() -> Self {
            FakeIo {
                range: Some(RawBrightness {
                    min: 0,
                    cur: 40,
                    max: 100,
                }),
                vcp: Some((40, 100)),
                set_brightness_failures: Cell::new(0),
                set_vcp_failures: Cell::new(0),
                written: Cell::new(None),
                calls: Cell::new(0),
            }
        }
    }

    fn consume(counter: &Cell<u32>) -> bool {
        let n = counter.get();
        if n > 0 {
            counter.set(n - 1);
            true
        } else {
            false
        }
    }

    impl VcpIo for FakeIo {
        fn get_brightness(&self) -> Option<RawBrightness> {
            self.calls.set(self.calls.get() + 1);
            self.range
        }
        fn get_vcp(&self) -> Option<(u32, u32)> {
            self.vcp
        }
        fn set_brightness(&self, raw: u32) -> bool {
            self.calls.set(self.calls.get() + 1);
            if consume(&self.set_brightness_failures) {
                return false;
            }
            self.written.set(Some(raw));
            true
        }
        fn set_vcp(&self, raw: u32) -> bool {
            if consume(&self.set_vcp_failures) {
                return false;
            }
            self.written.set(Some(raw));
            true
        }
    }

    fn fast_policy() -> RetryPolicy {
        RetryPolicy {
            attempts: 3,
            delay: Duration::from_millis(1),
            budget: Duration::from_secs(5),
        }
    }

    #[test]
    fn escala_0_50_100_en_rango_0_100() {
        assert_eq!(pct_to_raw(0, 0, 100), 0);
        assert_eq!(pct_to_raw(50, 0, 100), 50);
        assert_eq!(pct_to_raw(100, 0, 100), 100);
    }

    #[test]
    fn escala_a_rango_real_con_minimo() {
        // Monitor que reporta 10..=90.
        assert_eq!(pct_to_raw(0, 10, 90), 10);
        assert_eq!(pct_to_raw(50, 10, 90), 50);
        assert_eq!(pct_to_raw(100, 10, 90), 90);
        assert_eq!(raw_to_pct(10, 10, 90), 0);
        assert_eq!(raw_to_pct(50, 10, 90), 50);
        assert_eq!(raw_to_pct(90, 10, 90), 100);
    }

    #[test]
    fn escala_ida_y_vuelta_con_rango_amplio() {
        for (min, max) in [(0, 100), (0, 255), (0, 1000), (20, 220)] {
            for pct in 0..=100u8 {
                let raw = pct_to_raw(pct, min, max);
                assert!((min..=max).contains(&raw));
                assert_eq!(raw_to_pct(raw, min, max), pct, "rango {min}..{max}");
            }
        }
    }

    #[test]
    fn escala_acota_valores_fuera_de_rango() {
        assert_eq!(pct_to_raw(200, 0, 100), 100);
        assert_eq!(raw_to_pct(500, 0, 100), 100);
        assert_eq!(raw_to_pct(5, 10, 90), 0);
    }

    #[test]
    fn rango_degenerado_da_cero() {
        assert_eq!(raw_to_pct(50, 50, 50), 0);
        assert_eq!(raw_to_pct(50, 60, 40), 0);
        assert_eq!(pct_to_raw(50, 50, 50), 50);
    }

    #[test]
    fn raw_brightness_pct() {
        let r = RawBrightness {
            min: 0,
            cur: 128,
            max: 255,
        };
        assert_eq!(r.pct(), 50);
    }

    #[test]
    fn lectura_prefiere_alto_nivel() {
        let io = FakeIo::new();
        let raw = read_raw(&io);
        assert_eq!(raw.map(|r| r.cur), Some(40));
    }

    #[test]
    fn lectura_cae_a_vcp_si_alto_nivel_falla() {
        let mut io = FakeIo::new();
        io.range = None;
        io.vcp = Some((30, 200));
        assert_eq!(
            read_raw(&io),
            Some(RawBrightness {
                min: 0,
                cur: 30,
                max: 200
            })
        );
    }

    #[test]
    fn lectura_cae_a_vcp_si_el_rango_alto_nivel_es_inutil() {
        let mut io = FakeIo::new();
        io.range = Some(RawBrightness {
            min: 0,
            cur: 0,
            max: 0,
        });
        io.vcp = Some((10, 100));
        assert_eq!(read_raw(&io).map(|r| r.max), Some(100));
    }

    #[test]
    fn sin_ddc_la_lectura_agota_los_intentos() {
        let mut io = FakeIo::new();
        io.range = None;
        io.vcp = None;
        let mut sleeps = 0;
        let r = read_with_retry(&io, &fast_policy(), |_| sleeps += 1);
        assert_eq!(r, Err(RetryError::Exhausted));
        // 3 intentos → 2 esperas de 50 ms entre ellos.
        assert_eq!(sleeps, 2);
    }

    #[test]
    fn escritura_cae_a_vcp_si_set_monitor_brightness_falla() {
        let io = FakeIo::new();
        io.set_brightness_failures.set(1);
        assert!(write_raw(&io, 77));
        assert_eq!(io.written.get(), Some(77));
    }

    #[test]
    fn rf_04_falla_dos_veces_y_acierta_a_la_tercera() {
        let io = FakeIo::new();
        // Intento 1: ambas vías fallan. Intento 2: ambas fallan. Intento 3: acierta.
        io.set_brightness_failures.set(2);
        io.set_vcp_failures.set(2);
        let mut sleeps = 0;
        let r = write_with_retry(&io, 64, &fast_policy(), |_| sleeps += 1);
        assert_eq!(r, Ok(()));
        assert_eq!(io.written.get(), Some(64));
        assert_eq!(sleeps, 2);
    }

    #[test]
    fn rf_04_falla_tres_veces_y_se_rinde() {
        let io = FakeIo::new();
        io.set_brightness_failures.set(3);
        io.set_vcp_failures.set(3);
        let mut sleeps = 0;
        let r = write_with_retry(&io, 64, &fast_policy(), |_| sleeps += 1);
        assert_eq!(r, Err(RetryError::Exhausted));
        assert_eq!(io.written.get(), None);
        assert_eq!(sleeps, 2);
    }

    #[test]
    fn exito_al_primer_intento_no_espera() {
        let io = FakeIo::new();
        let mut sleeps = 0;
        let r = write_with_retry(&io, 10, &fast_policy(), |_| sleeps += 1);
        assert_eq!(r, Ok(()));
        assert_eq!(sleeps, 0);
        assert_eq!(io.calls.get(), 1);
    }

    #[test]
    fn la_politica_por_defecto_es_3_intentos_50ms_500ms() {
        let p = RetryPolicy::default();
        assert_eq!(p.attempts, 3);
        assert_eq!(p.delay, Duration::from_millis(50));
        assert_eq!(p.budget, Duration::from_millis(500));
    }

    #[test]
    fn el_timeout_por_monitor_corta_los_reintentos() {
        let policy = RetryPolicy {
            attempts: 10,
            delay: Duration::from_millis(20),
            budget: Duration::from_millis(50),
        };
        let mut attempts = 0;
        let r: Result<(), _> = retry(
            &policy,
            || {
                attempts += 1;
                None
            },
            std::thread::sleep,
        );
        assert_eq!(r, Err(RetryError::Timeout));
        assert!(attempts < 10, "debió rendirse por tiempo, no por intentos");
    }

    #[test]
    fn cero_intentos_no_llama_a_la_operacion() {
        let policy = RetryPolicy {
            attempts: 0,
            ..RetryPolicy::default()
        };
        let mut called = false;
        let r: Result<(), _> = retry(
            &policy,
            || {
                called = true;
                Some(())
            },
            |_| {},
        );
        assert_eq!(r, Err(RetryError::Exhausted));
        assert!(!called);
    }

    #[test]
    fn estado_de_ejecucion_se_restituye() {
        // Sin estado previo continuo: se limpia con ES_CONTINUOUS solo.
        assert_eq!(execution_state_to_restore(0), ES_CONTINUOUS_BITS);
        assert_eq!(execution_state_to_restore(1), ES_CONTINUOUS_BITS);
        // Con estado previo continuo: se vuelve a él.
        let prev = ES_CONTINUOUS_BITS | 0x2;
        assert_eq!(execution_state_to_restore(prev), prev);
    }
}
