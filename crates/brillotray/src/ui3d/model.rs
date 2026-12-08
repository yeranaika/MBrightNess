//! Modelo puro del panel y del menú (sin Win32, se prueba en Linux).

use brillo_core::model::{Action, Level, MonitorId, MonitorInfo, Target};

/// Largo máximo útil del tooltip de `Shell_NotifyIconW` (`szTip` = 128 con NUL).
pub const TOOLTIP_MAX_CHARS: usize = 127;

/// Fila del panel: un monitor con su trackbar (RF-06).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelRow {
    /// ID estable del monitor al que apunta el slider.
    pub id: MonitorId,
    /// Texto de la fila: número y alias o nombre amigable.
    pub label: String,
    /// `false` si el monitor no responde a DDC/CI (RF-05): slider deshabilitado.
    pub enabled: bool,
    /// Porcentaje mostrado, 0..=100.
    pub percent: u8,
}

impl PanelRow {
    /// Texto del porcentaje (o `sin DDC/CI` si la fila está deshabilitada).
    pub fn percent_text(&self) -> String {
        if self.enabled {
            format!("{} %", self.percent)
        } else {
            "sin DDC/CI".to_string()
        }
    }
}

/// Estado del panel: filas y casilla "Mover juntos".
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PanelModel {
    /// Una fila por monitor, en el orden de `MonitorInfo::index`.
    pub rows: Vec<PanelRow>,
    /// Casilla "Mover juntos": un slider arrastra a todos los habilitados.
    pub link_all: bool,
}

impl PanelModel {
    /// Construye el modelo desde la lista del backend.
    pub fn from_monitors(monitors: &[MonitorInfo], link_all: bool) -> Self {
        let rows = monitors
            .iter()
            .map(|m| PanelRow {
                id: m.id.clone(),
                label: monitor_label(m),
                enabled: m.ddc,
                percent: m.brightness.unwrap_or(0).min(100),
            })
            .collect();
        PanelModel { rows, link_all }
    }

    /// Mueve el slider `row` a `pct` y devuelve las filas afectadas.
    ///
    /// Con "Mover juntos" afecta a todas las filas habilitadas; si no, solo a
    /// la tocada. Una fila deshabilitada o inexistente no cambia nada.
    pub fn set_percent(&mut self, row: usize, pct: u8) -> Vec<usize> {
        let pct = pct.min(100);
        match self.rows.get(row) {
            Some(r) if r.enabled => {}
            _ => return Vec::new(),
        }
        let mut affected = Vec::new();
        for (i, r) in self.rows.iter_mut().enumerate() {
            if r.enabled && (self.link_all || i == row) {
                r.percent = pct;
                affected.push(i);
            }
        }
        affected
    }

    /// Copia de `other` los porcentajes de las filas habilitadas y la casilla
    /// "Mover juntos" (panel y ventana de ajustes comparten estado, T14).
    /// Devuelve las filas cuyo porcentaje cambió. Si las filas no coinciden
    /// (otro número de monitores) no toca nada.
    pub fn sync_from(&mut self, other: &PanelModel) -> Vec<usize> {
        self.link_all = other.link_all;
        if self.rows.len() != other.rows.len() {
            return Vec::new();
        }
        let mut changed = Vec::new();
        for (i, (mine, theirs)) in self.rows.iter_mut().zip(&other.rows).enumerate() {
            if mine.enabled && mine.percent != theirs.percent {
                mine.percent = theirs.percent;
                changed.push(i);
            }
        }
        changed
    }

    /// Convierte pares `(fila, porcentaje)` en acciones absolutas por ID
    /// (sin fade: es un cambio manual, RF-14).
    pub fn actions_for(&self, changes: &[(usize, u8)]) -> Vec<Action> {
        changes
            .iter()
            .filter_map(|&(row, pct)| {
                let r = self.rows.get(row).filter(|r| r.enabled)?;
                Some(Action {
                    target: Target::Id(r.id.clone()),
                    level: Level::Abs(pct.min(100)),
                    fade_ms: 0,
                })
            })
            .collect()
    }
}

/// Texto de la fila de un monitor: `"1  Nombre"` (alias si existe).
pub fn monitor_label(m: &MonitorInfo) -> String {
    let name = m
        .alias
        .as_deref()
        .filter(|a| !a.is_empty())
        .unwrap_or(&m.name);
    format!("{}  {}", m.index, name)
}

/// Tooltip del icono con el brillo actual de cada monitor (RF-06 / T7).
pub fn tooltip(monitors: &[MonitorInfo]) -> String {
    let mut text = String::from("MBrightNess");
    if monitors.is_empty() {
        text.push_str(" — sin monitores");
    } else {
        text.push_str(" — ");
        let parts: Vec<String> = monitors
            .iter()
            .map(|m| match (m.ddc, m.brightness) {
                (true, Some(b)) => format!("{}: {} %", m.index, b.min(100)),
                (true, None) => format!("{}: ?", m.index),
                (false, _) => format!("{}: sin DDC/CI", m.index),
            })
            .collect();
        text.push_str(&parts.join(" · "));
    }
    truncate_chars(&text, TOOLTIP_MAX_CHARS)
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Acción del menú contextual (RF-08, RF-23).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    /// Abrir el panel de sliders.
    OpenPanel,
    /// Pausar o reanudar la automatización.
    TogglePause,
    /// Aplicar ahora las reglas vigentes.
    ApplyNow,
    /// Abrir `config.toml` en el editor.
    EditRules,
    /// Abrir la carpeta de logs.
    OpenLogs,
    /// Activar o desactivar "Iniciar con Windows".
    ToggleAutostart,
    /// Salir de la app.
    Quit,
    /// Aplicar el perfil número `n` (posición en `[perfiles]`).
    Profile(usize),
    /// Abrir la ventana de ajustes independiente (T14).
    OpenSettings,
}

impl MenuAction {
    /// Primer identificador de comando de menú.
    pub const CMD_BASE: u32 = 1000;
    /// Primer identificador de los perfiles.
    pub const PROFILE_BASE: u32 = 2000;

    /// Identificador de comando para `AppendMenuW` / `TrackPopupMenu`.
    pub fn cmd(self) -> u32 {
        match self {
            MenuAction::OpenPanel => Self::CMD_BASE,
            MenuAction::TogglePause => Self::CMD_BASE + 1,
            MenuAction::ApplyNow => Self::CMD_BASE + 2,
            MenuAction::EditRules => Self::CMD_BASE + 3,
            MenuAction::OpenLogs => Self::CMD_BASE + 4,
            MenuAction::ToggleAutostart => Self::CMD_BASE + 5,
            MenuAction::Quit => Self::CMD_BASE + 6,
            MenuAction::OpenSettings => Self::CMD_BASE + 7,
            MenuAction::Profile(n) => Self::PROFILE_BASE + n as u32,
        }
    }

    /// `true` solo para el ítem que termina la app: abrir o cerrar ajustes
    /// nunca la termina (T14).
    pub fn quits_app(self) -> bool {
        self == MenuAction::Quit
    }

    /// Inverso de [`MenuAction::cmd`].
    pub fn from_cmd(cmd: u32) -> Option<Self> {
        Some(match cmd {
            c if c == Self::CMD_BASE => MenuAction::OpenPanel,
            c if c == Self::CMD_BASE + 1 => MenuAction::TogglePause,
            c if c == Self::CMD_BASE + 2 => MenuAction::ApplyNow,
            c if c == Self::CMD_BASE + 3 => MenuAction::EditRules,
            c if c == Self::CMD_BASE + 4 => MenuAction::OpenLogs,
            c if c == Self::CMD_BASE + 5 => MenuAction::ToggleAutostart,
            c if c == Self::CMD_BASE + 6 => MenuAction::Quit,
            c if c == Self::CMD_BASE + 7 => MenuAction::OpenSettings,
            c if c >= Self::PROFILE_BASE => MenuAction::Profile((c - Self::PROFILE_BASE) as usize),
            _ => return None,
        })
    }
}

/// Entrada del menú contextual.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    /// Ítem con texto y marca opcional.
    Item {
        /// Qué hace al elegirlo.
        action: MenuAction,
        /// Texto visible.
        label: String,
        /// Muestra una marca de verificación.
        checked: bool,
    },
    /// Línea separadora.
    Separator,
}

/// Arma el menú de RF-08 más los perfiles de `[perfiles]` (RF-23).
///
/// Con la automatización en pausa el ítem pasa a "Reanudar automatización".
pub fn menu_entries(profiles: &[String], paused: bool, autostart: bool) -> Vec<MenuEntry> {
    let item = |action, label: &str, checked| MenuEntry::Item {
        action,
        label: label.to_string(),
        checked,
    };
    let mut v = vec![
        item(MenuAction::OpenPanel, "Abrir panel", false),
        item(MenuAction::OpenSettings, "Ajustes", false),
    ];
    if !profiles.is_empty() {
        v.push(MenuEntry::Separator);
        for (i, name) in profiles.iter().enumerate() {
            v.push(MenuEntry::Item {
                action: MenuAction::Profile(i),
                label: format!("Perfil: {name}"),
                checked: false,
            });
        }
    }
    v.push(MenuEntry::Separator);
    let pause_label = if paused {
        "Reanudar automatización"
    } else {
        "Pausar automatización"
    };
    v.push(item(MenuAction::TogglePause, pause_label, paused));
    v.push(item(MenuAction::ApplyNow, "Aplicar reglas ahora", false));
    v.push(item(MenuAction::EditRules, "Editar reglas", false));
    v.push(item(MenuAction::OpenLogs, "Abrir carpeta de logs", false));
    v.push(MenuEntry::Separator);
    v.push(item(
        MenuAction::ToggleAutostart,
        "Iniciar con Windows",
        autostart,
    ));
    v.push(item(MenuAction::Quit, "Salir", false));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(index: u8, alias: Option<&str>, ddc: bool, b: Option<u8>) -> MonitorInfo {
        MonitorInfo {
            index,
            id: MonitorId(format!("MON-{index}")),
            alias: alias.map(str::to_string),
            name: format!("Pantalla {index}"),
            ddc,
            brightness: b,
        }
    }

    fn dos() -> Vec<MonitorInfo> {
        vec![
            mon(1, Some("principal"), true, Some(80)),
            mon(2, None, true, Some(40)),
        ]
    }

    #[test]
    fn filas_desde_monitores() {
        let m = PanelModel::from_monitors(&dos(), false);
        assert_eq!(m.rows.len(), 2);
        assert_eq!(m.rows[0].label, "1  principal");
        assert_eq!(m.rows[1].label, "2  Pantalla 2");
        assert_eq!(m.rows[1].percent, 40);
        assert_eq!(m.rows[0].percent_text(), "80 %");
    }

    #[test]
    fn monitor_sin_ddc_aparece_deshabilitado() {
        let mons = vec![mon(1, None, true, Some(50)), mon(2, None, false, None)];
        let mut m = PanelModel::from_monitors(&mons, true);
        assert!(!m.rows[1].enabled);
        assert_eq!(m.rows[1].percent_text(), "sin DDC/CI");
        // Tocar la fila deshabilitada no hace nada ni genera acciones.
        assert!(m.set_percent(1, 70).is_empty());
        assert!(m.actions_for(&[(1, 70)]).is_empty());
        // Mover juntos no arrastra al monitor sin DDC.
        assert_eq!(m.set_percent(0, 10), vec![0]);
        assert_eq!(m.rows[1].percent, 0);
    }

    #[test]
    fn sin_mover_juntos_solo_la_fila_tocada() {
        let mut m = PanelModel::from_monitors(&dos(), false);
        assert_eq!(m.set_percent(1, 25), vec![1]);
        assert_eq!(m.rows[0].percent, 80);
        assert_eq!(m.rows[1].percent, 25);
    }

    #[test]
    fn mover_juntos_mueve_todos_los_habilitados() {
        let mut m = PanelModel::from_monitors(&dos(), true);
        assert_eq!(m.set_percent(0, 60), vec![0, 1]);
        assert!(m.rows.iter().all(|r| r.percent == 60));
    }

    #[test]
    fn porcentaje_se_acota_a_100() {
        let mut m = PanelModel::from_monitors(&dos(), false);
        m.set_percent(0, 250);
        assert_eq!(m.rows[0].percent, 100);
        let a = m.actions_for(&[(0, 250)]);
        assert_eq!(a[0].level, Level::Abs(100));
    }

    #[test]
    fn acciones_son_absolutas_por_id_sin_fade() {
        let m = PanelModel::from_monitors(&dos(), false);
        let a = m.actions_for(&[(1, 33), (9, 5)]);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].target, Target::Id(MonitorId("MON-2".into())));
        assert_eq!(a[0].level, Level::Abs(33));
        assert_eq!(a[0].fade_ms, 0);
    }

    #[test]
    fn sync_from_copia_porcentajes_y_mover_juntos() {
        // Panel y ventana de ajustes: mover un slider en uno actualiza al otro.
        let mut panel = PanelModel::from_monitors(&dos(), false);
        let mut ventana = PanelModel::from_monitors(&dos(), false);
        panel.set_percent(1, 10);
        assert_eq!(ventana.sync_from(&panel), vec![1]);
        assert_eq!(ventana, panel);
        // Y al revés, con "Mover juntos".
        ventana.link_all = true;
        ventana.set_percent(0, 55);
        assert_eq!(panel.sync_from(&ventana), vec![0, 1]);
        assert!(panel.link_all);
        assert!(panel.rows.iter().all(|r| r.percent == 55));
        // Sin cambios no hay nada que repintar.
        assert!(panel.sync_from(&ventana).is_empty());
    }

    #[test]
    fn sync_from_respeta_filas_sin_ddc_y_distinto_numero_de_monitores() {
        let mons = vec![mon(1, None, true, Some(50)), mon(2, None, false, None)];
        let mut a = PanelModel::from_monitors(&mons, false);
        let mut b = PanelModel::from_monitors(&mons, false);
        b.rows[1].percent = 90;
        b.rows[0].percent = 20;
        assert_eq!(a.sync_from(&b), vec![0]);
        assert_eq!(a.rows[1].percent, 0, "la fila sin DDC no se toca");
        let uno = vec![mon(1, None, true, Some(80))];
        let mut c = PanelModel::from_monitors(&uno, false);
        assert!(c.sync_from(&a).is_empty());
        assert_eq!(c.rows[0].percent, 80);
    }

    #[test]
    fn solo_salir_termina_la_app() {
        assert!(MenuAction::Quit.quits_app());
        for a in [
            MenuAction::OpenPanel,
            MenuAction::OpenSettings,
            MenuAction::TogglePause,
            MenuAction::ApplyNow,
            MenuAction::EditRules,
            MenuAction::OpenLogs,
            MenuAction::ToggleAutostart,
            MenuAction::Profile(0),
        ] {
            assert!(!a.quits_app(), "{a:?}");
        }
    }

    #[test]
    fn tooltip_muestra_brillo_actual() {
        assert_eq!(tooltip(&dos()), "MBrightNess — 1: 80 % · 2: 40 %");
        assert_eq!(tooltip(&[]), "MBrightNess — sin monitores");
        let t = tooltip(&[mon(1, None, false, None), mon(2, None, true, None)]);
        assert_eq!(t, "MBrightNess — 1: sin DDC/CI · 2: ?");
    }

    #[test]
    fn tooltip_no_pasa_de_127_caracteres() {
        let many: Vec<MonitorInfo> = (1..=40).map(|i| mon(i, None, true, Some(50))).collect();
        let t = tooltip(&many);
        assert_eq!(t.chars().count(), TOOLTIP_MAX_CHARS);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn menu_tiene_los_items_de_rf08_en_orden() {
        let e = menu_entries(&[], false, false);
        let labels: Vec<&str> = e
            .iter()
            .filter_map(|x| match x {
                MenuEntry::Item { label, .. } => Some(label.as_str()),
                MenuEntry::Separator => None,
            })
            .collect();
        assert_eq!(
            labels,
            [
                "Abrir panel",
                "Ajustes",
                "Pausar automatización",
                "Aplicar reglas ahora",
                "Editar reglas",
                "Abrir carpeta de logs",
                "Iniciar con Windows",
                "Salir"
            ]
        );
    }

    #[test]
    fn menu_incluye_perfiles_y_estados() {
        let perfiles = vec!["cine".to_string(), "trabajo".to_string()];
        let e = menu_entries(&perfiles, true, true);
        assert!(e.contains(&MenuEntry::Item {
            action: MenuAction::Profile(1),
            label: "Perfil: trabajo".into(),
            checked: false
        }));
        assert!(e.contains(&MenuEntry::Item {
            action: MenuAction::TogglePause,
            label: "Reanudar automatización".into(),
            checked: true
        }));
        assert!(e.contains(&MenuEntry::Item {
            action: MenuAction::ToggleAutostart,
            label: "Iniciar con Windows".into(),
            checked: true
        }));
    }

    #[test]
    fn comandos_de_menu_ida_y_vuelta() {
        let all = [
            MenuAction::OpenPanel,
            MenuAction::TogglePause,
            MenuAction::ApplyNow,
            MenuAction::EditRules,
            MenuAction::OpenLogs,
            MenuAction::ToggleAutostart,
            MenuAction::Quit,
            MenuAction::OpenSettings,
            MenuAction::Profile(0),
            MenuAction::Profile(7),
        ];
        for a in all {
            assert_eq!(MenuAction::from_cmd(a.cmd()), Some(a));
        }
        assert_eq!(MenuAction::from_cmd(0), None);
        assert_eq!(MenuAction::from_cmd(1500), None);
    }
}
