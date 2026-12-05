//! Amanecer y atardecer con el algoritmo NOAA (Solar Calculator), sin red.
//!
//! Implementa las ecuaciones de la hoja de cálculo de la NOAA
//! (<https://gml.noaa.gov/grad/solcalc/calcdetails.html>) con una segunda
//! pasada que reevalúa la posición del sol a la hora estimada del evento. El
//! cálculo es independiente de la zona horaria: devuelve instantes en UTC.

use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};

use crate::model::SunKind;

/// Latitud de Santiago de Chile (grados, norte positivo).
pub const SANTIAGO_LAT: f64 = -33.4489;
/// Longitud de Santiago de Chile (grados, este positivo).
pub const SANTIAGO_LON: f64 = -70.6693;

/// Zenit oficial del amanecer/atardecer: 90° 50′ (refracción + radio solar).
const ZENIT_OFICIAL: f64 = 90.833;

/// Días entre el 0001-01-01 (CE día 1) y 1970-01-01.
const DIAS_CE_A_UNIX: i64 = 719_163;

/// Instante del amanecer o atardecer del día civil `fecha` en (`lat`, `lon`).
///
/// `lat` en grados con norte positivo y `lon` en grados con este positivo.
/// La fecha se interpreta como día UTC del algoritmo NOAA, lo que coincide con
/// el día local para longitudes de América. Devuelve `None` si ese día no hay
/// evento (sol de medianoche o noche polar) o si la fecha no es representable.
pub fn sun_event(fecha: NaiveDate, kind: SunKind, lat: f64, lon: f64) -> Option<DateTime<Utc>> {
    let dias_unix = i64::from(fecha.num_days_from_ce()) - DIAS_CE_A_UNIX;
    // Día juliano a las 00:00 UTC.
    let jd = 2_440_587.5 + dias_unix as f64;
    let amanecer = kind == SunKind::Sunrise;

    // Primera pasada con el sol a medianoche UTC; segunda a la hora estimada.
    let primera = minutos_utc(amanecer, jd, lat, lon)?;
    let minutos = minutos_utc(amanecer, jd + primera / 1440.0, lat, lon)?;

    let medianoche = Utc.from_utc_datetime(&fecha.and_hms_opt(0, 0, 0)?);
    let milisegundos = (minutos * 60_000.0).round();
    if !milisegundos.is_finite() {
        return None;
    }
    medianoche.checked_add_signed(Duration::milliseconds(milisegundos as i64))
}

/// Amanecer o atardecer de Santiago de Chile para el día civil `fecha`.
pub fn santiago(fecha: NaiveDate, kind: SunKind) -> Option<DateTime<Utc>> {
    sun_event(fecha, kind, SANTIAGO_LAT, SANTIAGO_LON)
}

/// Minutos desde las 00:00 UTC del día (puede salir de 0..1440) del evento
/// evaluando la posición solar en el día juliano `jd`.
fn minutos_utc(amanecer: bool, jd: f64, lat: f64, lon: f64) -> Option<f64> {
    let t = (jd - 2_451_545.0) / 36_525.0;
    let ecuacion_tiempo = ecuacion_del_tiempo(t);
    let declinacion = declinacion_solar(t);
    let mut angulo = angulo_horario(lat, declinacion)?;
    if !amanecer {
        angulo = -angulo;
    }
    let delta = lon + angulo.to_degrees();
    Some(720.0 - 4.0 * delta - ecuacion_tiempo)
}

fn long_media_sol(t: f64) -> f64 {
    (280.46646 + t * (36000.76983 + t * 0.0003032)).rem_euclid(360.0)
}

fn anomalia_media_sol(t: f64) -> f64 {
    357.52911 + t * (35999.05029 - 0.0001537 * t)
}

fn excentricidad_orbita(t: f64) -> f64 {
    0.016708634 - t * (0.000042037 + 0.0000001267 * t)
}

fn ecuacion_del_centro(t: f64) -> f64 {
    let m = anomalia_media_sol(t).to_radians();
    m.sin() * (1.914602 - t * (0.004817 + 0.000014 * t))
        + (2.0 * m).sin() * (0.019993 - 0.000101 * t)
        + (3.0 * m).sin() * 0.000289
}

fn longitud_aparente(t: f64) -> f64 {
    let verdadera = long_media_sol(t) + ecuacion_del_centro(t);
    let omega = 125.04 - 1934.136 * t;
    verdadera - 0.00569 - 0.00478 * omega.to_radians().sin()
}

fn oblicuidad_corregida(t: f64) -> f64 {
    let segundos = 21.448 - t * (46.815 + t * (0.00059 - t * 0.001813));
    let media = 23.0 + (26.0 + segundos / 60.0) / 60.0;
    let omega = 125.04 - 1934.136 * t;
    media + 0.00256 * omega.to_radians().cos()
}

/// Declinación solar en radianes.
fn declinacion_solar(t: f64) -> f64 {
    let e = oblicuidad_corregida(t).to_radians();
    let lambda = longitud_aparente(t).to_radians();
    (e.sin() * lambda.sin()).asin()
}

/// Ecuación del tiempo en minutos.
fn ecuacion_del_tiempo(t: f64) -> f64 {
    let epsilon = oblicuidad_corregida(t).to_radians();
    let l0 = long_media_sol(t).to_radians();
    let e = excentricidad_orbita(t);
    let m = anomalia_media_sol(t).to_radians();
    let y = (epsilon / 2.0).tan().powi(2);
    let eq = y * (2.0 * l0).sin() - 2.0 * e * m.sin() + 4.0 * e * y * m.sin() * (2.0 * l0).cos()
        - 0.5 * y * y * (4.0 * l0).sin()
        - 1.25 * e * e * (2.0 * m).sin();
    eq.to_degrees() * 4.0
}

/// Ángulo horario del amanecer en radianes (positivo); `None` si no hay evento.
fn angulo_horario(lat: f64, declinacion: f64) -> Option<f64> {
    let lat = lat.to_radians();
    let arg = ZENIT_OFICIAL.to_radians().cos() / (lat.cos() * declinacion.cos())
        - lat.tan() * declinacion.tan();
    if arg.is_finite() && (-1.0..=1.0).contains(&arg) {
        Some(arg.acos())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveTime, Offset};
    use chrono_tz::America::Santiago;

    /// Valores de referencia independientes: <https://api.sunrise-sunset.org/json>
    /// (lat -33.4489, lon -70.6693), horas UTC convertidas a hora de Santiago.
    /// (fecha, amanecer, atardecer, desfase UTC en horas)
    const REFERENCIA: [(&str, &str, &str, i64); 3] = [
        // UTC-4 (hora estándar)
        ("2026-06-21", "07:46:30", "17:42:35", -4),
        // UTC-3 (horario de verano)
        ("2026-12-21", "06:29:36", "20:52:04", -3),
        // UTC-3 (horario de verano)
        ("2027-03-21", "07:46:39", "19:53:02", -3),
    ];

    fn hora(s: &str) -> NaiveTime {
        NaiveTime::parse_from_str(s, "%H:%M:%S").expect("hora de prueba válida")
    }

    fn minutos_de_diferencia(
        fecha: NaiveDate,
        kind: SunKind,
        esperado: &str,
        offset_h: i64,
    ) -> f64 {
        let obtenido = santiago(fecha, kind).expect("hay evento en Santiago");
        let local = obtenido.with_timezone(&Santiago);
        // El desfase de la tabla debe coincidir con el de chrono-tz.
        assert_eq!(
            local.offset().fix().local_minus_utc(),
            (offset_h * 3600) as i32,
            "offset UTC de {fecha}"
        );
        let esperado = fecha.and_time(hora(esperado));
        let dif = local.naive_local() - esperado;
        dif.num_milliseconds().abs() as f64 / 60_000.0
    }

    #[test]
    fn santiago_coincide_con_tabla_de_referencia_dentro_de_2_minutos() {
        for (fecha, amanecer, atardecer, off) in REFERENCIA {
            let fecha = NaiveDate::parse_from_str(fecha, "%Y-%m-%d").expect("fecha válida");
            let da = minutos_de_diferencia(fecha, SunKind::Sunrise, amanecer, off);
            let dt = minutos_de_diferencia(fecha, SunKind::Sunset, atardecer, off);
            assert!(da <= 2.0, "amanecer {fecha}: diferencia {da:.2} min");
            assert!(dt <= 2.0, "atardecer {fecha}: diferencia {dt:.2} min");
        }
    }

    #[test]
    fn amanecer_es_antes_que_atardecer() {
        let fecha = NaiveDate::from_ymd_opt(2026, 9, 1).expect("fecha válida");
        let a = santiago(fecha, SunKind::Sunrise).expect("amanecer");
        let t = santiago(fecha, SunKind::Sunset).expect("atardecer");
        assert!(a < t);
    }

    #[test]
    fn noche_polar_no_tiene_amanecer() {
        let fecha = NaiveDate::from_ymd_opt(2026, 12, 21).expect("fecha válida");
        assert!(sun_event(fecha, SunKind::Sunrise, 89.0, 0.0).is_none());
        let junio = NaiveDate::from_ymd_opt(2026, 6, 21).expect("fecha válida");
        assert!(sun_event(junio, SunKind::Sunrise, -89.0, 0.0).is_none());
    }
}
