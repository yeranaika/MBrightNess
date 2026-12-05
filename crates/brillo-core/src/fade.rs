//! Fades (transiciones graduales de brillo, RF-12).
//!
//! Un [`Fade`] interpola de forma lineal entre dos porcentajes. Nunca emite
//! más de un paso por cada 1 % de cambio ni más de uno cada 100 ms, así que un
//! fade de 10 minutos de 80 a 40 produce a lo sumo 40 escrituras (y no 6 000).
//!
//! El tiempo lo entrega quien llama (normalmente `Clock::now`), por lo que las
//! pruebas con `FakeClock` son deterministas.

use chrono::{DateTime, Duration, Local};

use crate::model::MonitorId;

/// Separación mínima entre dos escrituras de un mismo fade, en milisegundos.
pub const MIN_STEP_MS: i64 = 100;

/// Transición lineal del brillo de un monitor.
#[derive(Clone, Debug)]
pub struct Fade {
    id: MonitorId,
    from: u8,
    to: u8,
    start: DateTime<Local>,
    duration_ms: i64,
    /// Último valor emitido (al inicio, `from`).
    last_value: u8,
    /// Instante de la última emisión.
    last_emit: DateTime<Local>,
    /// Instante de la última evaluación que no fue frenada por el límite de 100 ms.
    last_poll: DateTime<Local>,
}

impl Fade {
    /// Crea un fade de `from` a `to` (porcentajes, se acotan a 100) que empieza
    /// en `start` y dura `duration_ms`.
    pub fn new(id: MonitorId, from: u8, to: u8, start: DateTime<Local>, duration_ms: u32) -> Self {
        let from = from.min(100);
        Fade {
            id,
            from,
            to: to.min(100),
            start,
            duration_ms: i64::from(duration_ms),
            last_value: from,
            last_emit: start,
            last_poll: start,
        }
    }

    /// Monitor al que pertenece el fade.
    pub fn id(&self) -> &MonitorId {
        &self.id
    }

    /// Valor final del fade.
    pub fn target(&self) -> u8 {
        self.to
    }

    /// Valor que corresponde al instante `now` (lineal, redondeado al entero
    /// más cercano). Antes del inicio vale `from`; desde el final, `to`.
    pub fn value_at(&self, now: DateTime<Local>) -> u8 {
        let elapsed = (now - self.start).num_milliseconds();
        if self.duration_ms <= 0 || elapsed >= self.duration_ms {
            return self.to;
        }
        if elapsed <= 0 {
            return self.from;
        }
        let delta = i64::from(self.to) - i64::from(self.from);
        // Redondeo al más cercano, simétrico para subidas y bajadas.
        let num = delta * elapsed;
        let half = self.duration_ms / 2;
        let step = if num >= 0 {
            (num + half) / self.duration_ms
        } else {
            -((-num + half) / self.duration_ms)
        };
        let value = (i64::from(self.from) + step).clamp(0, 100);
        u8::try_from(value).unwrap_or(self.to)
    }

    /// `true` cuando ya se emitió el valor final.
    pub fn is_done(&self) -> bool {
        self.last_value == self.to
    }

    /// Evalúa el fade en `now`. Devuelve el nuevo porcentaje a escribir, o
    /// `None` si no hay nada que escribir todavía (sin cambio, o menos de
    /// 100 ms desde la última escritura; el valor final nunca se frena).
    pub fn poll(&mut self, now: DateTime<Local>) -> Option<u8> {
        let value = self.value_at(now);
        if value == self.last_value {
            self.last_poll = now;
            return None;
        }
        let throttled = (now - self.last_emit).num_milliseconds() < MIN_STEP_MS;
        if throttled && value != self.to {
            return None;
        }
        self.last_value = value;
        self.last_emit = now;
        self.last_poll = now;
        Some(value)
    }

    /// Separación objetivo entre pasos: el tiempo de 1 % de cambio, con piso
    /// de [`MIN_STEP_MS`].
    fn step_ms(&self) -> i64 {
        let delta = (i64::from(self.to) - i64::from(self.from)).abs().max(1);
        let per_percent = (self.duration_ms + delta - 1) / delta;
        per_percent.max(MIN_STEP_MS)
    }

    /// Próximo instante en que conviene volver a evaluar el fade, o `None` si
    /// ya terminó.
    pub fn next_wake(&self) -> Option<DateTime<Local>> {
        if self.is_done() {
            return None;
        }
        let end = self.start + Duration::milliseconds(self.duration_ms.max(0));
        let by_step = self.last_poll + Duration::milliseconds(self.step_ms());
        let by_throttle = self.last_emit + Duration::milliseconds(MIN_STEP_MS);
        Some(by_step.max(by_throttle).min(end.max(by_throttle)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t0() -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 12, 5, 12, 0, 0)
            .single()
            .unwrap_or_else(Local::now)
    }

    fn id() -> MonitorId {
        MonitorId("SAM-7123-DP1".into())
    }

    /// Recorre el fade siguiendo `next_wake` y devuelve (instante, valor) de cada escritura.
    fn recorrer(mut fade: Fade) -> Vec<(DateTime<Local>, u8)> {
        let mut out = Vec::new();
        let mut guard = 0;
        while let Some(t) = fade.next_wake() {
            if let Some(v) = fade.poll(t) {
                out.push((t, v));
            }
            guard += 1;
            assert!(guard < 100_000, "el fade no termina");
        }
        out
    }

    #[test]
    fn valor_interpola_linealmente() {
        let f = Fade::new(id(), 0, 100, t0(), 1000);
        assert_eq!(f.value_at(t0() - Duration::milliseconds(50)), 0);
        assert_eq!(f.value_at(t0()), 0);
        assert_eq!(f.value_at(t0() + Duration::milliseconds(250)), 25);
        assert_eq!(f.value_at(t0() + Duration::milliseconds(500)), 50);
        assert_eq!(f.value_at(t0() + Duration::milliseconds(1000)), 100);
        assert_eq!(f.value_at(t0() + Duration::hours(1)), 100);
    }

    #[test]
    fn valor_bajando() {
        let f = Fade::new(id(), 80, 40, t0(), 40_000);
        assert_eq!(f.value_at(t0() + Duration::seconds(10)), 70);
        assert_eq!(f.value_at(t0() + Duration::seconds(40)), 40);
    }

    #[test]
    fn fade_0_a_100_en_1s_hace_a_lo_sumo_11_escrituras_y_termina_en_100() {
        let escrituras = recorrer(Fade::new(id(), 0, 100, t0(), 1000));
        assert!(escrituras.len() <= 11, "{} escrituras", escrituras.len());
        assert_eq!(escrituras.last().map(|e| e.1), Some(100));
        for par in escrituras.windows(2) {
            assert!((par[1].0 - par[0].0).num_milliseconds() >= MIN_STEP_MS);
            assert!(par[1].1 > par[0].1);
        }
    }

    #[test]
    fn fade_de_10_min_de_80_a_40_hace_a_lo_sumo_41_escrituras() {
        let escrituras = recorrer(Fade::new(id(), 80, 40, t0(), 600_000));
        assert!(escrituras.len() <= 41, "{} escrituras", escrituras.len());
        assert_eq!(escrituras.last().map(|e| e.1), Some(40));
        // Un paso por cada 1 % de cambio, como máximo.
        for par in escrituras.windows(2) {
            assert!(par[0].1.abs_diff(par[1].1) >= 1);
        }
    }

    #[test]
    fn no_escribe_mas_de_una_vez_cada_100_ms() {
        let mut f = Fade::new(id(), 0, 100, t0(), 1000);
        assert_eq!(f.poll(t0() + Duration::milliseconds(100)), Some(10));
        // 30 ms después ya cambió el valor, pero se frena.
        assert_eq!(f.poll(t0() + Duration::milliseconds(130)), None);
        assert_eq!(f.poll(t0() + Duration::milliseconds(200)), Some(20));
    }

    #[test]
    fn el_valor_final_no_se_frena() {
        let mut f = Fade::new(id(), 0, 100, t0(), 1000);
        assert_eq!(f.poll(t0() + Duration::milliseconds(950)), Some(95));
        assert_eq!(f.poll(t0() + Duration::milliseconds(1000)), Some(100));
        assert!(f.is_done());
        assert_eq!(f.next_wake(), None);
    }

    #[test]
    fn evaluar_tarde_salta_directo_al_valor_actual() {
        let mut f = Fade::new(id(), 0, 100, t0(), 1000);
        assert_eq!(f.poll(t0() + Duration::seconds(30)), Some(100));
        assert!(f.is_done());
    }

    #[test]
    fn sin_cambio_no_hay_escritura_ni_espera_en_el_pasado() {
        let mut f = Fade::new(id(), 50, 51, t0(), 600_000);
        let t = t0() + Duration::milliseconds(100);
        assert_eq!(f.poll(t), None);
        let sig = f.next_wake();
        assert!(sig.is_some_and(|s| s > t));
    }

    #[test]
    fn duracion_cero_o_mismo_valor() {
        let f = Fade::new(id(), 30, 90, t0(), 0);
        assert_eq!(f.value_at(t0()), 90);
        let g = Fade::new(id(), 40, 40, t0(), 5000);
        assert!(g.is_done());
        assert_eq!(g.next_wake(), None);
    }

    #[test]
    fn valores_se_acotan_a_100() {
        let f = Fade::new(id(), 200, 250, t0(), 1000);
        assert_eq!(f.target(), 100);
        assert_eq!(f.value_at(t0()), 100);
    }
}
