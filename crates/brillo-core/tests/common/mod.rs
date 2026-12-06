//! Utilidades compartidas por las pruebas de aceptación (T9): reloj falso,
//! `MockBackend` y un motor sin hilos con su "trabajador" simulado.
#![allow(dead_code, missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use brillo_core::clock::FakeClock;
use brillo_core::config::{Config, ManualOverride};
use brillo_core::engine::{Command, Engine, Env as EngineEnv, Event};
use brillo_core::ipc::{IpcRequest, IpcResponse};
use brillo_core::mock::{monitor, MockBackend};
use brillo_core::model::{Action, DaySet, Level, MonitorId, Rule, Target, Trigger};
use chrono::{DateTime, Duration, Local, NaiveTime, TimeZone};

/// ID del monitor principal del ejemplo de la spec.
pub const P: &str = "SAM-7123-DP1";
/// ID del monitor secundario del ejemplo de la spec.
pub const S: &str = "GSM-5B7F-HDMI1";

/// Sábado 5 de diciembre de 2026 a la hora dada (hora local del sistema).
pub fn t(h: u32, m: u32) -> DateTime<Local> {
    Local
        .with_ymd_and_hms(2026, 12, 5, h, m, 0)
        .single()
        .unwrap()
}

pub fn id(s: &str) -> MonitorId {
    MonitorId(s.to_owned())
}

/// Acción absoluta sobre un alias.
pub fn abs(alias: &str, v: u8, fade_ms: u32) -> Action {
    Action {
        target: Target::Alias(alias.to_owned()),
        level: Level::Abs(v),
        fade_ms,
    }
}

/// Acción sobre todos los monitores, sin fade.
pub fn todos(level: Level) -> Action {
    Action {
        target: Target::All,
        level,
        fade_ms: 0,
    }
}

pub fn regla(name: &str, trigger: Trigger, actions: Vec<Action>) -> Rule {
    Rule {
        name: name.to_owned(),
        trigger,
        actions,
        run: None,
        enabled: true,
    }
}

/// Regla de estado a una hora fija, todos los días.
pub fn a_las(name: &str, h: u32, m: u32, actions: Vec<Action>) -> Rule {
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

/// Regla de app en primer plano.
pub fn app(name: &str, exe: &str, actions: Vec<Action>) -> Rule {
    regla(name, Trigger::Foreground { exe: exe.into() }, actions)
}

/// Config con los alias `principal` y `secundario` del ejemplo.
pub fn cfg(reglas: Vec<Rule>, modo: ManualOverride) -> Config {
    let mut c = Config::default();
    c.monitores.insert("principal".into(), id(P));
    c.monitores.insert("secundario".into(), id(S));
    c.general.manual_override = modo;
    c.reglas = reglas;
    c
}

/// Mock con los dos monitores del ejemplo en los brillos dados.
pub fn mock_en(p: u8, s: u8) -> MockBackend {
    MockBackend::new(vec![
        monitor(1, P, Some("principal"), "Samsung", true, p),
        monitor(2, S, Some("secundario"), "LG", true, s),
    ])
}

/// Motor sin hilos + `FakeClock` (12:00) + `MockBackend` como trabajador.
pub struct H {
    pub clock: FakeClock,
    pub mock: MockBackend,
    pub rx: Receiver<Command>,
    pub eng: Engine<FakeClock>,
    /// Todos los comandos que el motor mandó, en orden.
    pub log: Vec<Command>,
}

pub fn harness_con(config: Config, mock: MockBackend) -> H {
    harness_with(config, mock, |e| e)
}

/// Como [`harness_con`] pero permite ajustar el entorno del motor (por ejemplo, el cargador de config).
pub fn harness_with(
    config: Config,
    mock: MockBackend,
    f: impl FnOnce(EngineEnv) -> EngineEnv,
) -> H {
    let clock = FakeClock::new(t(12, 0));
    let mock = mock.with_clock(Arc::new(clock.clone()));
    let (tx, rx) = channel();
    let entorno = f(EngineEnv::new(mock.clone()));
    let eng = Engine::new(clock.clone(), tx, config, entorno);
    H {
        clock,
        mock,
        rx,
        eng,
        log: Vec::new(),
    }
}

pub fn harness(config: Config) -> H {
    harness_con(config, MockBackend::two_monitors())
}

impl H {
    /// Aplica al mock lo que el motor mandó (como haría el trabajador DDC).
    pub fn pump(&mut self) {
        use brillo_core::backend::BrightnessBackend;
        while let Ok(cmd) = self.rx.try_recv() {
            if let Command::Set { id, pct } = &cmd {
                let _ = self.mock.set(id, *pct);
            }
            self.log.push(cmd);
        }
    }

    pub fn send(&mut self, ev: Event) {
        self.eng.handle(ev);
        self.pump();
    }

    /// Manda una petición IPC al motor y devuelve su respuesta.
    pub fn ipc(&mut self, req: IpcRequest) -> IpcResponse {
        let (tx, rx) = channel();
        self.send(Event::Ipc(req, tx));
        rx.try_recv().unwrap()
    }

    /// Avanza el reloj siguiendo cada plazo del motor, sin saltarse ninguno.
    pub fn avanzar(&mut self, d: Duration) {
        use brillo_core::clock::Clock;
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

    /// Brillo actual del monitor simulado.
    pub fn b(&self, mon: &str) -> u8 {
        self.mock.brightness_of(&id(mon)).unwrap()
    }

    /// Valores escritos en el mock para un monitor, en orden.
    pub fn escrituras(&self, mon: &str) -> Vec<u8> {
        self.mock
            .sets()
            .into_iter()
            .filter(|s| s.id == id(mon))
            .map(|s| s.pct)
            .collect()
    }
}
