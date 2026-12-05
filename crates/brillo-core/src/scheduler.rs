//! Planificador de reglas de estado (RF-09, semántica 1, 5 y 6).
//!
//! Solo considera las reglas de estado habilitadas: [`Trigger::Time`] y
//! [`Trigger::Sun`]. Las de evento, de app y de atajo las resuelve el motor.
//!
//! Las funciones son genéricas en la zona horaria para que las pruebas fijen
//! fechas con `chrono-tz`; la app las usa con [`chrono::Local`], es decir, la
//! hora local del sistema (America/Santiago incluido su horario de verano).
//! El sol se calcula para Santiago de Chile (ver [`crate::sun`]).
//!
//! Reglas de horario de verano (semántica 6): si una hora no existe ese día
//! (adelanto de septiembre), la regla corre en el primer instante válido
//! después; si una hora se repite (atraso de abril), corre una sola vez, en
//! su primera ocurrencia.

use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, TimeZone};

use crate::model::{DaySet, Rule, SunKind, Trigger};
use crate::sun::{self, SANTIAGO_LAT, SANTIAGO_LON};

/// Días hacia atrás en que se busca la última regla válida (semántica 1).
const DIAS_ATRAS: i64 = 7;
/// Días hacia adelante en que se busca la próxima ocurrencia (cubre una regla
/// que solo aplica un día de la semana, con margen para los desfases solares).
const DIAS_ADELANTE: i64 = 8;

/// Una ocurrencia concreta de una regla de estado en un día.
struct Ocurrencia<Tz: TimeZone> {
    /// Índice de la regla en la lista (desempate final: gana la última).
    indice: usize,
    /// Instante real en que corre.
    instante: DateTime<Tz>,
    /// Hora local nominal (antes de saltar un hueco de horario de verano).
    nominal: NaiveDateTime,
    /// Especificidad: (menos días = más específica, hora fija sobre sol).
    especificidad: (u32, u8),
}

/// Regla de estado vigente en `ahora` (semántica 1).
///
/// Rige la última regla cuya hora ya pasó hoy, respetando `dias`. Si ninguna
/// pasó hoy, la última válida de los 7 días anteriores. Si dos coinciden en el
/// mismo instante gana la más específica (menos días; hora fija sobre sol) y,
/// a igualdad, la que está después en la lista. Devuelve `None` si no hay
/// ninguna regla de estado habilitada con ocurrencias en ese período.
pub fn vigente<Tz: TimeZone>(reglas: &[Rule], ahora: DateTime<Tz>) -> Option<&Rule> {
    vigente_en(reglas, ahora, SANTIAGO_LAT, SANTIAGO_LON)
}

/// Próximo instante estrictamente posterior a `ahora` en que corre una regla
/// de estado habilitada, o `None` si no hay ninguna. Nunca devuelve una hora
/// pasada ni igual a `ahora`.
pub fn proximo<Tz: TimeZone>(reglas: &[Rule], ahora: DateTime<Tz>) -> Option<DateTime<Tz>> {
    proximo_en(reglas, ahora, SANTIAGO_LAT, SANTIAGO_LON)
}

fn vigente_en<Tz: TimeZone>(
    reglas: &[Rule],
    ahora: DateTime<Tz>,
    lat: f64,
    lon: f64,
) -> Option<&Rule> {
    ocurrencias(reglas, &ahora, -DIAS_ATRAS, 1, lat, lon)
        .into_iter()
        .filter(|o| o.instante <= ahora)
        .max_by(|a, b| {
            (&a.instante, a.especificidad, a.nominal, a.indice).cmp(&(
                &b.instante,
                b.especificidad,
                b.nominal,
                b.indice,
            ))
        })
        .and_then(|o| reglas.get(o.indice))
}

fn proximo_en<Tz: TimeZone>(
    reglas: &[Rule],
    ahora: DateTime<Tz>,
    lat: f64,
    lon: f64,
) -> Option<DateTime<Tz>> {
    ocurrencias(reglas, &ahora, -1, DIAS_ADELANTE, lat, lon)
        .into_iter()
        .map(|o| o.instante)
        .filter(|i| *i > ahora)
        .min()
}

/// Todas las ocurrencias de las reglas de estado habilitadas para los días
/// civiles `hoy + desde ..= hoy + hasta`.
fn ocurrencias<Tz: TimeZone>(
    reglas: &[Rule],
    ahora: &DateTime<Tz>,
    desde: i64,
    hasta: i64,
    lat: f64,
    lon: f64,
) -> Vec<Ocurrencia<Tz>> {
    let tz = ahora.timezone();
    let hoy = ahora.date_naive();
    let mut salida = Vec::new();
    for k in desde..=hasta {
        let Some(dia) = hoy.checked_add_signed(Duration::days(k)) else {
            continue;
        };
        for (indice, regla) in reglas.iter().enumerate() {
            if !regla.enabled {
                continue;
            }
            if let Some(o) = ocurrencia(&tz, regla, indice, dia, lat, lon) {
                salida.push(o);
            }
        }
    }
    salida
}

/// Ocurrencia de `regla` el día civil `dia`, si es de estado y aplica ese día.
fn ocurrencia<Tz: TimeZone>(
    tz: &Tz,
    regla: &Rule,
    indice: usize,
    dia: NaiveDate,
    lat: f64,
    lon: f64,
) -> Option<Ocurrencia<Tz>> {
    match &regla.trigger {
        Trigger::Time { at, days } if days.contains(dia.weekday()) => {
            let nominal = dia.and_time(*at);
            Some(Ocurrencia {
                indice,
                instante: resolver_local(tz, nominal)?,
                nominal,
                especificidad: (especificidad(*days), 1),
            })
        }
        Trigger::Sun {
            kind,
            offset_min,
            days,
        } if days.contains(dia.weekday()) => {
            let instante = instante_solar(tz, dia, *kind, *offset_min, lat, lon)?;
            Some(Ocurrencia {
                indice,
                nominal: instante.naive_local(),
                instante,
                especificidad: (especificidad(*days), 0),
            })
        }
        _ => None,
    }
}

/// Menos días en el conjunto = valor más alto = más específica.
fn especificidad(days: DaySet) -> u32 {
    7 - (days.0 & DaySet::ALL.0).count_ones()
}

/// Instante del evento solar del día `dia` más su desfase, en la zona `tz`.
fn instante_solar<Tz: TimeZone>(
    tz: &Tz,
    dia: NaiveDate,
    kind: SunKind,
    offset_min: i32,
    lat: f64,
    lon: f64,
) -> Option<DateTime<Tz>> {
    let evento = sun::sun_event(dia, kind, lat, lon)?;
    let con_desfase = evento.checked_add_signed(Duration::minutes(i64::from(offset_min)))?;
    Some(con_desfase.with_timezone(tz))
}

/// Resuelve una hora local a un instante real (semántica 6).
///
/// - Existe una vez: ese instante.
/// - Se repite (atraso de hora): la primera ocurrencia.
/// - No existe (adelanto de hora): el primer minuto válido posterior.
fn resolver_local<Tz: TimeZone>(tz: &Tz, nominal: NaiveDateTime) -> Option<DateTime<Tz>> {
    match tz.from_local_datetime(&nominal) {
        LocalResult::Single(t) => Some(t),
        LocalResult::Ambiguous(a, b) => Some(a.min(b)),
        LocalResult::None => (1..=24 * 60).find_map(|minutos| {
            let candidato = nominal.checked_add_signed(Duration::minutes(minutos))?;
            match tz.from_local_datetime(&candidato) {
                LocalResult::Single(t) => Some(t),
                LocalResult::Ambiguous(a, b) => Some(a.min(b)),
                LocalResult::None => None,
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Action, Level, Target};
    use chrono::{Local, NaiveTime, Utc, Weekday};
    use chrono_tz::America::Santiago;
    use chrono_tz::Tz;

    fn stgo(y: i32, mes: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Tz> {
        Santiago
            .with_ymd_and_hms(y, mes, d, h, mi, s)
            .earliest()
            .expect("hora local válida en Santiago")
    }

    fn accion(pct: u8) -> Vec<Action> {
        vec![Action {
            target: Target::All,
            level: Level::Abs(pct),
            fade_ms: 0,
        }]
    }

    fn regla_hora(nombre: &str, h: u32, m: u32, days: DaySet) -> Rule {
        Rule {
            name: nombre.into(),
            trigger: Trigger::Time {
                at: NaiveTime::from_hms_opt(h, m, 0).expect("hora válida"),
                days,
            },
            actions: accion(50),
            run: None,
            enabled: true,
        }
    }

    fn regla_sol(nombre: &str, kind: SunKind, offset_min: i32, days: DaySet) -> Rule {
        Rule {
            name: nombre.into(),
            trigger: Trigger::Sun {
                kind,
                offset_min,
                days,
            },
            actions: accion(50),
            run: None,
            enabled: true,
        }
    }

    fn nombre(r: Option<&Rule>) -> Option<&str> {
        r.map(|r| r.name.as_str())
    }

    fn minutos_entre(a: DateTime<Tz>, b: DateTime<Tz>) -> f64 {
        (a - b).num_milliseconds().abs() as f64 / 60_000.0
    }

    #[test]
    fn sin_reglas_no_hay_vigente_ni_proximo() {
        let ahora = stgo(2026, 6, 10, 12, 0, 0);
        assert!(vigente(&[], ahora).is_none());
        assert!(proximo(&[], ahora).is_none());
    }

    #[test]
    fn funciona_con_la_hora_local_del_sistema() {
        let reglas = [regla_hora("a", 7, 30, DaySet::ALL)];
        let ahora = Local::now();
        assert_eq!(nombre(vigente(&reglas, ahora)), Some("a"));
        let sig = proximo(&reglas, ahora).expect("hay próxima");
        assert!(sig > ahora);
    }

    #[test]
    fn vigente_a_las_0005_es_la_ultima_del_dia_anterior() {
        let reglas = [
            regla_hora("manana", 7, 30, DaySet::ALL),
            regla_hora("noche", 22, 30, DaySet::ALL),
        ];
        let ahora = stgo(2026, 6, 10, 0, 5, 0);
        assert_eq!(nombre(vigente(&reglas, ahora)), Some("noche"));
    }

    #[test]
    fn rige_la_ultima_cuya_hora_ya_paso_hoy() {
        let reglas = [
            regla_hora("noche", 22, 30, DaySet::ALL),
            regla_hora("manana", 7, 30, DaySet::ALL),
        ];
        let ahora = stgo(2026, 6, 10, 12, 0, 0);
        assert_eq!(nombre(vigente(&reglas, ahora)), Some("manana"));
        let ahora = stgo(2026, 6, 10, 7, 30, 0);
        assert_eq!(nombre(vigente(&reglas, ahora)), Some("manana"));
        let ahora = stgo(2026, 6, 10, 7, 29, 59);
        assert_eq!(nombre(vigente(&reglas, ahora)), Some("noche"));
    }

    #[test]
    fn lun_vie_evaluada_domingo_cae_en_la_del_viernes() {
        let reglas = [regla_hora("manana", 7, 30, DaySet::WEEKDAYS)];
        // 2026-06-14 es domingo, 2026-06-13 sábado, 2026-06-12 viernes.
        let domingo = stgo(2026, 6, 14, 12, 0, 0);
        assert_eq!(domingo.weekday(), Weekday::Sun);
        assert_eq!(nombre(vigente(&reglas, domingo)), Some("manana"));
        let sabado = stgo(2026, 6, 13, 12, 0, 0);
        assert_eq!(sabado.weekday(), Weekday::Sat);
        assert_eq!(nombre(vigente(&reglas, sabado)), Some("manana"));
    }

    #[test]
    fn lun_vie_domingo_compite_con_la_del_viernes_por_ser_la_ultima() {
        let reglas = [
            regla_hora("semana", 22, 30, DaySet::WEEKDAYS),
            regla_hora("finde", 9, 0, DaySet::WEEKEND),
        ];
        // Sábado 08:00: aún no corre "finde"; vigente = viernes 22:30.
        assert_eq!(
            nombre(vigente(&reglas, stgo(2026, 6, 13, 8, 0, 0))),
            Some("semana")
        );
        // Domingo 08:00: la última es "finde" del sábado.
        assert_eq!(
            nombre(vigente(&reglas, stgo(2026, 6, 14, 8, 0, 0))),
            Some("finde")
        );
        // Lunes 00:30: "finde" del domingo.
        assert_eq!(
            nombre(vigente(&reglas, stgo(2026, 6, 15, 0, 30, 0))),
            Some("finde")
        );
    }

    #[test]
    fn regla_que_solo_aplica_hace_mas_de_7_dias_no_rige() {
        // Solo los lunes: el domingo 21 tiene el lunes 15 dentro de los 7 días...
        let reglas = [regla_hora("lunes", 8, 0, DaySet::NONE.with(Weekday::Mon))];
        assert!(vigente(&reglas, stgo(2026, 6, 21, 12, 0, 0)).is_some());
        // ...y una regla sin días nunca rige ni se programa.
        let nunca = [regla_hora("nunca", 8, 0, DaySet::NONE)];
        assert!(vigente(&nunca, stgo(2026, 6, 21, 12, 0, 0)).is_none());
        assert!(proximo(&nunca, stgo(2026, 6, 21, 12, 0, 0)).is_none());
    }

    #[test]
    fn misma_hora_gana_la_mas_especifica() {
        let reglas = [
            regla_hora("semana", 8, 0, DaySet::WEEKDAYS),
            regla_hora("todos", 8, 0, DaySet::ALL),
        ];
        // Miércoles 09:00: ambas coinciden; gana lun-vie aunque esté antes.
        assert_eq!(
            nombre(vigente(&reglas, stgo(2026, 6, 10, 9, 0, 0))),
            Some("semana")
        );
        // Sábado 09:00: solo "todos" aplica.
        assert_eq!(
            nombre(vigente(&reglas, stgo(2026, 6, 13, 9, 0, 0))),
            Some("todos")
        );
    }

    #[test]
    fn misma_hora_y_mismos_dias_gana_hora_fija_sobre_sol_y_luego_la_ultima() {
        let a = regla_hora("a", 8, 0, DaySet::ALL);
        let b = regla_hora("b", 8, 0, DaySet::ALL);
        let ahora = stgo(2026, 6, 10, 9, 0, 0);
        assert_eq!(nombre(vigente(&[a.clone(), b.clone()], ahora)), Some("b"));
        assert_eq!(nombre(vigente(&[b, a], ahora)), Some("a"));
    }

    #[test]
    fn reglas_deshabilitadas_y_de_evento_se_ignoran() {
        let mut off = regla_hora("off", 7, 0, DaySet::ALL);
        off.enabled = false;
        let mut inicio = regla_hora("inicio", 7, 0, DaySet::ALL);
        inicio.trigger = Trigger::Startup;
        let mut app = regla_hora("app", 7, 0, DaySet::ALL);
        app.trigger = Trigger::Foreground {
            exe: "x.exe".into(),
        };
        let reglas = [off, inicio, app];
        let ahora = stgo(2026, 6, 10, 12, 0, 0);
        assert!(vigente(&reglas, ahora).is_none());
        assert!(proximo(&reglas, ahora).is_none());
    }

    #[test]
    fn proximo_es_estrictamente_posterior() {
        let reglas = [regla_hora("a", 7, 30, DaySet::ALL)];
        let justo = stgo(2026, 6, 10, 7, 30, 0);
        assert_eq!(proximo(&reglas, justo), Some(stgo(2026, 6, 11, 7, 30, 0)));
        let antes = stgo(2026, 6, 10, 7, 29, 59);
        assert_eq!(proximo(&reglas, antes), Some(justo));
    }

    #[test]
    fn proximo_salta_dias_que_no_aplican() {
        let reglas = [regla_hora("manana", 7, 30, DaySet::WEEKDAYS)];
        // Viernes 08:00 → lunes 07:30.
        assert_eq!(
            proximo(&reglas, stgo(2026, 6, 12, 8, 0, 0)),
            Some(stgo(2026, 6, 15, 7, 30, 0))
        );
        // Una regla solo de sábado, desde sábado a mediodía → sábado siguiente.
        let sab = [regla_hora("sab", 7, 0, DaySet::NONE.with(Weekday::Sat))];
        assert_eq!(
            proximo(&sab, stgo(2026, 6, 13, 12, 0, 0)),
            Some(stgo(2026, 6, 20, 7, 0, 0))
        );
    }

    #[test]
    fn regla_con_atardecer_y_desfase() {
        let reglas = [regla_sol("tarde", SunKind::Sunset, 30, DaySet::ALL)];
        // 2026-12-21: atardecer 20:52:04 (UTC-3) + 30 min = 21:22:04.
        let ahora = stgo(2026, 12, 21, 12, 0, 0);
        let sig = proximo(&reglas, ahora).expect("hay próximo");
        let esperado = stgo(2026, 12, 21, 21, 22, 4);
        assert!(minutos_entre(sig, esperado) <= 2.0, "{sig} vs {esperado}");
        // Antes del atardecer+30 aún rige la del día anterior; después, la de hoy.
        assert_eq!(nombre(vigente(&reglas, ahora)), Some("tarde"));
        assert_eq!(
            nombre(vigente(&reglas, stgo(2026, 12, 21, 23, 0, 0))),
            Some("tarde")
        );
    }

    #[test]
    fn amanecer_con_desfase_negativo_y_orden_con_horas_fijas() {
        let reglas = [
            regla_sol("alba", SunKind::Sunrise, -30, DaySet::ALL),
            regla_hora("noche", 22, 30, DaySet::ALL),
        ];
        // 2026-06-21: amanecer 07:46:30 - 30 min = 07:16:30 (UTC-4).
        let ahora = stgo(2026, 6, 21, 7, 0, 0);
        assert_eq!(nombre(vigente(&reglas, ahora)), Some("noche"));
        let sig = proximo(&reglas, ahora).expect("hay próximo");
        assert!(minutos_entre(sig, stgo(2026, 6, 21, 7, 16, 30)) <= 2.0);
        let despues = stgo(2026, 6, 21, 7, 20, 0);
        assert_eq!(nombre(vigente(&reglas, despues)), Some("alba"));
    }

    #[test]
    fn el_sol_respeta_los_dias_de_la_regla() {
        let reglas = [regla_sol("alba", SunKind::Sunrise, 0, DaySet::WEEKEND)];
        // Viernes 2026-06-12 → próximo amanecer del sábado 13.
        let sig = proximo(&reglas, stgo(2026, 6, 12, 12, 0, 0)).expect("hay próximo");
        assert_eq!(sig.date_naive(), stgo(2026, 6, 13, 0, 0, 0).date_naive());
    }

    // ---- Horario de verano de Chile (semántica 6) ----

    #[test]
    fn adelanto_de_septiembre_2027_la_hora_inexistente_corre_a_la_01_una_vez() {
        // Chile adelanta el reloj a medianoche del sábado 4 al domingo 5 de
        // septiembre de 2027: 00:00 → 01:00 (UTC-4 → UTC-3).
        assert!(
            Santiago
                .with_ymd_and_hms(2027, 9, 5, 0, 30, 0)
                .earliest()
                .is_none(),
            "se esperaba que 00:30 no exista el 2027-09-05"
        );
        let reglas = [
            regla_hora("noche", 22, 30, DaySet::ALL),
            regla_hora("madrugada", 0, 30, DaySet::ALL),
        ];

        // Antes del salto: rige "noche" y la próxima es la 01:00 de la
        // madrugada, que corre en el primer instante válido (01:00 UTC-3).
        let antes = stgo(2027, 9, 4, 23, 59, 0);
        assert_eq!(nombre(vigente(&reglas, antes)), Some("noche"));
        let sig = proximo(&reglas, antes).expect("hay próximo");
        let uno = Santiago
            .with_ymd_and_hms(2027, 9, 5, 1, 0, 0)
            .single()
            .expect("01:00 existe");
        assert_eq!(sig, uno);
        assert_eq!(
            sig.with_timezone(&Utc),
            Utc.with_ymd_and_hms(2027, 9, 5, 4, 0, 0)
                .single()
                .expect("utc")
        );

        // En el primer instante válido ya rige "madrugada".
        assert_eq!(nombre(vigente(&reglas, uno)), Some("madrugada"));
        // Corre una sola vez: la siguiente es la del día después (00:30 del 6).
        assert_eq!(proximo(&reglas, uno), Some(stgo(2027, 9, 5, 22, 30, 0)));
        assert_eq!(proximo(&reglas[1..], uno), Some(stgo(2027, 9, 6, 0, 30, 0)));
    }

    #[test]
    fn atraso_de_abril_2027_la_hora_repetida_corre_una_sola_vez() {
        // Chile atrasa el reloj a medianoche del sábado 3 al domingo 4 de abril
        // de 2027: 24:00 (UTC-3) → 23:00 (UTC-4); 23:00-23:59 ocurre dos veces.
        let reglas = [regla_hora("tarde", 23, 30, DaySet::ALL)];
        let mediodia = stgo(2027, 4, 3, 12, 0, 0);
        let primera = proximo(&reglas, mediodia).expect("hay próximo");
        // La primera ocurrencia es la de UTC-3 (02:30 UTC del día 4).
        assert_eq!(
            primera.with_timezone(&Utc),
            Utc.with_ymd_and_hms(2027, 4, 4, 2, 30, 0)
                .single()
                .expect("utc")
        );
        // Entre las dos 23:30 locales no corre nada más: la siguiente es la
        // del día 4 a las 23:30 (UTC-4), no la 23:30 repetida.
        let repetida = Utc
            .with_ymd_and_hms(2027, 4, 4, 3, 30, 0)
            .single()
            .expect("utc")
            .with_timezone(&Santiago);
        assert_eq!(repetida.naive_local(), primera.naive_local());
        assert_ne!(proximo(&reglas, primera), Some(repetida));
        assert_eq!(
            proximo(&reglas, primera).map(|t| t.naive_local()),
            Some(
                NaiveDate::from_ymd_opt(2027, 4, 4)
                    .expect("fecha")
                    .and_hms_opt(23, 30, 0)
                    .expect("hora")
            )
        );
        // La regla sigue vigente durante la hora repetida.
        assert_eq!(nombre(vigente(&reglas, repetida)), Some("tarde"));
    }

    // ---- Garantías generales ----

    #[test]
    fn proximo_nunca_devuelve_una_hora_pasada() {
        let reglas = [
            regla_hora("manana", 7, 30, DaySet::WEEKDAYS),
            regla_hora("medianoche", 0, 30, DaySet::ALL),
            regla_hora("tarde", 23, 30, DaySet::WEEKEND),
            regla_sol("alba", SunKind::Sunrise, -15, DaySet::ALL),
            regla_sol("ocaso", SunKind::Sunset, 30, DaySet::WEEKDAYS),
        ];
        // Recorre septiembre y abril de 2027 (cambios de hora) cada 37 min.
        for (mes_ini, mes_fin) in [(9u32, 10u32), (3, 5)] {
            let mut t = Santiago
                .with_ymd_and_hms(2027, mes_ini, 1, 0, 0, 0)
                .earliest()
                .expect("inicio");
            let fin = Santiago
                .with_ymd_and_hms(2027, mes_fin, 1, 0, 0, 0)
                .earliest()
                .expect("fin");
            while t < fin {
                let sig = proximo(&reglas, t).expect("hay próximo");
                assert!(sig > t, "proximo({t}) = {sig} no es futuro");
                t += Duration::minutes(37);
            }
        }
    }

    #[test]
    fn la_vigente_cambia_exactamente_en_proximo() {
        let reglas = [
            regla_hora("a", 7, 30, DaySet::ALL),
            regla_hora("b", 12, 0, DaySet::WEEKDAYS),
            regla_hora("c", 22, 30, DaySet::ALL),
        ];
        let mut t = stgo(2026, 6, 10, 0, 0, 0);
        for _ in 0..12 {
            let sig = proximo(&reglas, t).expect("hay próximo");
            let antes = vigente(&reglas, sig - Duration::seconds(1));
            let en = vigente(&reglas, sig);
            assert_ne!(nombre(antes), nombre(en), "en {sig}");
            t = sig;
        }
    }
}
