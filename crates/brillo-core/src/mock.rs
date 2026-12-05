//! Backend simulado para todas las pruebas que no son de hardware.
//!
//! [`MockBackend`] cumple [`BrightnessBackend`] y permite configurar:
//! monitores (con o sin DDC/CI), una cola de fallos programados, latencia
//! artificial y un reloj ([`Clock`]) para la marca de tiempo de cada `set`.
//!
//! Los clones comparten el mismo estado: la prueba se queda con un clon y
//! entrega el otro al hilo trabajador.

use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use chrono::{DateTime, Local};

use crate::backend::{BackendError, BrightnessBackend};
use crate::clock::{Clock, SystemClock};
use crate::model::{MonitorId, MonitorInfo};

/// Operación del backend a la que apunta un fallo programado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MockOp {
    /// [`BrightnessBackend::list`].
    List,
    /// [`BrightnessBackend::get`].
    Get,
    /// [`BrightnessBackend::set`].
    Set,
    /// Cualquier operación.
    Any,
}

/// Fallo programado: la próxima llamada que coincida devuelve `error`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledFailure {
    /// Operación a la que aplica.
    pub op: MockOp,
    /// Monitor al que aplica (`None` = cualquiera; se ignora en `list`).
    pub id: Option<MonitorId>,
    /// Error a devolver.
    pub error: BackendError,
}

/// Registro de una llamada a [`BrightnessBackend::set`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetRecord {
    /// Marca de tiempo según el reloj del mock.
    pub at: DateTime<Local>,
    /// Monitor destino.
    pub id: MonitorId,
    /// Porcentaje pedido.
    pub pct: u8,
    /// Resultado de la llamada (`Ok` si el valor quedó aplicado).
    pub result: Result<(), BackendError>,
}

struct Inner {
    monitors: Vec<MonitorInfo>,
    failures: Vec<ScheduledFailure>,
    sets: Vec<SetRecord>,
    latency: Duration,
    clock: Arc<dyn Clock + Send + Sync>,
}

/// Backend de brillo simulado y configurable.
#[derive(Clone)]
pub struct MockBackend {
    inner: Arc<Mutex<Inner>>,
}

impl std::fmt::Debug for MockBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.lock();
        f.debug_struct("MockBackend")
            .field("monitors", &inner.monitors)
            .field("failures", &inner.failures)
            .field("sets", &inner.sets.len())
            .field("latency", &inner.latency)
            .finish()
    }
}

impl MockBackend {
    /// Crea un mock con los monitores dados, sin fallos, sin latencia y con
    /// el reloj del sistema. Los monitores con DDC y sin brillo leído parten
    /// en 50 %.
    pub fn new(monitors: Vec<MonitorInfo>) -> Self {
        let monitors = monitors
            .into_iter()
            .map(|mut m| {
                m.brightness = if m.ddc {
                    Some(m.brightness.unwrap_or(50).min(100))
                } else {
                    None
                };
                m
            })
            .collect();
        MockBackend {
            inner: Arc::new(Mutex::new(Inner {
                monitors,
                failures: Vec::new(),
                sets: Vec::new(),
                latency: Duration::ZERO,
                clock: Arc::new(SystemClock),
            })),
        }
    }

    /// Mock con los dos monitores del ejemplo de la spec:
    /// `SAM-7123-DP1` (alias `principal`, 70 %) y `GSM-5B7F-HDMI1`
    /// (alias `secundario`, 60 %), ambos con DDC/CI.
    pub fn two_monitors() -> Self {
        Self::new(vec![
            monitor(1, "SAM-7123-DP1", Some("principal"), "Samsung", true, 70),
            monitor(2, "GSM-5B7F-HDMI1", Some("secundario"), "LG", true, 60),
        ])
    }

    /// Usa `clock` para la marca de tiempo de cada `set` (por ejemplo, un `FakeClock`).
    #[must_use]
    pub fn with_clock(self, clock: Arc<dyn Clock + Send + Sync>) -> Self {
        self.lock().clock = clock;
        self
    }

    /// Agrega una latencia artificial a cada llamada.
    #[must_use]
    pub fn with_latency(self, latency: Duration) -> Self {
        self.lock().latency = latency;
        self
    }

    /// Programa un fallo para la próxima llamada que coincida con `op` e `id`.
    pub fn fail_next(&self, op: MockOp, id: Option<MonitorId>, error: BackendError) {
        self.fail_times(op, id, error, 1);
    }

    /// Programa `times` fallos consecutivos para las llamadas que coincidan.
    pub fn fail_times(&self, op: MockOp, id: Option<MonitorId>, error: BackendError, times: usize) {
        let mut inner = self.lock();
        for _ in 0..times {
            inner.failures.push(ScheduledFailure {
                op,
                id: id.clone(),
                error: error.clone(),
            });
        }
    }

    /// Fallos programados que aún no se consumen.
    pub fn pending_failures(&self) -> Vec<ScheduledFailure> {
        self.lock().failures.clone()
    }

    /// Registro de todas las llamadas a `set`, en orden.
    pub fn sets(&self) -> Vec<SetRecord> {
        self.lock().sets.clone()
    }

    /// Borra el registro de llamadas a `set`.
    pub fn clear_sets(&self) {
        self.lock().sets.clear();
    }

    /// Brillo simulado actual de un monitor (`None` si no existe o no tiene DDC).
    pub fn brightness_of(&self, id: &MonitorId) -> Option<u8> {
        self.lock()
            .monitors
            .iter()
            .find(|m| &m.id == id)
            .and_then(|m| m.brightness)
    }

    /// Activa o desactiva DDC/CI en un monitor simulado (RF-05).
    /// Devuelve `false` si el monitor no existe.
    pub fn set_ddc(&self, id: &MonitorId, ddc: bool) -> bool {
        let mut inner = self.lock();
        match inner.monitors.iter_mut().find(|m| &m.id == id) {
            Some(m) => {
                m.ddc = ddc;
                m.brightness = if ddc {
                    Some(m.brightness.unwrap_or(50))
                } else {
                    None
                };
                true
            }
            None => false,
        }
    }

    /// Reemplaza la lista de monitores (simula conectar/desconectar).
    pub fn set_monitors(&self, monitors: Vec<MonitorInfo>) {
        self.lock().monitors = monitors;
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Aplica la latencia (sin tener el candado tomado) y luego consume el
    /// primer fallo programado que coincida.
    fn begin(&self, op: MockOp, id: Option<&MonitorId>) -> Result<(), BackendError> {
        let latency = self.lock().latency;
        if !latency.is_zero() {
            thread::sleep(latency);
        }
        let mut inner = self.lock();
        let pos = inner.failures.iter().position(|f| {
            (f.op == op || f.op == MockOp::Any)
                && match (&f.id, id) {
                    (None, _) => true,
                    (Some(_), None) => false,
                    (Some(want), Some(got)) => want == got,
                }
        });
        match pos {
            Some(i) => Err(inner.failures.remove(i).error),
            None => Ok(()),
        }
    }
}

/// Atajo para construir un [`MonitorInfo`] en pruebas.
pub fn monitor(
    index: u8,
    id: &str,
    alias: Option<&str>,
    name: &str,
    ddc: bool,
    brightness: u8,
) -> MonitorInfo {
    MonitorInfo {
        index,
        id: MonitorId(id.to_string()),
        alias: alias.map(str::to_string),
        name: name.to_string(),
        ddc,
        brightness: ddc.then_some(brightness.min(100)),
    }
}

fn find_ddc<'a>(
    monitors: &'a mut [MonitorInfo],
    id: &MonitorId,
) -> Result<&'a mut MonitorInfo, BackendError> {
    let m = monitors
        .iter_mut()
        .find(|m| &m.id == id)
        .ok_or_else(|| BackendError::NotFound(id.clone()))?;
    if m.ddc {
        Ok(m)
    } else {
        Err(BackendError::NoDdc(id.clone()))
    }
}

impl BrightnessBackend for MockBackend {
    fn list(&mut self) -> Result<Vec<MonitorInfo>, BackendError> {
        self.begin(MockOp::List, None)?;
        Ok(self.lock().monitors.clone())
    }

    fn get(&mut self, id: &MonitorId) -> Result<u8, BackendError> {
        self.begin(MockOp::Get, Some(id))?;
        let mut inner = self.lock();
        let m = find_ddc(&mut inner.monitors, id)?;
        Ok(m.brightness.unwrap_or(0))
    }

    fn set(&mut self, id: &MonitorId, pct: u8) -> Result<(), BackendError> {
        let result = self.begin(MockOp::Set, Some(id)).and_then(|()| {
            if pct > 100 {
                return Err(BackendError::Io(format!(
                    "porcentaje fuera de rango: {pct}"
                )));
            }
            let mut inner = self.lock();
            let m = find_ddc(&mut inner.monitors, id)?;
            m.brightness = Some(pct);
            Ok(())
        });
        let mut inner = self.lock();
        let at = inner.clock.now();
        inner.sets.push(SetRecord {
            at,
            id: id.clone(),
            pct,
            result: result.clone(),
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::FakeClock;
    use chrono::TimeZone;

    fn id(s: &str) -> MonitorId {
        MonitorId(s.to_string())
    }

    #[test]
    fn lista_lee_y_fija() {
        let mut b = MockBackend::two_monitors();
        let lista = b.list().unwrap();
        assert_eq!(lista.len(), 2);
        assert_eq!(lista[0].alias.as_deref(), Some("principal"));
        assert_eq!(b.get(&id("SAM-7123-DP1")).unwrap(), 70);
        b.set(&id("SAM-7123-DP1"), 40).unwrap();
        assert_eq!(b.get(&id("SAM-7123-DP1")).unwrap(), 40);
        assert_eq!(b.brightness_of(&id("GSM-5B7F-HDMI1")), Some(60));
    }

    #[test]
    fn monitor_inexistente_y_sin_ddc() {
        let mut b = MockBackend::new(vec![monitor(1, "DEL-0001-DP1", None, "Dell", false, 0)]);
        assert_eq!(b.get(&id("XXX")), Err(BackendError::NotFound(id("XXX"))));
        assert_eq!(
            b.set(&id("DEL-0001-DP1"), 10),
            Err(BackendError::NoDdc(id("DEL-0001-DP1")))
        );
        assert!(b.set_ddc(&id("DEL-0001-DP1"), true));
        b.set(&id("DEL-0001-DP1"), 10).unwrap();
        assert_eq!(b.brightness_of(&id("DEL-0001-DP1")), Some(10));
    }

    #[test]
    fn fallos_programados_se_consumen_en_orden() {
        let mut b = MockBackend::two_monitors();
        let sam = id("SAM-7123-DP1");
        b.fail_times(
            MockOp::Set,
            Some(sam.clone()),
            BackendError::Io("ddc".into()),
            2,
        );
        // El otro monitor no se ve afectado por fallos dirigidos a SAM.
        b.set(&id("GSM-5B7F-HDMI1"), 30).unwrap();
        assert!(b.set(&sam, 55).is_err());
        assert!(b.set(&sam, 55).is_err());
        b.set(&sam, 55).unwrap();
        assert_eq!(b.brightness_of(&sam), Some(55));
        assert!(b.pending_failures().is_empty());

        b.fail_next(MockOp::List, None, BackendError::Io("enum".into()));
        assert_eq!(b.list(), Err(BackendError::Io("enum".into())));
        assert!(b.list().is_ok());

        b.fail_next(MockOp::Any, None, BackendError::Io("cualquiera".into()));
        assert!(b.get(&sam).is_err());
        assert!(b.get(&sam).is_ok());
    }

    #[test]
    fn registro_de_sets_con_marca_de_tiempo() {
        let t0 = Local
            .with_ymd_and_hms(2026, 12, 5, 22, 30, 0)
            .single()
            .unwrap();
        let reloj = FakeClock::new(t0);
        let mut b = MockBackend::two_monitors().with_clock(Arc::new(reloj.clone()));
        let sam = id("SAM-7123-DP1");
        b.fail_next(MockOp::Set, None, BackendError::Io("x".into()));

        assert!(b.set(&sam, 25).is_err());
        reloj.advance(chrono::Duration::milliseconds(50));
        b.set(&sam, 25).unwrap();

        let sets = b.sets();
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[0].at, t0);
        assert!(sets[0].result.is_err());
        assert_eq!(sets[1].at, t0 + chrono::Duration::milliseconds(50));
        assert_eq!(sets[1].pct, 25);
        assert!(sets[1].result.is_ok());
        b.clear_sets();
        assert!(b.sets().is_empty());
    }

    #[test]
    fn clones_comparten_estado_entre_hilos() {
        let b = MockBackend::two_monitors();
        let mut en_hilo = b.clone();
        std::thread::spawn(move || en_hilo.set(&MonitorId("GSM-5B7F-HDMI1".into()), 5))
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(b.sets().len(), 1);
        assert_eq!(b.brightness_of(&id("GSM-5B7F-HDMI1")), Some(5));
    }

    #[test]
    fn latencia_artificial() {
        let mut b = MockBackend::two_monitors().with_latency(Duration::from_millis(20));
        let t = std::time::Instant::now();
        b.get(&id("SAM-7123-DP1")).unwrap();
        assert!(t.elapsed() >= Duration::from_millis(20));
    }

    #[test]
    fn porcentaje_fuera_de_rango() {
        let mut b = MockBackend::two_monitors();
        assert!(matches!(
            b.set(&id("SAM-7123-DP1"), 101),
            Err(BackendError::Io(_))
        ));
    }
}
