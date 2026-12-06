//! Lógica pura del reloj digital HH:MM del formulario "Nueva regla" (T17).
//!
//! La hora se guarda como minutos desde las 00:00 (siempre múltiplo de 5 y
//! menor que 24 h), así las flechas ↑/↓ envuelven solas: `23:55 + 5 min` es
//! `00:00` y `00:00 − 5 min` es `23:55`. La hora se mueve de a 1 h y el minuto
//! de a 5 min. Lo escrito a mano (doble clic en un dígito) se redondea al
//! múltiplo de 5 más cercano dentro de la misma hora.

/// Paso de los minutos con las flechas.
pub const MINUTE_STEP: u16 = 5;
const DAY: u16 = 24 * 60;

/// Hora del día con minutos múltiplo de 5.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockTime(u16);

impl ClockTime {
    /// Construye `hora:minuto`; `None` si pasa de 23:59. El minuto se redondea
    /// al múltiplo de 5 más cercano sin cambiar de hora (58 → 55).
    pub fn new(hour: u16, minute: u16) -> Option<Self> {
        if hour > 23 || minute > 59 {
            return None;
        }
        Some(ClockTime(hour * 60 + round_minute(minute)))
    }

    /// Parsea `H:MM` o `HH:MM`.
    pub fn parse(text: &str) -> Option<Self> {
        let (h, m) = text.trim().split_once(':')?;
        Self::new(digits(h)?, digits(m)?)
    }

    /// Hora, 0–23.
    pub fn hour(self) -> u16 {
        self.0 / 60
    }

    /// Minuto, 0–55 en pasos de 5.
    pub fn minute(self) -> u16 {
        self.0 % 60
    }

    /// Hora +1 (23 → 0); el minuto no cambia.
    pub fn hour_up(self) -> Self {
        self.shift(60)
    }

    /// Hora −1 (0 → 23); el minuto no cambia.
    pub fn hour_down(self) -> Self {
        self.shift(-60)
    }

    /// Minuto +5, con acarreo a la hora (10:55 → 11:00, 23:55 → 00:00).
    pub fn minute_up(self) -> Self {
        self.shift(i32::from(MINUTE_STEP))
    }

    /// Minuto −5, con préstamo de la hora (11:00 → 10:55, 00:00 → 23:55).
    pub fn minute_down(self) -> Self {
        self.shift(-i32::from(MINUTE_STEP))
    }

    /// Cambia solo la hora con el texto escrito (`None` si no es 0–23).
    pub fn with_hour_text(self, text: &str) -> Option<Self> {
        Self::new(digits(text)?, self.minute())
    }

    /// Cambia solo el minuto con el texto escrito (`None` si no es 0–59);
    /// se redondea a múltiplo de 5.
    pub fn with_minute_text(self, text: &str) -> Option<Self> {
        Self::new(self.hour(), digits(text)?)
    }

    /// `HH` con dos dígitos.
    pub fn hour_text(self) -> String {
        format!("{:02}", self.hour())
    }

    /// `MM` con dos dígitos.
    pub fn minute_text(self) -> String {
        format!("{:02}", self.minute())
    }

    /// `HH:MM`, el formato que espera el formulario.
    pub fn text(self) -> String {
        format!("{:02}:{:02}", self.hour(), self.minute())
    }

    fn shift(self, minutes: i32) -> Self {
        let day = i32::from(DAY);
        let total = (i32::from(self.0) + minutes).rem_euclid(day);
        // `rem_euclid` deja el valor en 0..1440: cabe en u16.
        ClockTime(u16::try_from(total).unwrap_or(0))
    }
}

/// Minuto al múltiplo de 5 más cercano, sin pasar de 55.
fn round_minute(m: u16) -> u16 {
    (((m + MINUTE_STEP / 2) / MINUTE_STEP) * MINUTE_STEP).min(60 - MINUTE_STEP)
}

/// 1 o 2 dígitos ASCII → número.
fn digits(s: &str) -> Option<u16> {
    let s = s.trim();
    if s.is_empty() || s.len() > 2 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(h: u16, m: u16) -> ClockTime {
        ClockTime::new(h, m).expect("hora válida")
    }

    #[test]
    fn la_hora_sube_y_baja_de_a_una_y_envuelve() {
        assert_eq!(t(10, 30).hour_up(), t(11, 30));
        assert_eq!(t(10, 30).hour_down(), t(9, 30));
        assert_eq!(t(23, 15).hour_up(), t(0, 15));
        assert_eq!(t(0, 15).hour_down(), t(23, 15));
    }

    #[test]
    fn el_minuto_va_de_a_cinco_con_acarreo() {
        assert_eq!(t(10, 0).minute_up(), t(10, 5));
        assert_eq!(t(10, 55).minute_up(), t(11, 0));
        assert_eq!(t(10, 0).minute_down(), t(9, 55));
        assert_eq!(t(10, 5).minute_down(), t(10, 0));
    }

    #[test]
    fn limites_0000_y_2359_con_envoltura() {
        assert_eq!(t(23, 55).minute_up(), t(0, 0));
        assert_eq!(t(0, 0).minute_down(), t(23, 55));
        assert_eq!(t(0, 0).minute_down().text(), "23:55");
        assert_eq!(t(23, 55).minute_up().text(), "00:00");
        // Dar una vuelta completa vuelve al inicio.
        let mut x = t(7, 20);
        for _ in 0..(24 * 60 / 5) {
            x = x.minute_up();
        }
        assert_eq!(x, t(7, 20));
        let mut x = t(7, 20);
        for _ in 0..24 {
            x = x.hour_up();
        }
        assert_eq!(x, t(7, 20));
    }

    #[test]
    fn el_minuto_siempre_es_multiplo_de_cinco() {
        let mut x = t(0, 0);
        for _ in 0..600 {
            x = x.minute_up();
            assert_eq!(x.minute() % 5, 0);
            x = x.hour_up();
            assert_eq!(x.minute() % 5, 0);
            assert!(x.hour() < 24 && x.minute() < 60);
        }
    }

    #[test]
    fn redondea_a_multiplos_de_cinco_sin_cambiar_de_hora() {
        for (entrada, salida) in [
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 5),
            (7, 5),
            (8, 10),
            (52, 50),
            (53, 55),
            (57, 55),
            (58, 55),
            (59, 55),
        ] {
            assert_eq!(t(9, entrada).minute(), salida, "{entrada}");
            assert_eq!(t(9, entrada).hour(), 9);
        }
    }

    #[test]
    fn fuera_de_rango_no_se_construye() {
        assert!(ClockTime::new(24, 0).is_none());
        assert!(ClockTime::new(0, 60).is_none());
        assert!(ClockTime::new(99, 99).is_none());
    }

    #[test]
    fn parsea_y_formatea_hhmm() {
        assert_eq!(ClockTime::parse("22:00"), Some(t(22, 0)));
        assert_eq!(ClockTime::parse(" 6:05 "), Some(t(6, 5)));
        assert_eq!(ClockTime::parse("06:07"), Some(t(6, 5)));
        assert_eq!(ClockTime::parse("23:59"), Some(t(23, 55)));
        for malo in [
            "", "22", "24:00", "12:60", "ab:cd", "-1:00", "1:2:3", "123:00",
        ] {
            assert!(ClockTime::parse(malo).is_none(), "{malo}");
        }
        assert_eq!(t(6, 5).text(), "06:05");
        assert_eq!(t(6, 5).hour_text(), "06");
        assert_eq!(t(6, 5).minute_text(), "05");
    }

    #[test]
    fn escribir_un_digito_cambia_solo_esa_parte() {
        let x = t(10, 30);
        assert_eq!(x.with_hour_text("7"), Some(t(7, 30)));
        assert_eq!(x.with_hour_text("23"), Some(t(23, 30)));
        assert_eq!(x.with_hour_text("24"), None);
        assert_eq!(x.with_hour_text("x"), None);
        assert_eq!(x.with_hour_text(""), None);
        assert_eq!(x.with_minute_text("45"), Some(t(10, 45)));
        assert_eq!(x.with_minute_text("47"), Some(t(10, 45)));
        assert_eq!(x.with_minute_text("59"), Some(t(10, 55)));
        assert_eq!(x.with_minute_text("60"), None);
        assert_eq!(x.with_minute_text("-5"), None);
    }
}
