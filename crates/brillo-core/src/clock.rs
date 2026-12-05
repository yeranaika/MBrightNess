//! Reloj inyectable para que el planificador, el motor y las pruebas no
//! dependan del tiempo real.

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Local};

/// Fuente de la hora local actual.
pub trait Clock {
    /// Hora local actual.
    fn now(&self) -> DateTime<Local>;
}

/// Reloj real del sistema (`chrono::Local::now()`).
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Local> {
        Local::now()
    }
}

/// Reloj falso que solo avanza a mano.
///
/// Los clones comparten la misma hora: se puede entregar un clon al motor y
/// avanzarlo desde la prueba.
#[derive(Clone, Debug)]
pub struct FakeClock {
    now: Arc<Mutex<DateTime<Local>>>,
}

impl FakeClock {
    /// Crea un reloj detenido en `start`.
    pub fn new(start: DateTime<Local>) -> Self {
        FakeClock {
            now: Arc::new(Mutex::new(start)),
        }
    }

    /// Avanza el reloj en `delta` (puede ser negativo).
    pub fn advance(&self, delta: Duration) {
        let mut now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        *now += delta;
    }

    /// Fija el reloj en `instant`.
    pub fn set(&self, instant: DateTime<Local>) {
        let mut now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        *now = instant;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> DateTime<Local> {
        *self.now.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl<C: Clock + ?Sized> Clock for Arc<C> {
    fn now(&self) -> DateTime<Local> {
        (**self).now()
    }
}

impl<C: Clock + ?Sized> Clock for &C {
    fn now(&self) -> DateTime<Local> {
        (**self).now()
    }
}

impl<C: Clock + ?Sized> Clock for Box<C> {
    fn now(&self) -> DateTime<Local> {
        (**self).now()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn inicio() -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 12, 5, 12, 0, 0)
            .single()
            .unwrap()
    }

    #[test]
    fn fake_clock_no_avanza_solo() {
        let reloj = FakeClock::new(inicio());
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(reloj.now(), inicio());
    }

    #[test]
    fn fake_clock_avanza_y_se_fija_a_mano() {
        let reloj = FakeClock::new(inicio());
        reloj.advance(Duration::minutes(90));
        assert_eq!(reloj.now(), inicio() + Duration::minutes(90));
        reloj.advance(Duration::seconds(-30));
        assert_eq!(reloj.now(), inicio() + Duration::seconds(90 * 60 - 30));
        let otra = Local
            .with_ymd_and_hms(2027, 3, 10, 15, 0, 0)
            .single()
            .unwrap();
        reloj.set(otra);
        assert_eq!(reloj.now(), otra);
    }

    #[test]
    fn clones_comparten_la_hora() {
        let reloj = FakeClock::new(inicio());
        let compartido: Arc<dyn Clock + Send + Sync> = Arc::new(reloj.clone());
        reloj.advance(Duration::hours(8));
        assert_eq!(compartido.now(), inicio() + Duration::hours(8));
    }

    #[test]
    fn system_clock_es_coherente() {
        let antes = Local::now();
        let ahora = SystemClock.now();
        assert!(ahora >= antes);
    }
}
