//! Motor de reglas: contrato de eventos y órdenes (T0) más el bucle `run`,
//! los fades y el override manual (T3).
//!
//! El motor recibe [`Event`]s, decide qué reglas aplican según la prioridad
//! de la semántica 4 (app en primer plano → override manual → regla de evento
//! → regla de estado), resuelve los valores relativos sobre el brillo real
//! (semántica 7) y manda [`Command`]s al trabajador DDC. Los cambios graduales
//! (`fade_ms`) se convierten en pasos de [`crate::fade::Fade`]; un fade nuevo
//! sobre el mismo monitor cancela el anterior (RF-12).
//!
//! La lógica vive en [`Engine`], que no crea hilos: las pruebas la manejan con
//! un `FakeClock`. [`run`] y [`run_with`] son el bucle del hilo motor: duermen
//! con `recv_timeout` hasta el próximo instante que importa (siguiente regla
//! de estado, fin de un override o paso de un fade) y, sin nada pendiente, se
//! bloquean en `recv` (RNF-04).

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, Local};

use crate::backend::BrightnessBackend;
use crate::clock::Clock;
use crate::config::{Config, ConfigError, ManualOverride};
use crate::fade::Fade;
use crate::ipc::{
    IpcRequest, IpcResponse, CODE_CONFIG_ERROR, CODE_MONITOR_NOT_FOUND, CODE_OK, CODE_USAGE,
};
use crate::mock::MockBackend;
use crate::model::{Action, Level, MonitorId, MonitorInfo, Rule, RunSpec, Target, Trigger};
use crate::scheduler;

/// Evento que recibe el hilo motor desde la UI, el sistema o la pipe.
#[derive(Clone, Debug)]
pub enum Event {
    /// Despertar por tiempo (próximo disparador horario o paso de fade).
    Tick,
    /// La app acaba de iniciar.
    Startup,
    /// Se desbloqueó la sesión.
    Unlock,
    /// El equipo volvió de suspensión.
    Resume,
    /// Cambió la configuración de monitores.
    DisplayChange,
    /// Cambió la app en primer plano.
    Foreground {
        /// Nombre del ejecutable en primer plano, por ejemplo `"eldenring.exe"`.
        exe: String,
    },
    /// Se pulsó un atajo global registrado.
    Hotkey {
        /// ID con que se registró el atajo (`RegisterHotKey`).
        id: u32,
    },
    /// Cambio manual del usuario (slider o atajo); activa el override (RF-14).
    Manual {
        /// Acciones a aplicar.
        actions: Vec<Action>,
    },
    /// `config.toml` cambió y fue recargado.
    ConfigChanged,
    /// Pausar la automatización.
    PauseAuto,
    /// Reanudar la automatización.
    ResumeAuto,
    /// Petición de la named pipe o la CLI; la respuesta se envía por el `Sender`.
    Ipc(IpcRequest, Sender<IpcResponse>),
    /// Terminar el hilo motor.
    Quit,
}

/// Orden que el motor envía al hilo trabajador DDC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Fijar el brillo de un monitor (porcentaje ya resuelto y acotado a 0..=100).
    Set {
        /// Monitor destino.
        id: MonitorId,
        /// Porcentaje 0..=100.
        pct: u8,
    },
    /// Volver a enumerar monitores y leer su brillo.
    Refresh,
    /// Ejecutar un programa o script (RF-16).
    Run(RunSpec),
}

/// ID de atajo que sube el brillo `paso` % en todos los monitores.
pub const HOTKEY_UP: u32 = 1;
/// ID de atajo que baja el brillo `paso` % en todos los monitores.
pub const HOTKEY_DOWN: u32 = 2;
/// Base de los IDs de atajo de las reglas con `Trigger::Hotkey`: el ID de la
/// regla número `i` (posición en `Config::reglas`) es `HOTKEY_RULE_BASE + i`.
pub const HOTKEY_RULE_BASE: u32 = 100;

/// Espera máxima de una sola llamada a `recv_timeout`; el bucle simplemente
/// vuelve a calcular el plazo (protege contra cambios de reloj).
const MAX_WAIT: StdDuration = StdDuration::from_secs(6 * 3600);

/// Origen de la lista de monitores con su brillo actual.
///
/// Lo implementa la integración (T10) con el estado que mantiene el
/// trabajador DDC; las pruebas usan [`MockBackend`] o un cierre.
pub trait MonitorSource: Send {
    /// Monitores conocidos ahora mismo (con `brightness` si se pudo leer).
    fn monitors(&mut self) -> Vec<MonitorInfo>;
}

impl<F: FnMut() -> Vec<MonitorInfo> + Send> MonitorSource for F {
    fn monitors(&mut self) -> Vec<MonitorInfo> {
        self()
    }
}

impl MonitorSource for MockBackend {
    fn monitors(&mut self) -> Vec<MonitorInfo> {
        self.list().unwrap_or_default()
    }
}

/// Función que vuelve a leer y validar `config.toml` (RF-13).
pub type ConfigLoader = Box<dyn FnMut() -> Result<Config, Vec<ConfigError>> + Send>;

/// Dependencias externas del motor además del reloj y los canales.
pub struct Env {
    /// Dónde leer los monitores y su brillo.
    pub monitors: Box<dyn MonitorSource>,
    /// Cómo recargar la config en `Event::ConfigChanged` y `IpcRequest::Reload`.
    pub config_loader: Option<ConfigLoader>,
}

impl Env {
    /// Entorno con la fuente de monitores dada y sin recarga de config.
    pub fn new(monitors: impl MonitorSource + 'static) -> Self {
        Env {
            monitors: Box::new(monitors),
            config_loader: None,
        }
    }

    /// Agrega la función que recarga la config.
    #[must_use]
    pub fn with_loader(
        mut self,
        loader: impl FnMut() -> Result<Config, Vec<ConfigError>> + Send + 'static,
    ) -> Self {
        self.config_loader = Some(Box::new(loader));
        self
    }
}

impl Default for Env {
    /// Sin monitores conocidos: solo las acciones sobre un alias o ID
    /// explícito con valor absoluto llegan al trabajador.
    fn default() -> Self {
        Env::new(Vec::new)
    }
}

/// Capa de la que viene un valor de brillo (de menor a mayor prioridad:
/// `Base` < override manual < `App`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layer {
    /// Regla de estado o de evento (la de evento pisa a la de estado al llegar).
    Base,
    /// Override manual.
    Manual,
    /// Regla de app en primer plano.
    App,
}

/// Acción ya resuelta a un monitor concreto y un porcentaje final.
struct Resolved {
    id: MonitorId,
    pct: u8,
    fade_ms: u32,
}

/// Override manual activo (RF-14).
struct Override {
    /// Cuándo termina; `None` = hasta que cambie la config o se aplique `apply`.
    until: Option<DateTime<Local>>,
}

/// Lógica del motor, sin hilos. Ver el [módulo](self).
pub struct Engine<C: Clock> {
    clock: C,
    tx: Sender<Command>,
    monitors: Box<dyn MonitorSource>,
    loader: Option<ConfigLoader>,
    config: Config,
    paused: bool,
    alive: bool,
    /// Valores de reglas de estado y de evento.
    base: HashMap<MonitorId, u8>,
    /// Valores del override manual (vacío si no hay override).
    manual: HashMap<MonitorId, u8>,
    /// Valores de la regla de app en primer plano.
    app: HashMap<MonitorId, u8>,
    /// Fade de la regla de app, para volver con la misma suavidad.
    app_fade: HashMap<MonitorId, u32>,
    /// Nombre de la regla de app activa.
    app_rule: Option<String>,
    /// Último ejecutable en primer plano que informó el sistema.
    fg_exe: Option<String>,
    override_: Option<Override>,
    /// Último valor enviado a cada monitor (base de los relativos y de los fades).
    current: HashMap<MonitorId, u8>,
    fades: HashMap<MonitorId, Fade>,
    next_state: Option<DateTime<Local>>,
}

impl<C: Clock> Engine<C> {
    /// Crea el motor. No aplica nada hasta recibir `Event::Startup`.
    pub fn new(clock: C, tx: Sender<Command>, config: Config, env: Env) -> Self {
        let now = clock.now();
        let next_state = scheduler::proximo(&config.reglas, now);
        Engine {
            clock,
            tx,
            monitors: env.monitors,
            loader: env.config_loader,
            config,
            paused: false,
            alive: true,
            base: HashMap::new(),
            manual: HashMap::new(),
            app: HashMap::new(),
            app_fade: HashMap::new(),
            app_rule: None,
            fg_exe: None,
            override_: None,
            current: HashMap::new(),
            fades: HashMap::new(),
            next_state,
        }
    }

    /// `false` cuando el receptor de comandos ya no existe.
    pub fn alive(&self) -> bool {
        self.alive
    }

    /// `true` si la automatización está pausada.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// `true` si hay un override manual activo.
    pub fn override_active(&self) -> bool {
        self.override_.is_some()
    }

    /// Próximo instante en que el motor debe despertar: la siguiente regla de
    /// estado, el fin de un override o el siguiente paso de un fade. `None`
    /// si no hay nada pendiente.
    pub fn next_wake(&self) -> Option<DateTime<Local>> {
        self.next_state
            .into_iter()
            .chain(self.override_.as_ref().and_then(|o| o.until))
            .chain(self.fades.values().filter_map(Fade::next_wake))
            .min()
    }

    /// Procesa un evento. Devuelve `false` cuando el motor debe terminar.
    pub fn handle(&mut self, event: Event) -> bool {
        self.tick();
        match event {
            Event::Tick => {}
            Event::Startup => {
                self.reevaluate();
                self.fire_event(&Trigger::Startup);
            }
            Event::Unlock => self.fire_event(&Trigger::Unlock),
            Event::Resume => {
                self.refresh_monitors();
                self.reevaluate();
                self.fire_event(&Trigger::Resume);
            }
            Event::DisplayChange => {
                self.refresh_monitors();
                self.reevaluate();
                self.fire_event(&Trigger::DisplayChange);
            }
            Event::Foreground { exe } => {
                self.fg_exe = Some(exe);
                self.sync_app();
            }
            Event::Hotkey { id } => self.hotkey(id),
            Event::Manual { actions } => {
                self.apply_manual(&actions);
            }
            Event::ConfigChanged => {
                let _ = self.reload_config();
            }
            Event::PauseAuto => self.pause(),
            Event::ResumeAuto => self.resume(),
            Event::Ipc(request, reply) => {
                let response = self.ipc(request);
                // Si el cliente ya no espera la respuesta no hay nada que hacer.
                let _ = reply.send(response);
            }
            Event::Quit => return false,
        }
        self.alive
    }

    /// Atiende todo lo que venció hasta `clock.now()`: fin de override, reglas
    /// de estado y pasos de fade.
    pub fn tick(&mut self) {
        let now = self.clock.now();
        let expired = self
            .override_
            .as_ref()
            .and_then(|o| o.until)
            .is_some_and(|until| now >= until);
        let due = self.next_state.is_some_and(|t| now >= t);
        if due {
            self.next_state = scheduler::proximo(&self.config.reglas, now);
        }
        if expired || due {
            let released = if expired {
                self.clear_override()
            } else {
                Vec::new()
            };
            if !self.paused {
                let handled = self.apply_state(due);
                self.restore(released.into_iter().filter(|id| !handled.contains(id)), 0);
            }
        }
        self.step_fades(now);
    }

    /// Reemplaza la configuración (RF-13) y reevalúa el estado vigente.
    pub fn set_config(&mut self, config: Config) {
        self.config = config;
        self.next_state = scheduler::proximo(&self.config.reglas, self.clock.now());
        if !self.paused {
            self.apply_state(false);
        }
        self.sync_app();
    }

    // ---------------------------------------------------------------- eventos

    fn reevaluate(&mut self) {
        if !self.paused {
            self.apply_state(false);
        }
    }

    fn refresh_monitors(&mut self) {
        self.current.clear();
        self.send(Command::Refresh);
    }

    fn pause(&mut self) {
        self.paused = true;
        self.sync_app();
    }

    fn resume(&mut self) {
        self.paused = false;
        self.apply_state(false);
        self.sync_app();
    }

    fn hotkey(&mut self, id: u32) {
        let paso = i8::try_from(self.config.general.paso.min(100)).unwrap_or(10);
        let rel = |d: i8| {
            vec![Action {
                target: Target::All,
                level: Level::Rel(d),
                fade_ms: 0,
            }]
        };
        match id {
            HOTKEY_UP => {
                self.apply_manual(&rel(paso));
            }
            HOTKEY_DOWN => {
                self.apply_manual(&rel(-paso));
            }
            _ => {
                let rule = id
                    .checked_sub(HOTKEY_RULE_BASE)
                    .and_then(|i| self.config.reglas.get(i as usize))
                    .filter(|r| r.enabled && matches!(r.trigger, Trigger::Hotkey { .. }))
                    .cloned();
                if let Some(rule) = rule {
                    self.apply_manual(&rule.actions);
                    self.send_run(&rule);
                }
            }
        }
    }

    fn reload_config(&mut self) -> Result<(), Vec<ConfigError>> {
        let Some(loader) = self.loader.as_mut() else {
            return Ok(());
        };
        // Con errores se conserva la config anterior (RF-13).
        let config = loader()?;
        self.set_config(config);
        Ok(())
    }

    // --------------------------------------------------------------- reglas

    /// Aplica la regla de estado vigente a la capa base. Devuelve los
    /// monitores que tocó.
    fn apply_state(&mut self, with_run: bool) -> Vec<MonitorId> {
        let now = self.clock.now();
        let Some(rule) = scheduler::vigente(&self.config.reglas, now).cloned() else {
            return Vec::new();
        };
        let mons = self.monitors.monitors();
        let resolved = self.resolve(&rule.actions, &mons);
        let ids = resolved.iter().map(|r| r.id.clone()).collect();
        self.apply(Layer::Base, resolved, &mons);
        if with_run {
            self.send_run(&rule);
        }
        ids
    }

    /// Corre las reglas de evento con ese disparador, después de reevaluar el
    /// estado (semántica 2).
    fn fire_event(&mut self, trigger: &Trigger) {
        if self.paused {
            return;
        }
        let rules: Vec<Rule> = self
            .config
            .reglas
            .iter()
            .filter(|r| r.enabled && &r.trigger == trigger)
            .cloned()
            .collect();
        for rule in rules {
            let mons = self.monitors.monitors();
            let resolved = self.resolve(&rule.actions, &mons);
            self.apply(Layer::Base, resolved, &mons);
            self.send_run(&rule);
        }
    }

    /// Cambio manual (slider, atajo, CLI): abre el override según
    /// `manual_override` (RF-14). Devuelve a cuántos monitores llegó.
    fn apply_manual(&mut self, actions: &[Action]) -> usize {
        let mons = self.monitors.monitors();
        let resolved = self.resolve(actions, &mons);
        let count = resolved.len();
        if count == 0 {
            return 0;
        }
        let in_override = self.start_override() || self.override_.is_some();
        let layer = if in_override {
            Layer::Manual
        } else {
            Layer::Base
        };
        self.apply(layer, resolved, &mons);
        count
    }

    /// Abre (o renueva) el override. `false` si el modo es `nunca` o la
    /// automatización está pausada.
    fn start_override(&mut self) -> bool {
        if self.paused {
            return false;
        }
        let now = self.clock.now();
        let until = match self.config.general.manual_override {
            ManualOverride::Nunca => return false,
            ManualOverride::Minutos(n) => Some(now + Duration::minutes(i64::from(n))),
            ManualOverride::HastaSiguienteRegla => scheduler::proximo(&self.config.reglas, now),
        };
        self.override_ = Some(Override { until });
        true
    }

    /// Cierra el override y devuelve los monitores que tenía bajo control manual.
    fn clear_override(&mut self) -> Vec<MonitorId> {
        self.override_ = None;
        self.manual.drain().map(|(id, _)| id).collect()
    }

    /// Activa, cambia o desactiva la regla de app según `fg_exe` (semántica 3).
    fn sync_app(&mut self) {
        let wanted = if self.paused {
            None
        } else {
            self.fg_exe.as_deref().and_then(|exe| {
                self.config.reglas.iter().find(|r| {
                    r.enabled
                        && matches!(&r.trigger, Trigger::Foreground { exe: e } if e.eq_ignore_ascii_case(exe))
                })
            })
        }
        .cloned();
        match (wanted, self.app_rule.clone()) {
            (Some(rule), Some(current)) if rule.name == current => {}
            (Some(rule), _) => self.activate_app(&rule),
            (None, Some(_)) => {
                let all = self.release_app(None);
                self.restore_with_fades(all);
                self.app_rule = None;
            }
            (None, None) => {}
        }
    }

    fn activate_app(&mut self, rule: &Rule) {
        let mons = self.monitors.monitors();
        let resolved = self.resolve(&rule.actions, &mons);
        let keep: HashSet<MonitorId> = resolved.iter().map(|r| r.id.clone()).collect();
        // Monitores que la app anterior controlaba y esta no.
        let released = self.release_app(Some(&keep));
        self.app_rule = Some(rule.name.clone());
        self.apply(Layer::App, resolved, &mons);
        self.restore_with_fades(released);
        self.send_run(rule);
    }

    /// Quita de la capa de app los monitores que no estén en `keep` (todos si
    /// es `None`). Devuelve cada monitor con el fade que usaba la app.
    fn release_app(&mut self, keep: Option<&HashSet<MonitorId>>) -> Vec<(MonitorId, u32)> {
        let ids: Vec<MonitorId> = self
            .app
            .keys()
            .filter(|id| keep.is_none_or(|k| !k.contains(*id)))
            .cloned()
            .collect();
        ids.into_iter()
            .map(|id| {
                self.app.remove(&id);
                let fade = self.app_fade.remove(&id).unwrap_or(0);
                (id, fade)
            })
            .collect()
    }

    fn restore_with_fades(&mut self, ids: Vec<(MonitorId, u32)>) {
        let mons = self.monitors.monitors();
        for (id, fade_ms) in ids {
            self.restore_one(&mons, id, fade_ms);
        }
    }

    /// Devuelve cada monitor al valor que le corresponde sin la capa que se
    /// acaba de quitar.
    fn restore(&mut self, ids: impl IntoIterator<Item = MonitorId>, fade_ms: u32) {
        let mons = self.monitors.monitors();
        for id in ids {
            self.restore_one(&mons, id, fade_ms);
        }
    }

    fn restore_one(&mut self, mons: &[MonitorInfo], id: MonitorId, fade_ms: u32) {
        if let Some(pct) = self.effective(&id) {
            self.move_to(mons, id, pct, fade_ms);
        }
    }

    /// Valor que debe tener un monitor según la prioridad de la semántica 4.
    fn effective(&self, id: &MonitorId) -> Option<u8> {
        self.app
            .get(id)
            .or_else(|| self.manual.get(id))
            .or_else(|| self.base.get(id))
            .copied()
    }

    /// Registra los valores en su capa y mueve el monitor si esa capa es la
    /// que manda ahora.
    fn apply(&mut self, layer: Layer, resolved: Vec<Resolved>, mons: &[MonitorInfo]) {
        for r in resolved {
            let hidden = match layer {
                Layer::Base => {
                    self.base.insert(r.id.clone(), r.pct);
                    self.app.contains_key(&r.id) || self.manual.contains_key(&r.id)
                }
                Layer::Manual => {
                    self.manual.insert(r.id.clone(), r.pct);
                    self.app.contains_key(&r.id)
                }
                Layer::App => {
                    self.app.insert(r.id.clone(), r.pct);
                    self.app_fade.insert(r.id.clone(), r.fade_ms);
                    false
                }
            };
            if !hidden {
                self.move_to(mons, r.id, r.pct, r.fade_ms);
            }
        }
    }

    // ------------------------------------------------------------ resolución

    fn resolve(&self, actions: &[Action], mons: &[MonitorInfo]) -> Vec<Resolved> {
        let mut out = Vec::new();
        for action in actions {
            for id in self.targets(&action.target, mons) {
                let pct = match action.level {
                    Level::Abs(v) => Some(v.min(100)),
                    Level::Rel(delta) => self.known(&id, mons).map(|cur| {
                        let v = (i16::from(cur) + i16::from(delta)).clamp(0, 100);
                        u8::try_from(v).unwrap_or(0)
                    }),
                };
                if let Some(pct) = pct {
                    out.push(Resolved {
                        id,
                        pct,
                        fade_ms: action.fade_ms,
                    });
                }
            }
        }
        out
    }

    fn targets(&self, target: &Target, mons: &[MonitorInfo]) -> Vec<MonitorId> {
        let usable = |id: &MonitorId| mons.iter().find(|m| &m.id == id).is_none_or(|m| m.ddc);
        match target {
            Target::All => mons
                .iter()
                .filter(|m| m.ddc)
                .map(|m| m.id.clone())
                .collect(),
            Target::Index(n) => mons
                .iter()
                .filter(|m| m.ddc && m.index == *n)
                .map(|m| m.id.clone())
                .collect(),
            Target::Alias(alias) => self
                .config
                .monitores
                .get(alias)
                .filter(|id| usable(id))
                .cloned()
                .into_iter()
                .collect(),
            Target::Id(id) => Some(id.clone()).filter(usable).into_iter().collect(),
        }
    }

    /// Brillo conocido de un monitor: lo último que se le mandó o, si no hay,
    /// lo que leyó el backend.
    fn known(&self, id: &MonitorId, mons: &[MonitorInfo]) -> Option<u8> {
        self.current
            .get(id)
            .copied()
            .or_else(|| mons.iter().find(|m| &m.id == id).and_then(|m| m.brightness))
    }

    // ----------------------------------------------------------- salida / fades

    /// Lleva un monitor a `target`, de golpe o con un fade que reemplaza al
    /// anterior (RF-12).
    fn move_to(&mut self, mons: &[MonitorInfo], id: MonitorId, target: u8, fade_ms: u32) {
        self.fades.remove(&id);
        match self.known(&id, mons) {
            Some(from) if fade_ms > 0 && from != target => {
                let fade = Fade::new(id.clone(), from, target, self.clock.now(), fade_ms);
                self.fades.insert(id, fade);
            }
            _ => self.send_set(id, target),
        }
    }

    fn step_fades(&mut self, now: DateTime<Local>) {
        let ids: Vec<MonitorId> = self.fades.keys().cloned().collect();
        for id in ids {
            let Some(fade) = self.fades.get_mut(&id) else {
                continue;
            };
            let step = fade.poll(now);
            if fade.is_done() {
                self.fades.remove(&id);
            }
            if let Some(pct) = step {
                self.send_set(id, pct);
            }
        }
    }

    fn send_set(&mut self, id: MonitorId, pct: u8) {
        self.current.insert(id.clone(), pct);
        self.send(Command::Set { id, pct });
    }

    fn send_run(&mut self, rule: &Rule) {
        if let Some(spec) = &rule.run {
            self.send(Command::Run(spec.clone()));
        }
    }

    fn send(&mut self, command: Command) {
        if self.tx.send(command).is_err() {
            self.alive = false;
        }
    }

    // ------------------------------------------------------------------- IPC

    fn ipc(&mut self, request: IpcRequest) -> IpcResponse {
        match request {
            IpcRequest::List => {
                let mons = self.monitors.monitors();
                ok(serde_json::to_value(&mons).unwrap_or_default())
            }
            IpcRequest::Get { target } => {
                let mons = self.monitors.monitors();
                let ids = self.targets(&target, &mons);
                if ids.is_empty() {
                    return fail(CODE_MONITOR_NOT_FOUND, "monitor no encontrado");
                }
                let items: Vec<_> = ids
                    .iter()
                    .map(|id| {
                        serde_json::json!({
                            "id": id.0,
                            "brightness": self.known(id, &mons),
                        })
                    })
                    .collect();
                ok(serde_json::Value::Array(items))
            }
            IpcRequest::Set { actions } => {
                if self.apply_manual(&actions) == 0 {
                    fail(CODE_MONITOR_NOT_FOUND, "monitor no encontrado")
                } else {
                    ok(serde_json::Value::Null)
                }
            }
            IpcRequest::Apply => {
                self.apply_now();
                ok(serde_json::Value::Null)
            }
            IpcRequest::Pause => {
                self.pause();
                ok(serde_json::Value::Null)
            }
            IpcRequest::Resume => {
                self.resume();
                ok(serde_json::Value::Null)
            }
            IpcRequest::Reload => match self.reload_config() {
                Ok(()) => ok(serde_json::Value::Null),
                Err(errors) => fail(CODE_CONFIG_ERROR, &describe(&errors)),
            },
            IpcRequest::Status => {
                let rule = scheduler::vigente(&self.config.reglas, self.clock.now())
                    .map(|r| r.name.clone());
                ok(serde_json::json!({
                    "paused": self.paused,
                    "override": self.override_.is_some(),
                    "rule": rule,
                    "app": self.app_rule,
                }))
            }
            IpcRequest::Rule { name } => self.run_named(&name),
        }
    }

    /// `brillotray rule <nombre>`: ejecuta una regla o un perfil como cambio manual.
    fn run_named(&mut self, name: &str) -> IpcResponse {
        if let Some(rule) = self
            .config
            .reglas
            .iter()
            .find(|r| r.enabled && r.name == name)
            .cloned()
        {
            self.apply_manual(&rule.actions);
            self.send_run(&rule);
            return ok(serde_json::Value::Null);
        }
        if let Some(perfil) = self
            .config
            .perfiles
            .iter()
            .find(|p| p.nombre == name)
            .cloned()
        {
            self.apply_manual(&perfil.acciones);
            return ok(serde_json::Value::Null);
        }
        fail(CODE_USAGE, &format!("regla o perfil no encontrado: {name}"))
    }

    /// "Aplicar reglas ahora": suelta el override y reaplica el estado vigente.
    fn apply_now(&mut self) {
        let released = self.clear_override();
        let handled = self.apply_state(false);
        self.restore(released.into_iter().filter(|id| !handled.contains(id)), 0);
        self.sync_app();
    }
}

fn ok(data: serde_json::Value) -> IpcResponse {
    IpcResponse {
        ok: true,
        code: CODE_OK,
        data,
        error: None,
    }
}

fn fail(code: u8, message: &str) -> IpcResponse {
    IpcResponse {
        ok: false,
        code,
        data: serde_json::Value::Null,
        error: Some(message.to_owned()),
    }
}

fn describe(errors: &[ConfigError]) -> String {
    errors
        .iter()
        .map(|e| format!("línea {}: {}", e.linea, e.mensaje))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Bucle del hilo motor sin monitores conocidos ni recarga de config
/// (ver [`Env::default`]). Para la app real usa [`run_with`].
pub fn run<C: Clock>(rx: Receiver<Event>, tx: Sender<Command>, clock: C, config: Config) {
    run_with(rx, tx, clock, config, Env::default());
}

/// Bucle del hilo motor: duerme con `recv_timeout` hasta el próximo plazo y
/// termina con `Event::Quit`, al cerrarse alguno de los canales o si el
/// receptor de comandos desaparece.
pub fn run_with<C: Clock>(
    rx: Receiver<Event>,
    tx: Sender<Command>,
    clock: C,
    config: Config,
    env: Env,
) {
    let mut engine = Engine::new(clock, tx, config, env);
    while engine.alive() {
        engine.tick();
        let received = match engine.next_wake() {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(deadline) => {
                let wait = (deadline - engine.clock.now())
                    .to_std()
                    .unwrap_or(StdDuration::ZERO)
                    .clamp(StdDuration::from_millis(1), MAX_WAIT);
                rx.recv_timeout(wait)
            }
        };
        match received {
            Ok(event) => {
                if !engine.handle(event) {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::FakeClock;
    use crate::mock::{monitor, MockBackend};
    use crate::model::DaySet;
    use chrono::{NaiveTime, TimeZone};
    use std::sync::mpsc::channel;
    use std::sync::Arc;

    const P: &str = "SAM-7123-DP1";
    const S: &str = "GSM-5B7F-HDMI1";

    fn t(h: u32, m: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 12, 5, h, m, 0)
            .single()
            .unwrap()
    }

    fn id(s: &str) -> MonitorId {
        MonitorId(s.to_owned())
    }

    fn abs(alias: &str, v: u8, fade_ms: u32) -> Action {
        Action {
            target: Target::Alias(alias.to_owned()),
            level: Level::Abs(v),
            fade_ms,
        }
    }

    fn todos(level: Level) -> Action {
        Action {
            target: Target::All,
            level,
            fade_ms: 0,
        }
    }

    fn regla(name: &str, trigger: Trigger, actions: Vec<Action>) -> Rule {
        Rule {
            name: name.to_owned(),
            trigger,
            actions,
            run: None,
            enabled: true,
        }
    }

    fn a_las(name: &str, h: u32, m: u32, actions: Vec<Action>) -> Rule {
        let at = NaiveTime::from_hms_opt(h, m, 0).unwrap();
        regla(
            name,
            Trigger::Time {
                at,
                days: DaySet::ALL,
            },
            actions,
        )
    }

    fn app(name: &str, exe: &str, actions: Vec<Action>) -> Rule {
        regla(name, Trigger::Foreground { exe: exe.into() }, actions)
    }

    fn cfg(reglas: Vec<Rule>, modo: ManualOverride) -> Config {
        let mut c = Config::default();
        c.monitores.insert("principal".into(), id(P));
        c.monitores.insert("secundario".into(), id(S));
        c.general.manual_override = modo;
        c.reglas = reglas;
        c
    }

    struct H {
        clock: FakeClock,
        mock: MockBackend,
        rx: std::sync::mpsc::Receiver<Command>,
        eng: Engine<FakeClock>,
        log: Vec<Command>,
    }

    fn harness_con(config: Config, mock: MockBackend) -> H {
        let clock = FakeClock::new(t(12, 0));
        let mock = mock.with_clock(Arc::new(clock.clone()));
        let (tx, rx) = channel();
        let eng = Engine::new(clock.clone(), tx, config, Env::new(mock.clone()));
        H {
            clock,
            mock,
            rx,
            eng,
            log: Vec::new(),
        }
    }

    fn harness(config: Config) -> H {
        harness_con(config, MockBackend::two_monitors())
    }

    impl H {
        /// Aplica al mock lo que el motor mandó (como haría el trabajador).
        fn pump(&mut self) {
            while let Ok(cmd) = self.rx.try_recv() {
                if let Command::Set { id, pct } = &cmd {
                    let _ = self.mock.set(id, *pct);
                }
                self.log.push(cmd);
            }
        }

        fn send(&mut self, ev: Event) {
            self.eng.handle(ev);
            self.pump();
        }

        /// Avanza el reloj siguiendo cada plazo del motor, sin saltarse ninguno.
        fn avanzar(&mut self, d: Duration) {
            let target = self.clock.now() + d;
            let mut guard = 0;
            while let Some(w) = self.eng.next_wake() {
                if w > target {
                    break;
                }
                if w > self.clock.now() {
                    self.clock.set(w);
                }
                self.eng.tick();
                self.pump();
                guard += 1;
                assert!(guard < 100_000, "el motor no avanza");
            }
            self.clock.set(target);
            self.eng.tick();
            self.pump();
        }

        fn b(&self, mon: &str) -> u8 {
            self.mock.brightness_of(&id(mon)).unwrap()
        }

        fn escrituras(&self, mon: &str) -> Vec<u8> {
            self.mock
                .sets()
                .into_iter()
                .filter(|s| s.id == id(mon))
                .map(|s| s.pct)
                .collect()
        }
    }

    // ------------------------------------------------------ prioridad (sem. 4)

    #[test]
    fn estado_se_aplica_a_su_hora() {
        let mut h = harness(cfg(
            vec![a_las("tarde", 12, 30, vec![abs("principal", 30, 0)])],
            ManualOverride::HastaSiguienteRegla,
        ));
        h.avanzar(Duration::minutes(29));
        assert_eq!(h.b(P), 70);
        h.avanzar(Duration::minutes(2));
        assert_eq!(h.b(P), 30);
        assert_eq!(h.b(S), 60);
    }

    #[test]
    fn evento_gana_a_estado() {
        let mut h = harness(cfg(
            vec![
                a_las("base", 11, 0, vec![todos(Level::Abs(80))]),
                regla("inicio", Trigger::Startup, vec![abs("principal", 20, 0)]),
            ],
            ManualOverride::HastaSiguienteRegla,
        ));
        h.send(Event::Startup);
        assert_eq!(h.b(P), 20);
        assert_eq!(h.b(S), 80);
        // El evento va después de reevaluar el estado: orden de escrituras.
        assert_eq!(h.escrituras(P), vec![80, 20]);
    }

    #[test]
    fn override_gana_a_evento() {
        let mut h = harness(cfg(
            vec![regla(
                "desbloqueo",
                Trigger::Unlock,
                vec![abs("principal", 10, 0)],
            )],
            ManualOverride::HastaSiguienteRegla,
        ));
        h.send(Event::Manual {
            actions: vec![abs("principal", 55, 0)],
        });
        h.send(Event::Unlock);
        assert_eq!(h.b(P), 55);
    }

    #[test]
    fn override_gana_a_estado_al_reevaluar() {
        let mut h = harness(cfg(
            vec![a_las("base", 11, 0, vec![todos(Level::Abs(80))])],
            ManualOverride::Minutos(60),
        ));
        h.send(Event::Manual {
            actions: vec![abs("principal", 55, 0)],
        });
        h.send(Event::Resume);
        assert_eq!(h.b(P), 55);
        assert_eq!(h.b(S), 80, "el override solo cubre el monitor tocado");
    }

    #[test]
    fn app_gana_a_override_y_al_salir_vuelve_el_override() {
        let mut h = harness(cfg(
            vec![
                a_las("base", 11, 0, vec![todos(Level::Abs(80))]),
                app("juego", "eldenring.exe", vec![abs("principal", 100, 0)]),
            ],
            ManualOverride::Minutos(60),
        ));
        h.send(Event::Startup);
        h.send(Event::Manual {
            actions: vec![abs("principal", 55, 0)],
        });
        h.send(Event::Foreground {
            exe: "EldenRing.exe".into(),
        });
        assert_eq!(h.b(P), 100);
        // Moverse con el juego abierto no pisa a la app...
        h.send(Event::Manual {
            actions: vec![abs("principal", 35, 0)],
        });
        assert_eq!(h.b(P), 100);
        // ...pero al salir queda el último valor manual.
        h.send(Event::Foreground {
            exe: "explorer.exe".into(),
        });
        assert_eq!(h.b(P), 35);
        assert_eq!(h.b(S), 80);
    }

    #[test]
    fn app_gana_a_estado_y_al_salir_vuelve_el_estado_vigente() {
        let mut h = harness(cfg(
            vec![
                a_las("base", 11, 0, vec![todos(Level::Abs(80))]),
                a_las("tarde", 12, 30, vec![abs("principal", 40, 0)]),
                app("juego", "eldenring.exe", vec![abs("principal", 100, 0)]),
            ],
            ManualOverride::HastaSiguienteRegla,
        ));
        h.send(Event::Startup);
        assert_eq!(h.b(P), 80);
        h.send(Event::Foreground {
            exe: "eldenring.exe".into(),
        });
        assert_eq!(h.b(P), 100);
        // Llega la regla de las 12:30 con el juego abierto: no la pisa.
        h.avanzar(Duration::minutes(40));
        assert_eq!(h.b(P), 100);
        h.send(Event::Foreground {
            exe: "chrome.exe".into(),
        });
        assert_eq!(h.b(P), 40, "vuelve al estado vigente, no al de antes");
        assert_eq!(h.b(S), 80);
    }

    #[test]
    fn evento_gana_a_estado_y_estado_posterior_lo_reemplaza() {
        let mut h = harness(cfg(
            vec![
                a_las("base", 11, 0, vec![todos(Level::Abs(80))]),
                a_las("tarde", 12, 30, vec![abs("principal", 40, 0)]),
                regla("inicio", Trigger::Startup, vec![abs("principal", 20, 0)]),
            ],
            ManualOverride::HastaSiguienteRegla,
        ));
        h.send(Event::Startup);
        assert_eq!(h.b(P), 20);
        h.avanzar(Duration::minutes(31));
        assert_eq!(
            h.b(P),
            40,
            "su efecto dura hasta la siguiente regla de estado"
        );
    }

    // ------------------------------------------------------------- override

    #[test]
    fn override_minutos_a_los_59_no_aplica_y_a_los_61_si() {
        let mut h = harness(cfg(
            vec![a_las("a1301", 13, 1, vec![abs("principal", 30, 0)])],
            ManualOverride::Minutos(60),
        ));
        h.send(Event::Manual {
            actions: vec![abs("principal", 55, 0)],
        });
        h.avanzar(Duration::minutes(59));
        assert_eq!(h.b(P), 55);
        h.avanzar(Duration::minutes(2));
        assert_eq!(h.b(P), 30);
    }

    #[test]
    fn override_minutos_al_expirar_reaplica_el_estado_vigente() {
        let mut h = harness(cfg(
            vec![a_las("a1230", 12, 30, vec![abs("principal", 30, 0)])],
            ManualOverride::Minutos(60),
        ));
        h.send(Event::Manual {
            actions: vec![abs("principal", 55, 0)],
        });
        h.avanzar(Duration::minutes(59));
        assert_eq!(h.b(P), 55, "la regla de las 12:30 no se aplicó");
        h.avanzar(Duration::minutes(2));
        assert_eq!(h.b(P), 30);
        assert!(!h.eng.override_active());
    }

    #[test]
    fn override_hasta_siguiente_regla() {
        let mut h = harness(cfg(
            vec![a_las("a1300", 13, 0, vec![abs("principal", 30, 0)])],
            ManualOverride::HastaSiguienteRegla,
        ));
        h.send(Event::Manual {
            actions: vec![abs("principal", 55, 0)],
        });
        assert!(h.eng.override_active());
        h.avanzar(Duration::minutes(59));
        assert_eq!(h.b(P), 55);
        h.avanzar(Duration::minutes(2));
        assert_eq!(h.b(P), 30);
        assert!(!h.eng.override_active());
    }

    #[test]
    fn override_nunca_no_suspende_la_automatizacion() {
        let mut h = harness(cfg(
            vec![a_las("a1230", 12, 30, vec![abs("principal", 30, 0)])],
            ManualOverride::Nunca,
        ));
        h.send(Event::Manual {
            actions: vec![abs("principal", 55, 0)],
        });
        assert!(!h.eng.override_active());
        assert_eq!(h.b(P), 55);
        h.avanzar(Duration::minutes(31));
        assert_eq!(h.b(P), 30);
    }

    // ----------------------------------------------------------------- pausa

    #[test]
    fn en_pausa_no_se_aplica_lo_horario_pero_si_lo_manual() {
        let mut h = harness(cfg(
            vec![
                a_las("a1230", 12, 30, vec![abs("principal", 30, 0)]),
                regla("desbloqueo", Trigger::Unlock, vec![abs("secundario", 5, 0)]),
            ],
            ManualOverride::HastaSiguienteRegla,
        ));
        h.send(Event::PauseAuto);
        assert!(h.eng.paused());
        h.avanzar(Duration::minutes(40));
        h.send(Event::Unlock);
        h.send(Event::Resume);
        assert_eq!(h.b(P), 70);
        assert_eq!(h.b(S), 60);
        h.send(Event::Manual {
            actions: vec![abs("principal", 44, 0)],
        });
        assert_eq!(h.b(P), 44);
        assert!(!h.eng.override_active(), "en pausa no hay override");
        h.send(Event::ResumeAuto);
        assert!(!h.eng.paused());
        assert_eq!(h.b(P), 30, "al reanudar rige el estado vigente");
    }

    #[test]
    fn en_pausa_la_app_en_primer_plano_no_actua() {
        let mut h = harness(cfg(
            vec![app(
                "juego",
                "eldenring.exe",
                vec![abs("principal", 100, 0)],
            )],
            ManualOverride::HastaSiguienteRegla,
        ));
        h.send(Event::PauseAuto);
        h.send(Event::Foreground {
            exe: "eldenring.exe".into(),
        });
        assert_eq!(h.b(P), 70);
        h.send(Event::ResumeAuto);
        assert_eq!(h.b(P), 100);
    }

    // ----------------------------------------------------------------- fades

    fn mock_en(p: u8, s: u8) -> MockBackend {
        MockBackend::new(vec![
            monitor(1, P, Some("principal"), "Samsung", true, p),
            monitor(2, S, Some("secundario"), "LG", true, s),
        ])
    }

    #[test]
    fn fade_0_a_100_en_1s_hace_a_lo_sumo_11_escrituras_y_termina_en_100() {
        let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock_en(0, 0));
        h.send(Event::Manual {
            actions: vec![abs("principal", 100, 1000)],
        });
        assert_eq!(h.b(P), 0, "el fade no escribe de golpe");
        h.avanzar(Duration::seconds(2));
        let e = h.escrituras(P);
        assert!(e.len() <= 11, "{} escrituras: {e:?}", e.len());
        assert_eq!(e.last(), Some(&100));
        assert_eq!(h.b(P), 100);
        assert!(
            h.eng.next_wake().is_none(),
            "sin fades no hay nada pendiente"
        );
        assert_eq!(h.escrituras(S), Vec::<u8>::new());
    }

    #[test]
    fn fade_de_10_min_de_80_a_40_hace_a_lo_sumo_41_escrituras() {
        let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock_en(80, 80));
        h.send(Event::Manual {
            actions: vec![abs("principal", 40, 600_000)],
        });
        h.avanzar(Duration::minutes(11));
        let e = h.escrituras(P);
        assert!(e.len() <= 41, "{} escrituras", e.len());
        assert_eq!(e.last(), Some(&40));
        assert_eq!(h.b(P), 40);
    }

    #[test]
    fn un_fade_nuevo_cancela_al_anterior() {
        let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock_en(0, 50));
        h.send(Event::Manual {
            actions: vec![abs("principal", 100, 10_000)],
        });
        h.avanzar(Duration::seconds(2));
        let a_los_2s = h.b(P);
        assert!((15..=25).contains(&a_los_2s), "valor {a_los_2s}");
        h.send(Event::Manual {
            actions: vec![abs("principal", 0, 1000)],
        });
        let n = h.escrituras(P).len();
        h.avanzar(Duration::seconds(20));
        let despues: Vec<u8> = h.escrituras(P).split_off(n);
        assert!(despues.iter().all(|v| *v <= a_los_2s), "{despues:?}");
        assert_eq!(h.b(P), 0);
    }

    #[test]
    fn un_fade_no_toca_a_los_otros_monitores() {
        let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock_en(0, 0));
        h.send(Event::Manual {
            actions: vec![abs("principal", 100, 10_000), abs("secundario", 50, 0)],
        });
        h.send(Event::Manual {
            actions: vec![abs("secundario", 10, 0)],
        });
        h.avanzar(Duration::seconds(11));
        assert_eq!(h.b(P), 100, "el fade del principal siguió");
        assert_eq!(h.b(S), 10);
    }

    // ------------------------------------------------------------- relativos

    #[test]
    fn relativo_menos_20_sobre_10_queda_en_0() {
        let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock_en(10, 90));
        h.send(Event::Manual {
            actions: vec![Action {
                target: Target::Alias("principal".into()),
                level: Level::Rel(-20),
                fade_ms: 0,
            }],
        });
        assert_eq!(h.b(P), 0);
    }

    #[test]
    fn relativos_sucesivos_se_acumulan_y_se_acotan_a_100() {
        let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock_en(85, 85));
        h.send(Event::Manual {
            actions: vec![todos(Level::Rel(10))],
        });
        assert_eq!((h.b(P), h.b(S)), (95, 95));
        h.send(Event::Manual {
            actions: vec![todos(Level::Rel(10))],
        });
        assert_eq!((h.b(P), h.b(S)), (100, 100));
    }

    #[test]
    fn atajos_suben_y_bajan_paso_en_todos() {
        let mut h = harness(cfg(vec![], ManualOverride::HastaSiguienteRegla));
        h.send(Event::Hotkey { id: HOTKEY_UP });
        assert_eq!((h.b(P), h.b(S)), (80, 70));
        h.send(Event::Hotkey { id: HOTKEY_DOWN });
        h.send(Event::Hotkey { id: HOTKEY_DOWN });
        assert_eq!((h.b(P), h.b(S)), (60, 50));
        assert!(h.eng.override_active());
    }

    #[test]
    fn atajo_de_regla_aplica_sus_acciones_como_manual() {
        let r = regla(
            "cine",
            Trigger::Hotkey {
                combo: "Ctrl+Alt+C".into(),
            },
            vec![todos(Level::Abs(15))],
        );
        let mut h = harness(cfg(vec![r], ManualOverride::HastaSiguienteRegla));
        h.send(Event::Hotkey {
            id: HOTKEY_RULE_BASE,
        });
        assert_eq!((h.b(P), h.b(S)), (15, 15));
        assert!(h.eng.override_active());
        // Un ID que no corresponde a ninguna regla se ignora.
        h.send(Event::Hotkey {
            id: HOTKEY_RULE_BASE + 7,
        });
        assert_eq!((h.b(P), h.b(S)), (15, 15));
    }

    #[test]
    fn los_monitores_sin_ddc_se_omiten() {
        let mock = MockBackend::new(vec![
            monitor(1, P, Some("principal"), "Samsung", true, 50),
            monitor(2, S, Some("secundario"), "LG", false, 0),
        ]);
        let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock);
        h.send(Event::Manual {
            actions: vec![todos(Level::Abs(30))],
        });
        assert_eq!(h.b(P), 30);
        assert!(h.escrituras(S).is_empty());
        assert!(h
            .log
            .iter()
            .all(|c| !matches!(c, Command::Set { id, .. } if *id == super::tests::id(S))));
    }

    // --------------------------------------------------------- suspensión etc.

    #[test]
    fn reanudar_tras_8_horas_aplica_solo_la_regla_vigente() {
        let mut h = harness(cfg(
            vec![
                a_las("r13", 13, 0, vec![abs("principal", 11, 0)]),
                a_las("r15", 15, 0, vec![abs("principal", 22, 0)]),
                a_las("r18", 18, 0, vec![abs("principal", 33, 0)]),
            ],
            ManualOverride::HastaSiguienteRegla,
        ));
        // El equipo estuvo suspendido 8 h: el reloj salta sin que corra el motor.
        h.clock.set(t(20, 0));
        h.send(Event::Resume);
        let e = h.escrituras(P);
        assert!(!e.is_empty());
        assert!(e.iter().all(|v| *v == 33), "solo la vigente: {e:?}");
        assert_eq!(h.b(P), 33);
        assert!(h.log.contains(&Command::Refresh));
    }

    #[test]
    fn regla_con_ejecutar_manda_run_una_vez_al_llegar_su_hora() {
        let mut r = a_las("aviso", 12, 30, vec![abs("principal", 30, 0)]);
        r.run = Some(RunSpec::new("C:\\scripts\\avisar.bat"));
        let mut h = harness(cfg(vec![r], ManualOverride::HastaSiguienteRegla));
        h.send(Event::Startup);
        assert!(!h.log.iter().any(|c| matches!(c, Command::Run(_))));
        h.avanzar(Duration::minutes(31));
        h.send(Event::Resume);
        let runs = h
            .log
            .iter()
            .filter(|c| matches!(c, Command::Run(_)))
            .count();
        assert_eq!(runs, 1);
    }

    #[test]
    fn nada_pendiente_sin_reglas_de_estado() {
        let h = harness(cfg(vec![], ManualOverride::HastaSiguienteRegla));
        assert_eq!(h.eng.next_wake(), None);
    }

    // ------------------------------------------------------------ config / IPC

    #[test]
    fn recarga_de_config_con_error_conserva_la_anterior() {
        let clock = FakeClock::new(t(12, 0));
        let mock = MockBackend::two_monitors();
        let (tx, rx) = channel();
        let error = || {
            Err(vec![ConfigError {
                linea: 7,
                columna: 1,
                mensaje: "hora inválida".into(),
            }])
        };
        let mut respuestas: Vec<Result<Config, Vec<ConfigError>>> = vec![
            error(),
            error(),
            Ok(cfg(
                vec![a_las("nueva", 11, 0, vec![abs("principal", 10, 0)])],
                ManualOverride::Nunca,
            )),
        ];
        respuestas.reverse();
        let env = Env::new(mock.clone())
            .with_loader(move || respuestas.pop().unwrap_or_else(|| Err(Vec::new())));
        let inicial = cfg(
            vec![a_las("vieja", 11, 0, vec![abs("principal", 90, 0)])],
            ManualOverride::Nunca,
        );
        let mut eng = Engine::new(clock, tx, inicial, env);
        eng.handle(Event::Startup);
        eng.handle(Event::ConfigChanged); // con error: no cambia nada
        let (rtx, rrx) = channel();
        eng.handle(Event::Ipc(IpcRequest::Reload, rtx));
        let resp = rrx.recv().unwrap();
        assert!(!resp.ok);
        assert_eq!(resp.code, CODE_CONFIG_ERROR);
        let comandos: Vec<Command> = rx.try_iter().collect();
        assert!(comandos.contains(&Command::Set { id: id(P), pct: 90 }));
        assert!(!comandos.contains(&Command::Set { id: id(P), pct: 10 }));
        // La tercera llamada ya devuelve `Ok`.
        eng.handle(Event::ConfigChanged);
        let ultimo = rx.try_iter().last();
        assert_eq!(ultimo, Some(Command::Set { id: id(P), pct: 10 }));
    }

    fn ipc(h: &mut H, req: IpcRequest) -> IpcResponse {
        let (tx, rx) = channel();
        h.send(Event::Ipc(req, tx));
        rx.recv().unwrap()
    }

    #[test]
    fn ipc_list_get_set_status() {
        let mut h = harness(cfg(
            vec![a_las("base", 11, 0, vec![todos(Level::Abs(80))])],
            ManualOverride::HastaSiguienteRegla,
        ));
        let r = ipc(&mut h, IpcRequest::List);
        assert!(r.ok);
        assert_eq!(r.data.as_array().map(Vec::len), Some(2));

        let r = ipc(
            &mut h,
            IpcRequest::Get {
                target: Target::Alias("principal".into()),
            },
        );
        assert_eq!(r.data[0]["brightness"], 70);

        let r = ipc(
            &mut h,
            IpcRequest::Set {
                actions: vec![abs("principal", 40, 0)],
            },
        );
        assert!(r.ok);
        assert_eq!(h.b(P), 40);

        let r = ipc(
            &mut h,
            IpcRequest::Set {
                actions: vec![Action {
                    target: Target::Index(9),
                    level: Level::Abs(1),
                    fade_ms: 0,
                }],
            },
        );
        assert!(!r.ok);
        assert_eq!(r.code, CODE_MONITOR_NOT_FOUND);

        let r = ipc(&mut h, IpcRequest::Status);
        assert_eq!(r.data["override"], true);
        assert_eq!(r.data["rule"], "base");
        assert_eq!(r.data["paused"], false);

        // `apply` suelta el override y reaplica la regla vigente.
        let r = ipc(&mut h, IpcRequest::Apply);
        assert!(r.ok);
        assert_eq!(h.b(P), 80);
        assert!(!h.eng.override_active());

        let r = ipc(&mut h, IpcRequest::Pause);
        assert!(r.ok && h.eng.paused());
        let r = ipc(&mut h, IpcRequest::Resume);
        assert!(r.ok && !h.eng.paused());
    }

    #[test]
    fn ipc_rule_ejecuta_regla_o_perfil_y_reporta_desconocidas() {
        let mut config = cfg(
            vec![a_las("noche", 22, 30, vec![abs("principal", 25, 0)])],
            ManualOverride::Nunca,
        );
        config.perfiles.push(crate::config::Perfil {
            nombre: "cine".into(),
            acciones: vec![todos(Level::Abs(20))],
        });
        let mut h = harness(config);
        let r = ipc(
            &mut h,
            IpcRequest::Rule {
                name: "noche".into(),
            },
        );
        assert!(r.ok);
        assert_eq!(h.b(P), 25);
        let r = ipc(
            &mut h,
            IpcRequest::Rule {
                name: "cine".into(),
            },
        );
        assert!(r.ok);
        assert_eq!((h.b(P), h.b(S)), (20, 20));
        let r = ipc(
            &mut h,
            IpcRequest::Rule {
                name: "nada".into(),
            },
        );
        assert!(!r.ok);
        assert_eq!(r.code, CODE_USAGE);
    }

    // ------------------------------------------------------------- bucle run

    #[test]
    fn run_atiende_eventos_y_termina_con_quit() {
        let clock = FakeClock::new(t(12, 0));
        let mock = MockBackend::two_monitors();
        let (etx, erx) = channel();
        let (ctx, crx) = channel();
        let config = cfg(
            vec![regla(
                "inicio",
                Trigger::Startup,
                vec![abs("principal", 5, 0)],
            )],
            ManualOverride::Nunca,
        );
        let env = Env::new(mock);
        let hilo = std::thread::spawn(move || run_with(erx, ctx, clock, config, env));
        etx.send(Event::Startup).unwrap();
        let (rtx, rrx) = channel();
        etx.send(Event::Ipc(IpcRequest::Status, rtx)).unwrap();
        let resp = rrx.recv_timeout(StdDuration::from_secs(5)).unwrap();
        assert!(resp.ok);
        etx.send(Event::Quit).unwrap();
        hilo.join().unwrap();
        let comandos: Vec<Command> = crx.try_iter().collect();
        assert_eq!(comandos, vec![Command::Set { id: id(P), pct: 5 }]);
    }

    #[test]
    fn run_termina_si_se_cierra_el_canal_de_eventos() {
        let (etx, erx) = channel();
        let (ctx, _crx) = channel();
        let hilo = std::thread::spawn(move || {
            run(erx, ctx, FakeClock::new(t(12, 0)), Config::default());
        });
        drop(etx);
        hilo.join().unwrap();
    }

    #[test]
    fn run_despierta_solo_por_su_plazo_con_reloj_real() {
        use crate::clock::SystemClock;
        let (etx, erx) = channel();
        let (ctx, crx) = channel();
        let mock = MockBackend::two_monitors();
        let config = cfg(vec![], ManualOverride::Nunca);
        let env = Env::new(mock);
        let hilo = std::thread::spawn(move || run_with(erx, ctx, SystemClock, config, env));
        // Un fade de 300 ms avanza solo, sin más eventos.
        etx.send(Event::Manual {
            actions: vec![abs("principal", 0, 300)],
        })
        .unwrap();
        let mut ultimo = None;
        while let Ok(Command::Set { pct, .. }) = crx.recv_timeout(StdDuration::from_secs(3)) {
            ultimo = Some(pct);
            if pct == 0 {
                break;
            }
        }
        assert_eq!(ultimo, Some(0));
        etx.send(Event::Quit).unwrap();
        hilo.join().unwrap();
    }
}
