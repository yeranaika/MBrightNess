//! Lógica pura (sin Win32) de la sección "Automatización" del panel (T13).
//!
//! Calcula los textos del estado (`Activa` / `En pausa` / `Override manual`),
//! la regla vigente, la próxima activación con cuenta regresiva, las filas de
//! la lista de reglas y los botones de perfil. El glue Win32 (`panel`) solo
//! copia estos textos a controles estáticos; todo lo demás se prueba en Linux.
//!
//! Las reglas apagadas por el usuario viven en `reglas-deshabilitadas.json`
//! (ver `brillo_core::glue`), nunca en `config.toml`.

use std::collections::BTreeSet;

use brillo_core::config::{Config, ManualOverride};
use brillo_core::ipc::IpcResponse;
use brillo_core::model::{Action, DaySet, Level, Rule, SunKind, Target, Trigger};
use brillo_core::scheduler;
use chrono::{DateTime, Datelike, TimeZone, Timelike, Weekday};

/// Máximo de reglas que lista el panel (el resto se resume en una línea).
pub const MAX_RULES_SHOWN: usize = 8;
/// Máximo de botones de perfil del panel (el menú de la bandeja los tiene todos).
pub const MAX_PROFILES_SHOWN: usize = 12;

/// Modo de la automatización.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoMode {
    /// Las reglas rigen normalmente.
    Active,
    /// Pausada por el usuario (`PauseAuto`).
    Paused,
    /// Un cambio manual suspende las reglas horarias (RF-14).
    Override,
}

/// Lo que el motor informa con `IpcRequest::Status`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EngineStatus {
    /// La automatización está en pausa.
    pub paused: bool,
    /// Hay un override manual activo.
    pub override_active: bool,
}

impl EngineStatus {
    /// Extrae `paused` y `override` de la respuesta `Status` del motor.
    /// `None` si la respuesta es un error o no trae esos campos.
    pub fn from_response(r: &IpcResponse) -> Option<Self> {
        if !r.ok {
            return None;
        }
        Some(EngineStatus {
            paused: r.data.get("paused")?.as_bool()?,
            override_active: r.data.get("override")?.as_bool()?,
        })
    }

    /// Modo resultante: la pausa gana al override.
    pub fn mode(self) -> AutoMode {
        if self.paused {
            AutoMode::Paused
        } else if self.override_active {
            AutoMode::Override
        } else {
            AutoMode::Active
        }
    }
}

/// Motivo del override según `manual_override` de la config.
pub fn override_reason(mode: ManualOverride) -> String {
    match mode {
        ManualOverride::HastaSiguienteRegla => "hasta la próxima regla".to_string(),
        ManualOverride::Minutos(n) => format!("{n} min"),
        ManualOverride::Nunca => "manual".to_string(),
    }
}

/// Texto del estado: `Activa`, `En pausa` u `Override manual (motivo)`.
pub fn status_text(status: EngineStatus, manual: ManualOverride) -> String {
    match status.mode() {
        AutoMode::Active => "Activa".to_string(),
        AutoMode::Paused => "En pausa".to_string(),
        AutoMode::Override => format!("Override manual ({})", override_reason(manual)),
    }
}

/// Rótulo del botón de pausa según el estado.
pub fn pause_button_label(paused: bool) -> &'static str {
    if paused {
        "Reanudar"
    } else {
        "Pausar"
    }
}

/// `en 2 h 13 min`, `en 45 min`, `en 1 d 2 h`, `en menos de 1 min`.
/// Los minutos se redondean hacia arriba para no mostrar 0 antes de tiempo.
pub fn format_remaining(secs: i64) -> String {
    if secs < 60 {
        return "en menos de 1 min".to_string();
    }
    let mins = (secs + 59) / 60;
    let (days, hours, minutes) = (mins / 1440, (mins % 1440) / 60, mins % 60);
    if days > 0 {
        if hours == 0 {
            format!("en {days} d")
        } else {
            format!("en {days} d {hours} h")
        }
    } else if hours > 0 {
        if minutes == 0 {
            format!("en {hours} h")
        } else {
            format!("en {hours} h {minutes} min")
        }
    } else {
        format!("en {minutes} min")
    }
}

fn weekday_es(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "lun",
        Weekday::Tue => "mar",
        Weekday::Wed => "mié",
        Weekday::Thu => "jue",
        Weekday::Fri => "vie",
        Weekday::Sat => "sáb",
        Weekday::Sun => "dom",
    }
}

/// `18:42 · en 2 h 13 min`. Si la activación es otro día se antepone `mañana`
/// o el día de la semana (`mié 07:30 · en 1 d 8 h`).
pub fn format_countdown<Tz: TimeZone>(now: &DateTime<Tz>, next: &DateTime<Tz>) -> String {
    let hhmm = format!("{:02}:{:02}", next.hour(), next.minute());
    let today = now.date_naive();
    let day = next.date_naive();
    let when = if day == today {
        hhmm
    } else if today.succ_opt() == Some(day) {
        format!("mañana {hhmm}")
    } else {
        format!("{} {hhmm}", weekday_es(next.weekday()))
    };
    let secs = next
        .clone()
        .signed_duration_since(now.clone())
        .num_seconds();
    format!("{when} · {}", format_remaining(secs))
}

/// Destino de una acción, como en `config.toml`.
pub fn target_text(target: &Target) -> String {
    match target {
        Target::All => "todos".to_string(),
        Target::Index(n) => format!("monitor {n}"),
        Target::Alias(a) => a.clone(),
        Target::Id(id) => id.0.clone(),
    }
}

/// `80 %`, `+10 %`, `-20 %`.
pub fn level_text(level: Level) -> String {
    match level {
        Level::Abs(n) => format!("{n} %"),
        Level::Rel(n) => format!("{n:+} %"),
    }
}

/// `todos 80 %` o `principal 50 %, secundario 40 %`.
pub fn actions_text(actions: &[Action]) -> String {
    if actions.is_empty() {
        return "sin cambio de brillo".to_string();
    }
    actions
        .iter()
        .map(|a| format!("{} {}", target_text(&a.target), level_text(a.level)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Brillo y destinos de una regla (o `ejecuta un programa` si solo hace eso).
pub fn rule_brightness_text(rule: &Rule) -> String {
    if rule.actions.is_empty() && rule.run.is_some() {
        "ejecuta un programa".to_string()
    } else {
        actions_text(&rule.actions)
    }
}

fn days_text(days: DaySet) -> String {
    if days == DaySet::ALL {
        return String::new();
    }
    if days == DaySet::WEEKDAYS {
        return "lun-vie".to_string();
    }
    if days == DaySet::WEEKEND {
        return "sab-dom".to_string();
    }
    const NAMES: [(Weekday, &str); 7] = [
        (Weekday::Mon, "lun"),
        (Weekday::Tue, "mar"),
        (Weekday::Wed, "mie"),
        (Weekday::Thu, "jue"),
        (Weekday::Fri, "vie"),
        (Weekday::Sat, "sab"),
        (Weekday::Sun, "dom"),
    ];
    NAMES
        .iter()
        .filter(|(d, _)| days.contains(*d))
        .map(|(_, n)| *n)
        .collect::<Vec<_>>()
        .join(",")
}

/// Disparador con la sintaxis de `config.toml` (`07:30 lun-vie`, `atardecer+30`).
pub fn trigger_text(trigger: &Trigger) -> String {
    let with_days = |base: String, days: &DaySet| {
        let d = days_text(*days);
        if d.is_empty() {
            base
        } else {
            format!("{base} {d}")
        }
    };
    match trigger {
        Trigger::Time { at, days } => {
            with_days(format!("{:02}:{:02}", at.hour(), at.minute()), days)
        }
        Trigger::Sun {
            kind,
            offset_min,
            days,
        } => {
            let name = match kind {
                SunKind::Sunrise => "amanecer",
                SunKind::Sunset => "atardecer",
            };
            let base = if *offset_min == 0 {
                name.to_string()
            } else {
                format!("{name}{offset_min:+}")
            };
            with_days(base, days)
        }
        Trigger::Startup => "inicio".to_string(),
        Trigger::Unlock => "desbloqueo".to_string(),
        Trigger::Resume => "reanudar".to_string(),
        Trigger::DisplayChange => "cambio_monitores".to_string(),
        Trigger::Foreground { exe } => format!("app:{exe}"),
        Trigger::Hotkey { combo } => format!("atajo:{combo}"),
    }
}

/// Fila de la lista de reglas del panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleRow {
    /// Nombre (clave de `reglas-deshabilitadas.json`).
    pub name: String,
    /// Disparador legible.
    pub trigger: String,
    /// Brillo y destinos.
    pub brightness: String,
    /// `false` si el usuario la apagó.
    pub enabled: bool,
}

impl RuleRow {
    /// Segunda línea de la fila: `07:30 lun-vie · todos 80 %`.
    pub fn detail(&self) -> String {
        format!("{} · {}", self.trigger, self.brightness)
    }
}

/// Botón de perfil: posición en `[perfiles]` y rótulo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileButton {
    /// Índice del perfil (el mismo que usa `MenuAction::Profile`).
    pub index: usize,
    /// Nombre del perfil.
    pub label: String,
}

/// Un botón por perfil, hasta [`MAX_PROFILES_SHOWN`]. Sin `[perfiles]` la
/// lista está vacía y el panel no dibuja la fila.
pub fn profile_buttons(names: &[String]) -> Vec<ProfileButton> {
    names
        .iter()
        .take(MAX_PROFILES_SHOWN)
        .enumerate()
        .map(|(index, label)| ProfileButton {
            index,
            label: label.clone(),
        })
        .collect()
}

/// Lo que la sección necesita saber de la config (copia para la UI).
#[derive(Clone, Debug, PartialEq)]
pub struct AutoConfig {
    /// Todas las reglas de `config.toml`, incluidas las apagadas.
    pub rules: Vec<Rule>,
    /// Nombres de reglas apagadas desde el panel.
    pub disabled: BTreeSet<String>,
    /// `manual_override` de `[general]` (motivo del override).
    pub manual_override: ManualOverride,
    /// Nombres de `[perfiles]`, en orden.
    pub profiles: Vec<String>,
}

impl Default for AutoConfig {
    fn default() -> Self {
        AutoConfig {
            rules: Vec::new(),
            disabled: BTreeSet::new(),
            manual_override: ManualOverride::HastaSiguienteRegla,
            profiles: Vec::new(),
        }
    }
}

impl AutoConfig {
    /// Copia lo necesario de la config **completa** (sin excluir reglas).
    pub fn from_config(cfg: &Config, disabled: BTreeSet<String>) -> Self {
        AutoConfig {
            rules: cfg.reglas.clone(),
            disabled,
            manual_override: cfg.general.manual_override,
            profiles: cfg.perfiles.iter().map(|p| p.nombre.clone()).collect(),
        }
    }

    /// `true` si la regla no está apagada.
    pub fn is_enabled(&self, name: &str) -> bool {
        !self.disabled.contains(name)
    }

    /// Enciende o apaga `name`. Devuelve `true` si el conjunto cambió.
    pub fn set_enabled(&mut self, name: &str, enabled: bool) -> bool {
        if enabled {
            self.disabled.remove(name)
        } else {
            self.disabled.insert(name.to_owned())
        }
    }

    /// Reglas que rigen: las del archivo menos las apagadas (y las que el
    /// propio `config.toml` marca como deshabilitadas).
    pub fn active_rules(&self) -> Vec<Rule> {
        self.rules
            .iter()
            .filter(|r| self.is_enabled(&r.name))
            .cloned()
            .collect()
    }

    /// Filas de la lista de reglas (todas, con su casilla).
    pub fn rule_rows(&self) -> Vec<RuleRow> {
        self.rules
            .iter()
            .map(|r| RuleRow {
                name: r.name.clone(),
                trigger: trigger_text(&r.trigger),
                brightness: rule_brightness_text(r),
                enabled: self.is_enabled(&r.name),
            })
            .collect()
    }

    /// Botones de perfil.
    pub fn profile_buttons(&self) -> Vec<ProfileButton> {
        profile_buttons(&self.profiles)
    }

    /// Identifica la forma del panel: si cambia, hay que rearmarlo. No
    /// incluye el estado de las casillas.
    pub fn layout_key(&self) -> (Vec<String>, Vec<String>) {
        (
            self.rules.iter().map(|r| r.name.clone()).collect(),
            self.profiles.clone(),
        )
    }
}

/// Textos que muestra la sección, ya formateados.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoView {
    /// `Estado: Activa`.
    pub status: String,
    /// `Vigente: mañana · todos 80 %`.
    pub current: String,
    /// `Próxima: 18:42 · en 2 h 13 min`.
    pub next: String,
    /// `Pausar` o `Reanudar`.
    pub pause_label: &'static str,
}

/// Arma los textos de la sección para el instante `now`. No toca monitores ni
/// DDC: solo el planificador sobre las reglas en memoria.
pub fn build_view<Tz: TimeZone>(
    cfg: &AutoConfig,
    status: EngineStatus,
    now: DateTime<Tz>,
) -> AutoView {
    let rules = cfg.active_rules();
    let current = match scheduler::vigente(&rules, now.clone()) {
        Some(r) => format!("Vigente: {} · {}", r.name, rule_brightness_text(r)),
        None => "Vigente: ninguna regla".to_string(),
    };
    let next = match scheduler::proximo(&rules, now.clone()) {
        Some(t) => format!("Próxima: {}", format_countdown(&now, &t)),
        None => "Próxima: sin activaciones".to_string(),
    };
    AutoView {
        status: format!("Estado: {}", status_text(status, cfg.manual_override)),
        current,
        next,
        pause_label: pause_button_label(status.paused),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brillo_core::config;
    use brillo_core::ipc::IpcResponse;
    use brillo_core::model::{MonitorId, RunSpec};
    use chrono::{FixedOffset, NaiveTime};

    fn tz() -> FixedOffset {
        FixedOffset::west_opt(3 * 3600).unwrap()
    }

    fn at(day: u32, h: u32, m: u32, s: u32) -> DateTime<FixedOffset> {
        // Enero de 2027: el 11 es lunes.
        tz().with_ymd_and_hms(2027, 1, day, h, m, s).unwrap()
    }

    fn abs(target: Target, n: u8) -> Action {
        Action {
            target,
            level: Level::Abs(n),
            fade_ms: 0,
        }
    }

    fn rule_at(name: &str, h: u32, m: u32, days: DaySet, actions: Vec<Action>) -> Rule {
        Rule {
            name: name.into(),
            trigger: Trigger::Time {
                at: NaiveTime::from_hms_opt(h, m, 0).unwrap(),
                days,
            },
            actions,
            run: None,
            enabled: true,
        }
    }

    fn cfg_dos_reglas() -> AutoConfig {
        AutoConfig {
            rules: vec![
                rule_at("mañana", 7, 30, DaySet::ALL, vec![abs(Target::All, 80)]),
                rule_at(
                    "noche",
                    22,
                    30,
                    DaySet::ALL,
                    vec![abs(Target::Alias("principal".into()), 25)],
                ),
            ],
            ..AutoConfig::default()
        }
    }

    fn st(paused: bool, override_active: bool) -> EngineStatus {
        EngineStatus {
            paused,
            override_active,
        }
    }

    // ------------------------------------------------------------ estado

    #[test]
    fn estado_activa_pausa_y_override_con_sus_tres_motivos() {
        let hasta = ManualOverride::HastaSiguienteRegla;
        assert_eq!(status_text(st(false, false), hasta), "Activa");
        assert_eq!(status_text(st(true, false), hasta), "En pausa");
        assert_eq!(
            status_text(st(false, true), hasta),
            "Override manual (hasta la próxima regla)"
        );
        assert_eq!(
            status_text(st(false, true), ManualOverride::Minutos(60)),
            "Override manual (60 min)"
        );
        assert_eq!(
            status_text(st(false, true), ManualOverride::Nunca),
            "Override manual (manual)"
        );
    }

    #[test]
    fn la_pausa_gana_al_override() {
        assert_eq!(st(true, true).mode(), AutoMode::Paused);
        assert_eq!(st(false, true).mode(), AutoMode::Override);
        assert_eq!(st(false, false).mode(), AutoMode::Active);
        assert_eq!(
            status_text(st(true, true), ManualOverride::Minutos(5)),
            "En pausa"
        );
    }

    #[test]
    fn rotulo_del_boton_de_pausa() {
        assert_eq!(pause_button_label(false), "Pausar");
        assert_eq!(pause_button_label(true), "Reanudar");
    }

    #[test]
    fn estado_desde_la_respuesta_status_del_motor() {
        let ok = IpcResponse {
            ok: true,
            code: 0,
            data: serde_json::json!({"paused": true, "override": false, "rule": "x", "app": null}),
            error: None,
        };
        assert_eq!(EngineStatus::from_response(&ok), Some(st(true, false)));
        let sin_campos = IpcResponse {
            data: serde_json::json!({"paused": true}),
            ..ok.clone()
        };
        assert_eq!(EngineStatus::from_response(&sin_campos), None);
        let error = IpcResponse {
            ok: false,
            code: 4,
            data: serde_json::Value::Null,
            error: Some("x".into()),
        };
        assert_eq!(EngineStatus::from_response(&error), None);
    }

    // ---------------------------------------------------- cuenta regresiva

    #[test]
    fn restante_en_minutos_horas_y_dias() {
        assert_eq!(format_remaining(-5), "en menos de 1 min");
        assert_eq!(format_remaining(0), "en menos de 1 min");
        assert_eq!(format_remaining(59), "en menos de 1 min");
        assert_eq!(format_remaining(60), "en 1 min");
        assert_eq!(format_remaining(61), "en 2 min"); // redondea hacia arriba
        assert_eq!(format_remaining(45 * 60), "en 45 min");
        assert_eq!(format_remaining(2 * 3600 + 13 * 60), "en 2 h 13 min");
        assert_eq!(format_remaining(2 * 3600), "en 2 h");
        assert_eq!(format_remaining(26 * 3600), "en 1 d 2 h");
        assert_eq!(format_remaining(48 * 3600), "en 2 d");
    }

    #[test]
    fn cuenta_regresiva_el_mismo_dia() {
        // Ejemplo del contrato: 18:42, faltando 2 h 13 min.
        let now = at(12, 16, 29, 0);
        let next = at(12, 18, 42, 0);
        assert_eq!(format_countdown(&now, &next), "18:42 · en 2 h 13 min");
    }

    #[test]
    fn cuenta_regresiva_con_cambio_de_dia() {
        // Mañana.
        let now = at(12, 23, 0, 0);
        assert_eq!(
            format_countdown(&now, &at(13, 7, 30, 0)),
            "mañana 07:30 · en 8 h 30 min"
        );
        // A un segundo de medianoche: sigue siendo "mañana".
        let casi = at(12, 23, 59, 30);
        assert_eq!(
            format_countdown(&casi, &at(13, 0, 0, 0)),
            "mañana 00:00 · en menos de 1 min"
        );
        // Dos días después: día de la semana (el 14 de enero de 2027 es jueves).
        assert_eq!(
            format_countdown(&now, &at(14, 7, 30, 0)),
            "jue 07:30 · en 1 d 8 h"
        );
        // Cambio de mes.
        let fin = tz().with_ymd_and_hms(2027, 1, 31, 22, 0, 0).unwrap();
        let sig = tz().with_ymd_and_hms(2027, 2, 1, 7, 0, 0).unwrap();
        assert_eq!(format_countdown(&fin, &sig), "mañana 07:00 · en 9 h");
    }

    // ------------------------------------------------------------- textos

    #[test]
    fn textos_de_brillo_y_destinos() {
        assert_eq!(actions_text(&[abs(Target::All, 80)]), "todos 80 %");
        let varios = [
            abs(Target::Alias("principal".into()), 50),
            Action {
                target: Target::Alias("secundario".into()),
                level: Level::Rel(-20),
                fade_ms: 0,
            },
            Action {
                target: Target::Index(3),
                level: Level::Rel(10),
                fade_ms: 0,
            },
            abs(Target::Id(MonitorId("SAM-7123-DP1".into())), 5),
        ];
        assert_eq!(
            actions_text(&varios),
            "principal 50 %, secundario -20 %, monitor 3 +10 %, SAM-7123-DP1 5 %"
        );
        assert_eq!(actions_text(&[]), "sin cambio de brillo");
        let mut solo_run = rule_at("x", 1, 0, DaySet::ALL, vec![]);
        solo_run.run = Some(RunSpec::new("a.bat"));
        assert_eq!(rule_brightness_text(&solo_run), "ejecuta un programa");
    }

    #[test]
    fn textos_de_disparadores() {
        let t = |h, m, days| Trigger::Time {
            at: NaiveTime::from_hms_opt(h, m, 0).unwrap(),
            days,
        };
        assert_eq!(trigger_text(&t(7, 30, DaySet::ALL)), "07:30");
        assert_eq!(trigger_text(&t(7, 5, DaySet::WEEKDAYS)), "07:05 lun-vie");
        assert_eq!(trigger_text(&t(9, 0, DaySet::WEEKEND)), "09:00 sab-dom");
        let lista = DaySet::NONE
            .with(Weekday::Mon)
            .with(Weekday::Wed)
            .with(Weekday::Fri);
        assert_eq!(trigger_text(&t(8, 0, lista)), "08:00 lun,mie,vie");
        let sol = |kind, offset_min| Trigger::Sun {
            kind,
            offset_min,
            days: DaySet::ALL,
        };
        assert_eq!(trigger_text(&sol(SunKind::Sunset, 30)), "atardecer+30");
        assert_eq!(trigger_text(&sol(SunKind::Sunrise, -15)), "amanecer-15");
        assert_eq!(trigger_text(&sol(SunKind::Sunrise, 0)), "amanecer");
        assert_eq!(trigger_text(&Trigger::Unlock), "desbloqueo");
        assert_eq!(trigger_text(&Trigger::Startup), "inicio");
        assert_eq!(trigger_text(&Trigger::Resume), "reanudar");
        assert_eq!(trigger_text(&Trigger::DisplayChange), "cambio_monitores");
        assert_eq!(
            trigger_text(&Trigger::Foreground {
                exe: "a.exe".into()
            }),
            "app:a.exe"
        );
    }

    // ---------------------------------------------------------- la vista

    #[test]
    fn vista_con_regla_vigente_y_proxima_activacion() {
        let cfg = cfg_dos_reglas();
        let v = build_view(&cfg, st(false, false), at(12, 10, 0, 0));
        assert_eq!(v.status, "Estado: Activa");
        assert_eq!(v.current, "Vigente: mañana · todos 80 %");
        assert_eq!(v.next, "Próxima: 22:30 · en 12 h 30 min");
        assert_eq!(v.pause_label, "Pausar");
    }

    #[test]
    fn vista_en_pausa_y_con_override() {
        let cfg = cfg_dos_reglas();
        let p = build_view(&cfg, st(true, false), at(12, 10, 0, 0));
        assert_eq!(p.status, "Estado: En pausa");
        assert_eq!(p.pause_label, "Reanudar");
        let o = build_view(&cfg, st(false, true), at(12, 10, 0, 0));
        assert_eq!(o.status, "Estado: Override manual (hasta la próxima regla)");
        assert_eq!(o.pause_label, "Pausar");
    }

    #[test]
    fn vista_sin_reglas() {
        let v = build_view(&AutoConfig::default(), st(false, false), at(12, 10, 0, 0));
        assert_eq!(v.current, "Vigente: ninguna regla");
        assert_eq!(v.next, "Próxima: sin activaciones");
    }

    #[test]
    fn una_regla_apagada_no_es_vigente_ni_proxima() {
        let mut cfg = cfg_dos_reglas();
        assert!(cfg.set_enabled("noche", false));
        // 23:00: sin "noche" sigue vigente "mañana" y la próxima es mañana 07:30.
        let v = build_view(&cfg, st(false, false), at(12, 23, 0, 0));
        assert_eq!(v.current, "Vigente: mañana · todos 80 %");
        assert_eq!(v.next, "Próxima: mañana 07:30 · en 8 h 30 min");
        // Con todas apagadas no hay nada.
        cfg.set_enabled("mañana", false);
        let v = build_view(&cfg, st(false, false), at(12, 23, 0, 0));
        assert_eq!(v.current, "Vigente: ninguna regla");
        assert_eq!(v.next, "Próxima: sin activaciones");
    }

    #[test]
    fn la_vista_con_la_config_de_ejemplo_no_falla() {
        let cfg = config::parse(config::default_config()).unwrap();
        let ac = AutoConfig::from_config(&cfg, BTreeSet::new());
        let v = build_view(&ac, st(false, false), at(12, 10, 0, 0));
        assert!(v.current.starts_with("Vigente: "));
        assert!(v.next.starts_with("Próxima: "));
        assert!(v.next.contains(" · en "), "{}", v.next);
    }

    // ------------------------------------------------------------ toggles

    #[test]
    fn toggles_de_reglas_y_filas() {
        let mut cfg = cfg_dos_reglas();
        assert!(cfg.rule_rows().iter().all(|r| r.enabled));
        assert!(cfg.set_enabled("noche", false));
        assert!(!cfg.set_enabled("noche", false), "sin cambio");
        assert!(!cfg.is_enabled("noche"));
        let filas = cfg.rule_rows();
        assert_eq!(filas.len(), 2, "la lista muestra también las apagadas");
        assert!(filas[0].enabled && !filas[1].enabled);
        assert_eq!(filas[1].name, "noche");
        assert_eq!(filas[1].detail(), "22:30 · principal 25 %");
        assert_eq!(cfg.active_rules().len(), 1);
        assert!(cfg.set_enabled("noche", true));
        assert_eq!(cfg.active_rules().len(), 2);
        assert!(!cfg.set_enabled("noche", true));
    }

    #[test]
    fn la_clave_de_layout_ignora_el_estado_de_las_casillas() {
        let mut cfg = cfg_dos_reglas();
        let k = cfg.layout_key();
        cfg.set_enabled("noche", false);
        assert_eq!(cfg.layout_key(), k);
        cfg.rules.pop();
        assert_ne!(cfg.layout_key(), k);
    }

    // ------------------------------------------------------------ perfiles

    #[test]
    fn perfiles_un_boton_por_perfil() {
        let cfg = config::parse(config::default_config()).unwrap();
        let ac = AutoConfig::from_config(&cfg, BTreeSet::new());
        let botones = ac.profile_buttons();
        assert_eq!(botones.len(), cfg.perfiles.len());
        assert!(botones.len() >= 2, "el ejemplo trae cine y trabajo");
        assert_eq!(botones[0].index, 0);
        assert_eq!(botones[0].label, cfg.perfiles[0].nombre);
        assert_eq!(botones[1].index, 1);
    }

    #[test]
    fn sin_perfiles_no_hay_botones() {
        let sin = "[general]\nlatitud = -33.45\nlongitud = -70.67\n";
        let cfg = config::parse(sin).unwrap();
        assert!(cfg.perfiles.is_empty());
        let ac = AutoConfig::from_config(&cfg, BTreeSet::new());
        assert!(ac.profile_buttons().is_empty());
        assert!(profile_buttons(&[]).is_empty());
    }

    #[test]
    fn los_botones_de_perfil_tienen_tope() {
        let nombres: Vec<String> = (0..30).map(|i| format!("p{i}")).collect();
        let b = profile_buttons(&nombres);
        assert_eq!(b.len(), MAX_PROFILES_SHOWN);
        assert_eq!(b[MAX_PROFILES_SHOWN - 1].index, MAX_PROFILES_SHOWN - 1);
    }
}
