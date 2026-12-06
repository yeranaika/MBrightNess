//! Trabajador DDC (T10): dueño único del [`BrightnessBackend`] (RF-07).
//!
//! Recibe los [`Command`] del motor y de la UI por un canal, agrupa los
//! `Set` por monitor (solo el último valor pendiente, como máximo una
//! escritura cada [`BATCH_WINDOW`] y nunca menos de [`MIN_WRITE_GAP`] entre
//! dos escrituras al mismo monitor) y sigue con los demás monitores aunque uno
//! falle (RNF-09). Cada escritura y cada error se registran con el log
//! (RF-22).
//!
//! La lógica de agrupación ([`Coalescer`]) no depende del reloj real: recibe
//! el `Instant` como parámetro y se prueba con tiempo simulado. [`run_worker`]
//! es el bucle del hilo.

use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::backend::BrightnessBackend;
use crate::engine::{Command, MonitorSource};
use crate::log::{Level, Logger};
use crate::model::{MonitorId, MonitorInfo, RunSpec};

/// Ventana de agrupación: al monitor se le manda como mucho una escritura cada
/// 100 ms, con el último valor pedido (RF-07).
pub const BATCH_WINDOW: Duration = Duration::from_millis(100);

/// Separación mínima entre dos escrituras al mismo monitor (SPEC, hilo trabajador).
pub const MIN_WRITE_GAP: Duration = Duration::from_millis(50);

/// Destino de las líneas de log del trabajador.
pub type LogSink = Arc<dyn Fn(Level, &str) + Send + Sync>;

/// Crea un [`LogSink`] que escribe en un [`Logger`] (los errores de E/S del log se ignoran).
pub fn logger_sink(logger: Arc<Logger>) -> LogSink {
    Arc::new(move |level, msg| {
        let _ = logger.log(level, msg);
    })
}

/// [`LogSink`] que descarta todo (cuando no hay carpeta de logs).
pub fn null_sink() -> LogSink {
    Arc::new(|_, _| {})
}

// ------------------------------------------------------------------ estado

#[derive(Default)]
struct Inner {
    monitors: Vec<MonitorInfo>,
    aliases: BTreeMap<String, MonitorId>,
}

/// Monitores conocidos con su brillo, compartidos entre el trabajador (que los
/// actualiza), el motor y la UI (que los leen). Los alias de la config se
/// aplican al leer.
#[derive(Clone, Default)]
pub struct MonitorState {
    inner: Arc<Mutex<Inner>>,
}

impl MonitorState {
    /// Estado vacío.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Copia de los monitores conocidos, con su alias si la config define uno.
    pub fn snapshot(&self) -> Vec<MonitorInfo> {
        let g = self.lock();
        g.monitors
            .iter()
            .cloned()
            .map(|mut m| {
                if m.alias.is_none() {
                    m.alias = g
                        .aliases
                        .iter()
                        .find(|(_, id)| **id == m.id)
                        .map(|(a, _)| a.clone());
                }
                m
            })
            .collect()
    }

    /// Reemplaza la lista de monitores (tras enumerar).
    pub fn replace(&self, monitors: Vec<MonitorInfo>) {
        self.lock().monitors = monitors;
    }

    /// Reemplaza los alias (tras recargar la config).
    pub fn set_aliases(&self, aliases: BTreeMap<String, MonitorId>) {
        self.lock().aliases = aliases;
    }

    /// Anota el último brillo escrito a un monitor.
    pub fn set_brightness(&self, id: &MonitorId, pct: u8) {
        if let Some(m) = self.lock().monitors.iter_mut().find(|m| &m.id == id) {
            m.brightness = Some(pct);
        }
    }
}

impl MonitorSource for MonitorState {
    fn monitors(&mut self) -> Vec<MonitorInfo> {
        self.snapshot()
    }
}

// ------------------------------------------------------------- agrupación

/// Agrupa los `Set` pendientes por monitor (RF-07). Sin reloj propio.
#[derive(Default)]
pub struct Coalescer {
    /// Último valor pedido y cuándo se pidió el primero de la tanda.
    pending: Vec<(MonitorId, u8, Instant)>,
    last_write: HashMap<MonitorId, Instant>,
}

impl Coalescer {
    /// Coalescer vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Anota un `Set`: pisa el valor pendiente del monitor sin mover su plazo.
    pub fn push(&mut self, now: Instant, id: MonitorId, pct: u8) {
        match self.pending.iter_mut().find(|(i, _, _)| *i == id) {
            Some(slot) => slot.1 = pct,
            None => self.pending.push((id, pct, now)),
        }
    }

    /// `true` si no hay nada pendiente.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    fn ready_at(&self, id: &MonitorId, first: Instant) -> Instant {
        let by_window = first + BATCH_WINDOW;
        match self.last_write.get(id) {
            Some(last) => by_window.max(*last + MIN_WRITE_GAP),
            None => by_window,
        }
    }

    /// Escrituras que ya toca hacer; las marca como escritas en `now`.
    pub fn due(&mut self, now: Instant) -> Vec<(MonitorId, u8)> {
        let mut out = Vec::new();
        let mut keep = Vec::new();
        for (id, pct, first) in std::mem::take(&mut self.pending) {
            if self.ready_at(&id, first) <= now {
                self.last_write.insert(id.clone(), now);
                out.push((id, pct));
            } else {
                keep.push((id, pct, first));
            }
        }
        self.pending = keep;
        out
    }

    /// Todo lo pendiente, sin esperar (al cerrar el canal).
    pub fn drain(&mut self, now: Instant) -> Vec<(MonitorId, u8)> {
        std::mem::take(&mut self.pending)
            .into_iter()
            .map(|(id, pct, _)| {
                self.last_write.insert(id.clone(), now);
                (id, pct)
            })
            .collect()
    }

    /// Cuánto falta para la próxima escritura pendiente (`None` si no hay).
    pub fn next_deadline(&self, now: Instant) -> Option<Duration> {
        self.pending
            .iter()
            .map(|(id, _, first)| self.ready_at(id, *first).saturating_duration_since(now))
            .min()
    }
}

// ------------------------------------------------------------------ bucle

/// Ganchos que el cableado le da al trabajador.
pub struct WorkerHooks {
    /// Dónde escribir el log (RF-22).
    pub log: LogSink,
    /// Qué hacer con `Command::Run` (lanza el programa sin bloquear el trabajador).
    pub run: Box<dyn FnMut(RunSpec) + Send>,
    /// Se llama tras cada enumeración de monitores (para refrescar la UI).
    pub on_refresh: Box<dyn FnMut() + Send>,
    /// Se llama una vez, tras la primera enumeración (para mandar `Event::Startup`).
    pub on_ready: Option<Box<dyn FnOnce() + Send>>,
}

impl WorkerHooks {
    /// Ganchos mínimos: solo log; ignora `Run` y no avisa de nada.
    pub fn new(log: LogSink) -> Self {
        WorkerHooks {
            log,
            run: Box::new(|_| {}),
            on_refresh: Box::new(|| {}),
            on_ready: None,
        }
    }
}

fn refresh<B: BrightnessBackend + ?Sized>(
    backend: &mut B,
    state: &MonitorState,
    hooks: &mut WorkerHooks,
) {
    match backend.list() {
        Ok(list) => {
            (hooks.log)(
                Level::Info,
                &format!("monitores detectados: {}", list.len()),
            );
            state.replace(list);
        }
        Err(e) => (hooks.log)(Level::Error, &format!("DDC: no se pudo enumerar: {e}")),
    }
    (hooks.on_refresh)();
}

fn write<B: BrightnessBackend + ?Sized>(
    backend: &mut B,
    state: &MonitorState,
    hooks: &WorkerHooks,
    id: &MonitorId,
    pct: u8,
) {
    match backend.set(id, pct) {
        Ok(()) => {
            state.set_brightness(id, pct);
            (hooks.log)(Level::Info, &format!("brillo aplicado: {} = {pct}%", id.0));
        }
        Err(e) => (hooks.log)(
            Level::Error,
            &format!("DDC: no se pudo fijar {} a {pct}%: {e}", id.0),
        ),
    }
}

/// Bucle del hilo trabajador: termina cuando se cierra el canal de comandos
/// (después de escribir lo que quedara pendiente).
pub fn run_worker<B: BrightnessBackend + ?Sized>(
    rx: &Receiver<Command>,
    backend: &mut B,
    state: &MonitorState,
    hooks: &mut WorkerHooks,
) {
    refresh(backend, state, hooks);
    if let Some(ready) = hooks.on_ready.take() {
        ready();
    }
    let mut co = Coalescer::new();
    loop {
        let received = match co.next_deadline(Instant::now()) {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(wait) => rx.recv_timeout(wait),
        };
        match received {
            Ok(Command::Set { id, pct }) => co.push(Instant::now(), id, pct),
            Ok(Command::Refresh) => refresh(backend, state, hooks),
            Ok(Command::Run(spec)) => {
                (hooks.log)(Level::Info, &format!("ejecutar: {}", spec.command));
                (hooks.run)(spec);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                for (id, pct) in co.drain(Instant::now()) {
                    write(backend, state, hooks, &id, pct);
                }
                return;
            }
        }
        for (id, pct) in co.due(Instant::now()) {
            write(backend, state, hooks, &id, pct);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> MonitorId {
        MonitorId(s.to_owned())
    }

    #[test]
    fn agrupa_y_deja_el_ultimo_valor() {
        let t0 = Instant::now();
        let mut co = Coalescer::new();
        co.push(t0, id("A"), 10);
        co.push(t0 + Duration::from_millis(10), id("A"), 20);
        co.push(t0 + Duration::from_millis(20), id("A"), 30);
        assert!(co.due(t0 + Duration::from_millis(99)).is_empty());
        assert_eq!(co.due(t0 + Duration::from_millis(100)), vec![(id("A"), 30)]);
        assert!(co.is_empty());
    }

    #[test]
    fn next_deadline_es_el_resto_de_la_ventana() {
        let t0 = Instant::now();
        let mut co = Coalescer::new();
        assert_eq!(co.next_deadline(t0), None);
        co.push(t0, id("A"), 1);
        assert_eq!(
            co.next_deadline(t0 + Duration::from_millis(40)),
            Some(Duration::from_millis(60))
        );
    }

    #[test]
    fn monitores_distintos_no_se_pisan() {
        let t0 = Instant::now();
        let mut co = Coalescer::new();
        co.push(t0, id("A"), 1);
        co.push(t0, id("B"), 2);
        let mut due = co.due(t0 + BATCH_WINDOW);
        due.sort_by(|a, b| a.0 .0.cmp(&b.0 .0));
        assert_eq!(due, vec![(id("A"), 1), (id("B"), 2)]);
    }

    #[test]
    fn drain_entrega_todo_sin_esperar() {
        let t0 = Instant::now();
        let mut co = Coalescer::new();
        co.push(t0, id("A"), 7);
        assert_eq!(co.drain(t0), vec![(id("A"), 7)]);
        assert!(co.is_empty());
    }

    #[test]
    fn estado_aplica_alias_al_leer() {
        let st = MonitorState::new();
        st.replace(vec![crate::mock::monitor(1, "SAM-1", None, "Uno", true, 5)]);
        let mut aliases = BTreeMap::new();
        aliases.insert("principal".to_owned(), id("SAM-1"));
        st.set_aliases(aliases);
        st.set_brightness(&id("SAM-1"), 42);
        let snap = st.snapshot();
        assert_eq!(snap[0].alias.as_deref(), Some("principal"));
        assert_eq!(snap[0].brightness, Some(42));
    }
}
