//! Aceptación T9 — reglas, planificador, motor, fades y override:
//! RF-09 a RF-16, RF-23 y RNF-04, más los casos obligatorios 1–8, 10 y 11
//! de la sección "Plan de pruebas" de la spec.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use brillo_core::config::{default_config, parse, ManualOverride};
use brillo_core::engine::{Command, Event, HOTKEY_DOWN, HOTKEY_RULE_BASE, HOTKEY_UP};
use brillo_core::ipc::{parse_level, IpcRequest, CODE_CONFIG_ERROR};
use brillo_core::model::{DaySet, Level, RunSpec, SunKind, Target, Trigger};
use brillo_core::scheduler::{proximo, vigente};
use brillo_core::sun;
use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use chrono_tz::America::Santiago;
use chrono_tz::Tz;
use common::*;

fn stgo(y: i32, mes: u32, d: u32, h: u32, mi: u32) -> DateTime<Tz> {
    Santiago
        .with_ymd_and_hms(y, mes, d, h, mi, 0)
        .earliest()
        .unwrap()
}

fn regla_hora(nombre: &str, h: u32, m: u32, days: DaySet, pct: u8) -> brillo_core::model::Rule {
    regla(
        nombre,
        Trigger::Time {
            at: NaiveTime::from_hms_opt(h, m, 0).unwrap(),
            days,
        },
        vec![todos(Level::Abs(pct))],
    )
}

const CONFIG_BASE: &str = "\
[monitores]
principal  = \"SAM-7123-DP1\"
secundario = \"GSM-5B7F-HDMI1\"

";

// ------------------------------------------------------------------- RF-09

#[test]
fn rf_09_el_ejemplo_de_la_spec_parsea_con_todas_las_formas_de_disparador() {
    let c = parse(default_config()).unwrap();
    let nombres: Vec<&str> = c.reglas.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        nombres,
        ["mañana", "atardecer", "noche", "juego", "al-desbloquear"]
    );
    assert!(matches!(c.reglas[0].trigger, Trigger::Time { .. }));
    assert!(matches!(
        c.reglas[1].trigger,
        Trigger::Sun {
            kind: SunKind::Sunset,
            offset_min: 30,
            ..
        }
    ));
    assert!(matches!(&c.reglas[3].trigger, Trigger::Foreground { exe } if exe == "eldenring.exe"));
    assert_eq!(c.reglas[4].trigger, Trigger::Unlock);
    assert_eq!(
        c.general.manual_override,
        ManualOverride::HastaSiguienteRegla
    );
}

#[test]
fn rf_09_disparador_hora() {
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
fn rf_09_disparador_atardecer_con_desfase_calcula_el_sol_de_santiago() {
    let regla_sol = |kind, offset_min| {
        regla(
            "sol",
            Trigger::Sun {
                kind,
                offset_min,
                days: DaySet::ALL,
            },
            vec![todos(Level::Abs(50))],
        )
    };
    // 21-dic-2026 al mediodía: la próxima es el atardecer + 30 min de ese día.
    let ahora = stgo(2026, 12, 21, 12, 0);
    let dia = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
    let ocaso = sun::santiago(dia, SunKind::Sunset).unwrap();
    let alba = sun::santiago(dia, SunKind::Sunrise).unwrap();
    let sig = proximo(&[regla_sol(SunKind::Sunset, 30)], ahora).unwrap();
    let esperado = ocaso + Duration::minutes(30);
    assert!((sig.with_timezone(&Utc) - esperado).num_seconds().abs() <= 60);

    // Sanidad: verano austral, amanecer ~06:xx y atardecer ~20:xx–21:xx (UTC-3).
    let local = |t: DateTime<Utc>| t.with_timezone(&Santiago);
    assert!((5..=6).contains(&local(alba).hour()), "{}", local(alba));
    assert!((20..=21).contains(&local(ocaso).hour()), "{}", local(ocaso));

    // Desfase negativo del amanecer: antes del amanecer.
    let antes = proximo(
        &[regla_sol(SunKind::Sunrise, -15)],
        stgo(2026, 12, 21, 0, 5),
    )
    .unwrap();
    assert!(
        ((alba - Duration::minutes(15)) - antes.with_timezone(&Utc))
            .num_seconds()
            .abs()
            <= 60
    );
}

#[test]
fn rf_09_la_regla_de_sol_dispara_en_el_motor() {
    let r = regla(
        "ocaso",
        Trigger::Sun {
            kind: SunKind::Sunset,
            offset_min: 30,
            days: DaySet::ALL,
        },
        vec![abs("principal", 35, 0)],
    );
    let mut h = harness(cfg(vec![r], ManualOverride::HastaSiguienteRegla));
    let despertar = h.eng.next_wake().unwrap();
    assert!(despertar > t(12, 0), "el próximo disparo es futuro");
    assert_eq!(h.b(P), 70);
    h.avanzar(despertar - t(12, 0) + Duration::minutes(1));
    assert_eq!(h.b(P), 35);
}

#[test]
fn rf_09_disparadores_de_evento_inicio_desbloqueo_reanudar_y_cambio_de_monitores() {
    let casos = [
        (Trigger::Startup, Event::Startup),
        (Trigger::Unlock, Event::Unlock),
        (Trigger::Resume, Event::Resume),
        (Trigger::DisplayChange, Event::DisplayChange),
    ];
    for (trigger, evento) in casos {
        let nombre = format!("{trigger:?}");
        let mut h = harness(cfg(
            vec![regla(&nombre, trigger, vec![abs("principal", 11, 0)])],
            ManualOverride::Nunca,
        ));
        assert_eq!(h.b(P), 70, "{nombre}: nada corre sin el evento");
        h.send(evento);
        assert_eq!(h.b(P), 11, "{nombre}: la regla de evento corre");
    }
}

#[test]
fn rf_09_disparador_app_en_primer_plano_y_vuelta_al_salir() {
    let mut h = harness(cfg(
        vec![
            a_las("base", 11, 0, vec![todos(Level::Abs(80))]),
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
    assert_eq!(h.b(S), 80, "la regla de app solo toca su monitor");
    h.send(Event::Foreground {
        exe: "explorer.exe".into(),
    });
    assert_eq!(h.b(P), 80, "al salir vuelve al estado vigente");
}

#[test]
fn rf_09_disparador_atajo_de_teclado() {
    let r = regla(
        "turbo",
        Trigger::Hotkey {
            combo: "Ctrl+Alt+F5".into(),
        },
        vec![abs("principal", 90, 0)],
    );
    let mut h = harness(cfg(vec![r], ManualOverride::HastaSiguienteRegla));
    h.send(Event::Hotkey {
        id: HOTKEY_RULE_BASE,
    });
    assert_eq!(h.b(P), 90);
}

#[test]
fn rf_09_caso_01_a_las_0005_rige_la_ultima_regla_del_dia_anterior() {
    let reglas = [
        regla_hora("manana", 7, 30, DaySet::ALL, 80),
        regla_hora("noche", 22, 30, DaySet::ALL, 25),
    ];
    let v = vigente(&reglas, stgo(2026, 12, 6, 0, 5)).unwrap();
    assert_eq!(v.name, "noche");
}

#[test]
fn rf_09_caso_02_lun_vie_evaluada_sabado_y_domingo_cae_en_la_del_viernes() {
    let reglas = [
        regla_hora("semana", 7, 30, DaySet::WEEKDAYS, 80),
        regla_hora("finde", 10, 0, DaySet::WEEKEND, 60),
    ];
    // 2026-12-05 es sábado; 2026-12-06, domingo; 2026-12-04, viernes.
    let nombre = |t| vigente(&reglas, t).map(|r| r.name.as_str());
    assert_eq!(
        nombre(stgo(2026, 12, 5, 9, 0)),
        Some("semana"),
        "sáb antes de las 10"
    );
    assert_eq!(nombre(stgo(2026, 12, 5, 11, 0)), Some("finde"));
    assert_eq!(
        nombre(stgo(2026, 12, 6, 6, 0)),
        Some("finde"),
        "dom antes de las 10 rige el sáb"
    );
    // Solo la lun-vie: sábado y domingo rige la del viernes.
    let solo = &reglas[..1];
    assert_eq!(
        vigente(solo, stgo(2026, 12, 5, 12, 0)).map(|r| r.name.as_str()),
        Some("semana")
    );
    assert_eq!(
        vigente(solo, stgo(2026, 12, 6, 12, 0)).map(|r| r.name.as_str()),
        Some("semana")
    );
}

#[test]
fn rf_09_caso_03_adelanto_de_septiembre_regla_de_las_0030_corre_a_la_0100_una_vez() {
    assert!(
        Santiago
            .with_ymd_and_hms(2027, 9, 5, 0, 30, 0)
            .earliest()
            .is_none(),
        "00:30 no existe el 2027-09-05"
    );
    let reglas = [regla_hora("madrugada", 0, 30, DaySet::ALL, 10)];
    let sig = proximo(&reglas, stgo(2027, 9, 4, 23, 59)).unwrap();
    let uno = Santiago
        .with_ymd_and_hms(2027, 9, 5, 1, 0, 0)
        .single()
        .unwrap();
    assert_eq!(sig, uno);
    // Una sola vez: lo siguiente es el día después, no otra ejecución ese día.
    assert_eq!(proximo(&reglas, uno), Some(stgo(2027, 9, 6, 0, 30)));
}

#[test]
fn rf_09_caso_04_atraso_de_abril_regla_de_las_2330_corre_una_sola_vez() {
    let reglas = [regla_hora("tarde", 23, 30, DaySet::ALL, 10)];
    let primera = proximo(&reglas, stgo(2027, 4, 3, 12, 0)).unwrap();
    let repetida = Utc
        .with_ymd_and_hms(2027, 4, 4, 3, 30, 0)
        .single()
        .unwrap()
        .with_timezone(&Santiago);
    assert_eq!(
        repetida.naive_local(),
        primera.naive_local(),
        "misma hora local"
    );
    assert_ne!(
        proximo(&reglas, primera),
        Some(repetida),
        "no corre la repetida"
    );
    assert_eq!(
        proximo(&reglas, primera).map(|t| t.date_naive()),
        NaiveDate::from_ymd_opt(2027, 4, 4),
        "el siguiente disparo es de otro día"
    );
}

#[test]
fn rf_09_caso_05_reanudar_tras_8_horas_aplica_solo_la_vigente() {
    let mut h = harness(cfg(
        vec![
            a_las("r13", 13, 0, vec![todos(Level::Abs(30))]),
            a_las("r15", 15, 0, vec![todos(Level::Abs(40))]),
            a_las("r17", 17, 0, vec![todos(Level::Abs(50))]),
        ],
        ManualOverride::HastaSiguienteRegla,
    ));
    // Suspendido 8 h: el reloj salta de 12:00 a 20:00 sin que el motor corra.
    h.clock.set(t(20, 0));
    h.send(Event::Resume);
    let sets: Vec<u8> = h
        .log
        .iter()
        .filter_map(|c| match c {
            Command::Set { pct, .. } => Some(*pct),
            _ => None,
        })
        .collect();
    assert!(!sets.is_empty());
    assert!(sets.iter().all(|v| *v == 50), "solo la vigente: {sets:?}");
    assert_eq!((h.b(P), h.b(S)), (50, 50));
}

#[test]
fn rf_09_caso_06_app_con_override_activo_gana_la_app_y_al_salir_vuelve_el_override() {
    let mut h = harness(cfg(
        vec![
            a_las("base", 11, 0, vec![todos(Level::Abs(80))]),
            app("juego", "eldenring.exe", vec![abs("principal", 100, 0)]),
        ],
        ManualOverride::HastaSiguienteRegla,
    ));
    h.send(Event::Startup);
    h.send(Event::Manual {
        actions: vec![abs("principal", 55, 0)],
    });
    assert!(h.eng.override_active());
    h.send(Event::Foreground {
        exe: "eldenring.exe".into(),
    });
    assert_eq!(h.b(P), 100, "gana la app");
    h.send(Event::Foreground {
        exe: "notepad.exe".into(),
    });
    assert_eq!(h.b(P), 55, "vuelve el override, no la regla de estado");
}

// ------------------------------------------------------------------- RF-10

#[test]
fn rf_10_las_reglas_apuntan_a_todos_a_un_numero_o_a_un_alias() {
    let texto = format!(
        "{CONFIG_BASE}[[regla]]\nnombre = \"mix\"\ncuando = \"inicio\"\nbrillo = {{ todos = 10, 1 = 20, principal = 30 }}\n"
    );
    let c = parse(&texto).unwrap();
    let objetivos: Vec<&Target> = c.reglas[0].actions.iter().map(|a| &a.target).collect();
    assert!(objetivos.contains(&&Target::All));
    assert!(objetivos.contains(&&Target::Index(1)));
    assert!(objetivos.contains(&&Target::Alias("principal".into())));
}

#[test]
fn rf_10_el_alias_se_resuelve_por_id_estable() {
    let texto = format!(
        "{CONFIG_BASE}[[regla]]\nnombre = \"a\"\ncuando = \"inicio\"\nbrillo = {{ secundario = 15 }}\n"
    );
    let c = parse(&texto).unwrap();
    assert_eq!(c.monitores["secundario"], id(S));
    let mut h = harness(c);
    h.send(Event::Startup);
    h.avanzar(Duration::seconds(2)); // fade por defecto de 800 ms
    assert_eq!(h.b(S), 15);
    assert_eq!(h.b(P), 70);
}

#[test]
fn rf_10_alias_desconocido_es_error_con_numero_de_linea() {
    let texto = format!(
        "{CONFIG_BASE}[[regla]]\nnombre = \"a\"\ncuando = \"inicio\"\nbrillo = {{ fantasma = 5 }}\n"
    );
    let e = parse(&texto).unwrap_err();
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(e[0].linea, 8);
    assert!(e[0].mensaje.contains("fantasma"));
}

// ------------------------------------------------------------------- RF-11

#[test]
fn rf_11_acepta_absoluto_y_relativo_y_rechaza_lo_invalido() {
    assert_eq!(parse_level("45"), Ok(Level::Abs(45)));
    assert_eq!(parse_level("+10"), Ok(Level::Rel(10)));
    assert_eq!(parse_level("-10"), Ok(Level::Rel(-10)));
    assert_eq!(parse_level("0"), Ok(Level::Abs(0)));
    assert_eq!(parse_level("100"), Ok(Level::Abs(100)));
    for malo in ["101", "+", "", "abc", "4.5"] {
        assert!(parse_level(malo).is_err(), "{malo:?} debe ser inválido");
    }
    // Mismo contrato en config.toml: número = absoluto, texto "+10"/"-10" = relativo.
    let texto = format!(
        "{CONFIG_BASE}[[regla]]\nnombre = \"a\"\ncuando = \"inicio\"\nbrillo = {{ principal = 45, secundario = \"-10\" }}\n"
    );
    let c = parse(&texto).unwrap();
    let niveles: Vec<Level> = c.reglas[0].actions.iter().map(|a| a.level).collect();
    assert!(niveles.contains(&Level::Abs(45)));
    assert!(niveles.contains(&Level::Rel(-10)));
}

#[test]
fn rf_11_el_resultado_relativo_se_acota_a_0_100() {
    let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock_en(95, 5));
    h.send(Event::Manual {
        actions: vec![todos(Level::Rel(10))],
    });
    assert_eq!((h.b(P), h.b(S)), (100, 15));
    h.send(Event::Manual {
        actions: vec![todos(Level::Rel(-100))],
    });
    assert_eq!((h.b(P), h.b(S)), (0, 0));
}

#[test]
fn rf_11_caso_08_relativo_menos_20_sobre_brillo_10_queda_en_0() {
    let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock_en(10, 10));
    h.send(Event::Manual {
        actions: vec![todos(Level::Rel(-20))],
    });
    assert_eq!(h.b(P), 0);
    assert_eq!(h.b(S), 0);
}

// ------------------------------------------------------------------- RF-12

#[test]
fn rf_12_fade_0_a_100_en_1s_hace_a_lo_sumo_11_escrituras_y_termina_en_100() {
    let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock_en(0, 0));
    h.send(Event::Manual {
        actions: vec![abs("principal", 100, 1000)],
    });
    assert_eq!(h.b(P), 0, "el fade no escribe de golpe");
    h.avanzar(Duration::seconds(2));
    let e = h.escrituras(P);
    assert!(e.len() <= 11, "{} escrituras: {e:?}", e.len());
    assert_eq!(e.last(), Some(&100));
    assert!(h.escrituras(S).is_empty());
}

#[test]
fn rf_12_un_fade_nuevo_sobre_el_mismo_monitor_cancela_al_anterior() {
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
    let despues = h.escrituras(P).split_off(n);
    assert!(despues.iter().all(|v| *v <= a_los_2s), "{despues:?}");
    assert_eq!(h.b(P), 0, "el primer fade ya no sube a 100");
}

#[test]
fn rf_12_caso_11_fade_de_10_min_de_80_a_40_hace_a_lo_sumo_41_escrituras() {
    let mut h = harness_con(cfg(vec![], ManualOverride::Nunca), mock_en(80, 80));
    h.send(Event::Manual {
        actions: vec![abs("principal", 40, 600_000)],
    });
    h.avanzar(Duration::minutes(11));
    let e = h.escrituras(P);
    assert!(e.len() <= 41, "{} escrituras", e.len());
    assert_eq!(h.b(P), 40);
}

// ------------------------------------------------------------------- RF-13

#[test]
fn rf_13_caso_10_config_con_3_errores_los_reporta_los_3_con_su_linea() {
    let texto = format!(
        "{CONFIG_BASE}\
[[regla]]
nombre = \"a\"
cuando = \"25:00\"
brillo = {{ principal = 101 }}

[[regla]]
nombre = \"b\"
cuando = \"inicio\"
brillo = {{ fantasma = 5 }}
"
    );
    let e = parse(&texto).unwrap_err();
    let lineas: Vec<usize> = e.iter().map(|x| x.linea).collect();
    assert_eq!(lineas, vec![7, 8, 13], "{e:?}");
    assert!(e.iter().all(|x| !x.mensaje.is_empty() && x.columna >= 1));
}

#[test]
fn rf_13_con_error_en_el_archivo_se_mantiene_la_config_anterior() {
    let malo = format!(
        "{CONFIG_BASE}[[regla]]\nnombre = \"x\"\ncuando = \"99:99\"\nbrillo = {{ todos = 5 }}\n"
    );
    let mut h = harness_with(
        cfg(
            vec![a_las("vieja", 12, 30, vec![abs("principal", 30, 0)])],
            ManualOverride::Nunca,
        ),
        brillo_core::mock::MockBackend::two_monitors(),
        move |e| e.with_loader(move || parse(&malo)),
    );
    h.send(Event::ConfigChanged);
    h.avanzar(Duration::minutes(31));
    assert_eq!(h.b(P), 30, "la regla vieja sigue activa");

    // Y `brillotray reload` informa el error con línea y código 4.
    let resp = h.ipc(IpcRequest::Reload);
    assert!(!resp.ok);
    assert_eq!(resp.code, CODE_CONFIG_ERROR);
    assert!(resp.error.unwrap().contains("línea 7"));
}

#[test]
fn rf_13_un_archivo_valido_reemplaza_a_la_config_anterior() {
    let bueno = format!(
        "{CONFIG_BASE}[general]\nfade_ms = 0\n\n[[regla]]\nnombre = \"nueva\"\ncuando = \"12:30\"\nbrillo = {{ principal = 33 }}\n"
    );
    let mut h = harness_with(
        cfg(
            vec![a_las("vieja", 12, 30, vec![abs("principal", 30, 0)])],
            ManualOverride::Nunca,
        ),
        brillo_core::mock::MockBackend::two_monitors(),
        move |e| e.with_loader(move || parse(&bueno)),
    );
    h.send(Event::ConfigChanged);
    h.avanzar(Duration::minutes(31));
    assert_eq!(h.b(P), 33);
}

// ------------------------------------------------------------------- RF-14

#[test]
fn rf_14_hasta_siguiente_regla_suspende_la_automatizacion_hasta_la_proxima() {
    let mut h = harness(cfg(
        vec![a_las("r1230", 12, 30, vec![abs("principal", 30, 0)])],
        ManualOverride::HastaSiguienteRegla,
    ));
    h.send(Event::Manual {
        actions: vec![abs("principal", 55, 0)],
    });
    assert!(h.eng.override_active());
    h.avanzar(Duration::minutes(29));
    assert_eq!(h.b(P), 55);
    h.avanzar(Duration::minutes(2));
    assert_eq!(
        h.b(P),
        30,
        "al disparar la siguiente regla termina el override"
    );
    assert!(!h.eng.override_active());
}

#[test]
fn rf_14_caso_07_minutos_60_a_los_59_no_aplica_y_a_los_61_si() {
    let mut h = harness(cfg(
        vec![a_las("r1230", 12, 30, vec![abs("principal", 30, 0)])],
        ManualOverride::Minutos(60),
    ));
    h.send(Event::Manual {
        actions: vec![abs("principal", 55, 0)],
    });
    h.avanzar(Duration::minutes(59));
    assert_eq!(h.b(P), 55, "a los 59 min no se aplica la regla");
    h.avanzar(Duration::minutes(2));
    assert_eq!(h.b(P), 30, "a los 61 min sí");
}

#[test]
fn rf_14_nunca_lo_manual_no_suspende_la_automatizacion() {
    let mut h = harness(cfg(
        vec![a_las("r1230", 12, 30, vec![abs("principal", 30, 0)])],
        ManualOverride::Nunca,
    ));
    h.send(Event::Manual {
        actions: vec![abs("principal", 55, 0)],
    });
    assert!(!h.eng.override_active());
    h.avanzar(Duration::minutes(31));
    assert_eq!(h.b(P), 30);
}

#[test]
fn rf_14_en_pausa_no_se_aplica_lo_horario_pero_si_lo_manual() {
    let mut h = harness(cfg(
        vec![a_las("r1230", 12, 30, vec![abs("principal", 30, 0)])],
        ManualOverride::Nunca,
    ));
    h.send(Event::PauseAuto);
    assert!(h.eng.paused());
    h.avanzar(Duration::minutes(31));
    assert_eq!(h.b(P), 70, "pausa: la regla horaria no corre");
    h.send(Event::Manual {
        actions: vec![abs("principal", 55, 0)],
    });
    assert_eq!(h.b(P), 55, "lo manual sí");
    h.send(Event::ResumeAuto);
    assert_eq!(h.b(P), 30, "al reanudar rige la vigente");
}

// ------------------------------------------------------------------- RF-15

#[test]
fn rf_15_por_defecto_ctrl_alt_arriba_y_abajo_suben_y_bajan_10_en_todos() {
    let d = brillo_core::config::Config::default();
    assert_eq!(d.atajos.subir, "Ctrl+Alt+Up");
    assert_eq!(d.atajos.bajar, "Ctrl+Alt+Down");
    assert_eq!(d.general.paso, 10);

    let mut h = harness(cfg(vec![], ManualOverride::HastaSiguienteRegla));
    h.send(Event::Hotkey { id: HOTKEY_UP });
    assert_eq!((h.b(P), h.b(S)), (80, 70));
    h.send(Event::Hotkey { id: HOTKEY_DOWN });
    h.send(Event::Hotkey { id: HOTKEY_DOWN });
    assert_eq!((h.b(P), h.b(S)), (60, 50));
    assert!(
        h.eng.override_active(),
        "un atajo cuenta como cambio manual"
    );
}

#[test]
fn rf_15_el_paso_es_configurable_y_acota_en_0_100() {
    let mut c = cfg(vec![], ManualOverride::Nunca);
    c.general.paso = 25;
    let mut h = harness(c);
    h.send(Event::Hotkey { id: HOTKEY_UP });
    h.send(Event::Hotkey { id: HOTKEY_UP });
    assert_eq!((h.b(P), h.b(S)), (100, 100));
    for _ in 0..5 {
        h.send(Event::Hotkey { id: HOTKEY_DOWN });
    }
    assert_eq!((h.b(P), h.b(S)), (0, 0));
}

// ------------------------------------------------------------------- RF-16

#[test]
fn rf_16_la_regla_con_ejecutar_manda_el_programa_con_timeout_de_30_s() {
    let c = parse(default_config()).unwrap();
    let spec = c.reglas[4].run.clone().unwrap();
    assert_eq!(spec.command, "C:\\scripts\\avisar.bat");
    assert_eq!(spec.timeout_ms, 30_000);
    assert_eq!(spec, RunSpec::new("C:\\scripts\\avisar.bat"));

    let mut h = harness(c);
    h.send(Event::Unlock);
    assert!(
        h.log.contains(&Command::Run(spec)),
        "el motor manda Command::Run al trabajador: {:?}",
        h.log
    );
}

// ------------------------------------------------------------------- RF-23

#[test]
fn rf_23_los_perfiles_con_nombre_aplican_su_conjunto_de_acciones() {
    let c = parse(default_config()).unwrap();
    let nombres: Vec<&str> = c.perfiles.iter().map(|p| p.nombre.as_str()).collect();
    assert_eq!(nombres, ["cine", "trabajo"]);

    let mut h = harness(c);
    let resp = h.ipc(IpcRequest::Rule {
        name: "cine".into(),
    });
    assert!(resp.ok, "{resp:?}");
    assert_eq!((h.b(P), h.b(S)), (20, 20));
    let resp = h.ipc(IpcRequest::Rule {
        name: "trabajo".into(),
    });
    assert!(resp.ok);
    assert_eq!((h.b(P), h.b(S)), (70, 60));
}

// ------------------------------------------------------------------ RNF-04

#[test]
fn rnf_04_el_motor_ocioso_no_programa_ningun_despertar() {
    // Solo reglas de evento: nada que esperar, el hilo se bloquea en recv().
    let h = harness(cfg(
        vec![regla("u", Trigger::Unlock, vec![abs("principal", 10, 0)])],
        ManualOverride::HastaSiguienteRegla,
    ));
    assert_eq!(h.eng.next_wake(), None);
}

#[test]
fn rnf_04_el_motor_duerme_hasta_el_proximo_disparador_horario() {
    let h = harness(cfg(
        vec![a_las("tarde", 18, 0, vec![abs("principal", 10, 0)])],
        ManualOverride::HastaSiguienteRegla,
    ));
    assert_eq!(h.eng.next_wake(), Some(t(18, 0)), "ni un despertar antes");
}

#[test]
fn rnf_04_el_hilo_del_motor_bloquea_sin_sondeo_y_termina_con_quit() {
    use std::sync::mpsc::channel;
    use std::time::{Duration as Espera, Instant};

    let (tx_ev, rx_ev) = channel();
    let (tx_cmd, rx_cmd) = channel();
    let hilo = std::thread::spawn(move || {
        brillo_core::engine::run(
            rx_ev,
            tx_cmd,
            brillo_core::clock::SystemClock,
            brillo_core::config::Config::default(),
        );
    });
    std::thread::sleep(Espera::from_millis(100));
    assert!(rx_cmd.try_recv().is_err(), "sin eventos no hay actividad");
    let inicio = Instant::now();
    tx_ev.send(Event::Quit).unwrap();
    hilo.join().unwrap();
    assert!(
        inicio.elapsed() < Espera::from_secs(2),
        "Quit despierta al hilo"
    );
}
