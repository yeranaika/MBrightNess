//! Agrupación de cambios del slider (RF-07): como máximo un envío cada
//! 100 ms por monitor, siempre con el último valor, y el valor final nunca se
//! pierde (se envía al vencer el plazo o al cerrar el panel).

use std::time::{Duration, Instant};

/// Intervalo mínimo entre envíos de un mismo slider (RF-07).
pub const SEND_INTERVAL: Duration = Duration::from_millis(100);

/// Limitador de un solo valor con "último valor gana".
#[derive(Clone, Debug)]
pub struct Throttle {
    interval: Duration,
    last_sent: Option<Instant>,
    pending: Option<u8>,
}

impl Throttle {
    /// Crea un limitador con el intervalo dado.
    pub fn new(interval: Duration) -> Self {
        Throttle {
            interval,
            last_sent: None,
            pending: None,
        }
    }

    fn ready(&self, now: Instant) -> bool {
        match self.last_sent {
            None => true,
            Some(t) => now.saturating_duration_since(t) >= self.interval,
        }
    }

    /// Registra un valor; devuelve `Some(v)` si debe enviarse ya.
    pub fn push(&mut self, now: Instant, value: u8) -> Option<u8> {
        if self.ready(now) {
            self.last_sent = Some(now);
            self.pending = None;
            Some(value)
        } else {
            self.pending = Some(value);
            None
        }
    }

    /// Devuelve el valor pendiente si ya venció el plazo.
    pub fn due(&mut self, now: Instant) -> Option<u8> {
        if self.pending.is_some() && self.ready(now) {
            self.last_sent = Some(now);
            self.pending.take()
        } else {
            None
        }
    }

    /// Devuelve el valor pendiente sin esperar (cierre del panel, soltar el slider).
    pub fn flush(&mut self, now: Instant) -> Option<u8> {
        let v = self.pending.take()?;
        self.last_sent = Some(now);
        Some(v)
    }

    /// Tiempo hasta que venza el valor pendiente, si hay uno.
    pub fn deadline(&self, now: Instant) -> Option<Duration> {
        self.pending?;
        let last = self.last_sent?;
        Some(
            self.interval
                .saturating_sub(now.saturating_duration_since(last)),
        )
    }
}

/// Un [`Throttle`] por fila del panel.
#[derive(Clone, Debug)]
pub struct RowThrottles {
    rows: Vec<Throttle>,
}

impl RowThrottles {
    /// Crea `rows` limitadores con el intervalo de RF-07.
    pub fn new(rows: usize) -> Self {
        RowThrottles {
            rows: vec![Throttle::new(SEND_INTERVAL); rows],
        }
    }

    /// Registra un valor de la fila; `Some(v)` si debe enviarse ya.
    pub fn push(&mut self, now: Instant, row: usize, value: u8) -> Option<u8> {
        self.rows.get_mut(row)?.push(now, value)
    }

    /// Valores pendientes cuyo plazo ya venció, como `(fila, valor)`.
    pub fn due(&mut self, now: Instant) -> Vec<(usize, u8)> {
        self.rows
            .iter_mut()
            .enumerate()
            .filter_map(|(i, t)| Some((i, t.due(now)?)))
            .collect()
    }

    /// Todos los valores pendientes, sin esperar.
    pub fn flush_all(&mut self, now: Instant) -> Vec<(usize, u8)> {
        self.rows
            .iter_mut()
            .enumerate()
            .filter_map(|(i, t)| Some((i, t.flush(now)?)))
            .collect()
    }

    /// Menor tiempo hasta el próximo vencimiento, si hay valores pendientes.
    pub fn next_deadline(&self, now: Instant) -> Option<Duration> {
        self.rows.iter().filter_map(|t| t.deadline(now)).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(base: Instant, n: u64) -> Instant {
        base + Duration::from_millis(n)
    }

    #[test]
    fn primer_valor_sale_de_inmediato() {
        let t0 = Instant::now();
        let mut t = Throttle::new(SEND_INTERVAL);
        assert_eq!(t.push(t0, 10), Some(10));
    }

    #[test]
    fn dentro_del_intervalo_se_guarda_solo_el_ultimo() {
        let t0 = Instant::now();
        let mut t = Throttle::new(SEND_INTERVAL);
        assert_eq!(t.push(t0, 10), Some(10));
        assert_eq!(t.push(ms(t0, 10), 11), None);
        assert_eq!(t.push(ms(t0, 20), 12), None);
        assert_eq!(t.due(ms(t0, 50)), None);
        assert_eq!(t.due(ms(t0, 100)), Some(12));
        assert_eq!(t.due(ms(t0, 200)), None);
    }

    #[test]
    fn deadline_cuenta_el_tiempo_restante() {
        let t0 = Instant::now();
        let mut t = Throttle::new(SEND_INTERVAL);
        assert_eq!(t.deadline(t0), None);
        t.push(t0, 1);
        assert_eq!(t.deadline(t0), None); // nada pendiente
        t.push(ms(t0, 30), 2);
        assert_eq!(t.deadline(ms(t0, 30)), Some(Duration::from_millis(70)));
        assert_eq!(t.deadline(ms(t0, 500)), Some(Duration::ZERO));
    }

    #[test]
    fn flush_entrega_el_valor_final() {
        let t0 = Instant::now();
        let mut t = Throttle::new(SEND_INTERVAL);
        t.push(t0, 1);
        t.push(ms(t0, 5), 77);
        assert_eq!(t.flush(ms(t0, 6)), Some(77));
        assert_eq!(t.flush(ms(t0, 7)), None);
    }

    #[test]
    fn arrastre_de_200_eventos_en_2s_envia_pocos_y_el_ultimo_queda() {
        let t0 = Instant::now();
        let mut rows = RowThrottles::new(1);
        let mut sent: Vec<u8> = Vec::new();
        for i in 0..200u64 {
            let now = ms(t0, i * 10);
            let value = (i % 101) as u8;
            if let Some(v) = rows.push(now, 0, value) {
                sent.push(v);
            }
            sent.extend(rows.due(now).into_iter().map(|(_, v)| v));
        }
        sent.extend(rows.flush_all(ms(t0, 2000)).into_iter().map(|(_, v)| v));
        assert!(sent.len() <= 21, "envíos: {}", sent.len());
        assert_eq!(sent.last().copied(), Some((199 % 101) as u8));
    }

    #[test]
    fn filas_son_independientes() {
        let t0 = Instant::now();
        let mut rows = RowThrottles::new(2);
        assert_eq!(rows.push(t0, 0, 10), Some(10));
        assert_eq!(rows.push(ms(t0, 1), 1, 20), Some(20));
        assert_eq!(rows.push(ms(t0, 2), 0, 11), None);
        assert_eq!(
            rows.next_deadline(ms(t0, 2)),
            Some(Duration::from_millis(98))
        );
        assert_eq!(rows.due(ms(t0, 150)), vec![(0, 11)]);
        assert_eq!(rows.push(t0, 9, 1), None); // fila inexistente
    }
}
