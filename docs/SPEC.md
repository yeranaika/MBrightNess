BrilloTray — Especificación para Hermes
5 dic 2026 · @yera
Resumen y decisiones
BrilloTray es una app de bandeja para Windows 10/11 hecha en Rust. Controla el brillo de cada monitor por DDC/CI, lo automatiza con reglas en un archivo config.toml y expone una CLI y una tubería con nombre (named pipe) para que scripts externos la manejen. Meta: un .exe portable de menos de 3 MB que use menos de 15 MB de RAM en reposo.
Por qué Rust y no C#: Hermes corre en el NUC con Debian. En Rust, el núcleo (reglas, planificador, fades, protocolo IPC) compila y se prueba con cargo test en Linux. La parte de Windows se verifica en Linux con cargo check --target x86_64-pc-windows-gnu y solo la prueba final en hardware necesita el PC con Windows. Además, no requiere ningún runtime instalado y gasta mucha menos RAM que una app .NET.
Stack fijo (los subagentes no lo cambian):
Pieza
Elección
Lenguaje
Rust estable, edición 2021, workspace de Cargo
API de Windows
crate windows (oficial de Microsoft), Win32 directo
UI
Win32 nativo: Shell_NotifyIconW para el icono, ventana emergente con controles TRACKBAR_CLASS
Config
TOML con serde + toml
Fechas
chrono (hora local, maneja horario de verano de Chile)
Errores y logs
thiserror, logs propios a archivo rotado (sin tracing para no inflar el binario)
Compilación Windows
x86_64-pc-windows-msvc en el PC; x86_64-pc-windows-gnu para chequeo cruzado en el NUC
Fuera de alcance en la v1: brillo de pantallas internas de notebook (WMI), color o contraste, macOS y Linux, instalador MSI, actualización automática.
Supuestos por verificar (tarea T0 los confirma antes de repartir trabajo):
[ ] Las funciones GetPhysicalMonitorsFromHMONITOR, GetMonitorBrightness, SetMonitorBrightness, GetVCPFeatureAndVCPFeatureReply y SetVCPFeature están en el módulo windows::Win32::Devices::Display y con qué feature flag se activan.
[ ] QueryDisplayConfig + DisplayConfigGetDeviceInfo entregan, para los dos monitores del PC, un nombre amigable y los códigos EDID de fabricante y producto, para armar un ID estable.
[ ] Ambos monitores del PC responden a DDC/CI (prueba rápida con el BrilloTray.exe anterior o con ClickMonitorDDC).
[ ] El binario release con opt-level = "z", lto = true, panic = "abort" y strip = true queda bajo 3 MB.
Requerimientos funcionales
Cada RF tiene un ID que usan las tareas y las pruebas. "Debe" es obligatorio en la v1; "puede" es opcional.
ID
Requerimiento
Cómo se verifica
RF-01
Debe detectar todos los monitores físicos y, para cada uno, mostrar: número (1..n), alias si existe, nombre amigable, ID estable y si soporta DDC/CI.
brillotray list en el PC muestra los 2 monitores con datos correctos
RF-02
El ID estable se arma con fabricante EDID + código de producto + número de conector (ej. SAM-7123-DP1) y no cambia al reiniciar ni al cambiar el monitor principal.
Reiniciar y cambiar el principal; el ID se mantiene
RF-03
Debe leer y fijar el brillo de cada monitor por separado, en porcentaje 0–100, convirtiendo al rango mín/máx que reporta el monitor.
Fijar 0, 50 y 100 en cada monitor por separado
RF-04
Si SetMonitorBrightness falla, debe reintentar con VCP 0x10 (SetVCPFeature). Hasta 3 intentos con 50 ms de espera.
Prueba con backend simulado que falla 2 veces
RF-05
Un monitor sin DDC/CI se muestra deshabilitado, sin romper la app ni el resto de monitores.
Desactivar DDC/CI en el menú de un monitor
RF-06
Clic izquierdo en el icono abre un panel junto a la bandeja con un slider por monitor, su porcentaje y la casilla "Mover juntos". Se cierra al perder el foco o con Esc.
Manual
RF-07
Los cambios del slider se agrupan: se envía al monitor solo el último valor cada 100 ms como máximo, en un hilo aparte. La UI nunca se congela.
Arrastrar rápido 10 s; la UI no se traba y el valor final queda aplicado
RF-08
Clic derecho abre un menú: Abrir panel, Pausar automatización, Aplicar reglas ahora, Editar reglas, Abrir carpeta de logs, Iniciar con Windows, Salir.
Manual
RF-09
Debe aplicar reglas definidas en config.toml (formato en la sección de reglas), con disparadores: hora, amanecer/atardecer con desfase, inicio de la app, desbloqueo de sesión, vuelta de suspensión, cambio de monitores, app en primer plano y atajo de teclado.
Pruebas unitarias del planificador + manual
RF-10
Las reglas pueden apuntar a todos, a un número de monitor o a un alias. El alias se resuelve por ID estable.
Unitarias del parser
RF-11
Las acciones admiten valor absoluto (45) o relativo ("+10", "-10"), con resultado acotado a 0–100.
Unitarias
RF-12
Las transiciones pueden ser graduales (fade_ms). Un fade nuevo sobre el mismo monitor cancela el anterior.
Unitarias del motor de fades + manual
RF-13
Debe recargar config.toml sola al guardarlo (vigilancia del archivo, espera de 500 ms). Si hay error, mantiene la config anterior y muestra un globo con línea y motivo.
Guardar un archivo con error y uno válido
RF-14
Override manual: si el usuario mueve un slider o usa un atajo, la automatización horaria se suspende según manual_override (hasta_siguiente_regla, minutos:N o nunca).
Unitarias + manual
RF-15
Atajos globales configurables. Por defecto Ctrl+Alt+↑ / Ctrl+Alt+↓ suben o bajan 10 % en todos. Si un atajo ya está tomado, se avisa y la app sigue.
Manual
RF-16
Una regla puede ejecutar un programa o script (run) sin abrir ventana, con timeout de 30 s y su salida al log.
Regla que ejecuta un .bat que escribe un archivo
RF-17
CLI con el mismo .exe: list, get, set, apply, pause, resume, reload, status, rule <nombre>. Opción --json para scripts.
Pruebas de CLI
RF-18
Si la app está corriendo, la CLI le habla por la named pipe \\.\pipe\brillotray-<usuario>; si no, actúa directo sobre los monitores.
Ambas rutas probadas
RF-19
Códigos de salida de la CLI: 0 ok, 1 uso incorrecto, 2 monitor no encontrado, 3 fallo DDC, 4 error de config, 5 app no responde.
Pruebas de CLI
RF-20
Opción "Iniciar con Windows" con la clave HKCU\Software\Microsoft\Windows\CurrentVersion\Run. No necesita administrador.
Manual
RF-21
Una sola instancia (mutex con nombre). Abrir el .exe otra vez sin argumentos muestra el panel de la instancia que ya corre.
Manual
RF-22
Log rotado en %LOCALAPPDATA%\BrilloTray\logs: máximo 1 MB por archivo, 3 archivos. Registra reglas aplicadas, errores DDC y eventos del sistema.
Revisar archivo tras 1 día de uso
RF-23
Puede: perfiles con nombre ("día", "noche", "cine") en el menú, que aplican un conjunto de acciones.
Manual
Requerimientos no funcionales
Todos tienen un número y un comando para medirlo; si no se cumple, la tarea no está terminada.
ID
Requerimiento
Meta
Cómo se mide (PowerShell en el PC)
RNF-01
Tamaño del ejecutable release
≤ 3 MB
(Get-Item .\brillotray.exe).Length / 1MB
RNF-02
RAM en reposo (panel cerrado, 10 min)
≤ 15 MB de working set
(Get-Process brillotray).WorkingSet64 / 1MB cada 1 min por 10 min
RNF-03
CPU en reposo
Promedio < 0,1 % en 10 min
Get-Counter '\Process(brillotray)\% Processor Time' -SampleInterval 5 -MaxSamples 120
RNF-04
Sin sondeo activo
El planificador duerme hasta el próximo evento; ningún bucle despierta más de 1 vez por minuto sin motivo
Revisión de código + RNF-03
RNF-05
Arranque
Icono visible en < 300 ms
Measure-Command sobre el arranque + log con marca de tiempo
RNF-06
Apertura del panel
< 150 ms desde el clic
Log con marca de tiempo
RNF-07
Sin dependencias
Ni .NET, ni VC++ Redistributable, ni instalador (CRT enlazado estático: -C target-feature=+crt-static)
Correr en una VM limpia de Windows 10
RNF-08
Sin administrador
Todo funciona como usuario normal
Ejecutar sin elevar
RNF-09
Robustez
Ningún unwrap() ni expect() fuera de pruebas; un monitor que falla no detiene a los otros
cargo clippy -- -D clippy::unwrap_used -D clippy::expect_used
RNF-10
Fugas de handles
Cada GetPhysicalMonitors… tiene su DestroyPhysicalMonitor; handles estables tras 1 000 cambios de brillo
(Get-Process brillotray).HandleCount antes y después
RNF-11
DPI
Panel nítido y bien escalado a 100 %, 125 % y 150 %
Manifest con PerMonitorV2 + prueba manual
RNF-12
Tema
El panel sigue modo claro u oscuro de Windows (registro AppsUseLightTheme)
Manual
RNF-13
Calidad de código
cargo fmt --check, cargo clippy -D warnings y cargo test en verde
CI
RNF-14
Portabilidad
Config en %APPDATA%\BrilloTray\config.toml; si existe config.toml junto al .exe, se usa ese (modo portable)
Prueba de ambos casos
Arquitectura y contratos
La app son cuatro crates en un workspace y tres hilos que se hablan solo por canales. Los contratos de abajo los escribe T0 y ningún subagente los cambia sin pasar por el orquestador; así cada tarea puede avanzar en paralelo contra la misma interfaz.
Estructura de carpetas
brillotray/
├─ Cargo.toml                  # workspace + perfil release
├─ crates/
│  ├─ brillo-core/             # Rust puro, compila y se prueba en Linux
│  │  └─ src/ model.rs backend.rs config.rs scheduler.rs sun.rs fade.rs engine.rs ipc.rs mock.rs
│  ├─ brillo-win/              # solo Windows: DDC, eventos del sistema, pipe, registro
│  │  └─ src/ ddc.rs ids.rs events.rs hotkeys.rs pipe.rs autostart.rs single.rs
│  ├─ brillo-ui/               # solo Windows: icono, menú, panel
│  │  └─ src/ tray.rs menu.rs panel.rs theme.rs icon.rs
│  └─ brillotray/              # binario: main, CLI, cableado
│     ├─ src/ main.rs cli.rs app.rs
│     └─ res/ app.manifest icon.ico build.rs
├─ tests/                      # integración con MockBackend
├─ docs/ config-ejemplo.toml PRUEBAS-HARDWARE.md
└─ .github/workflows/ci.yml
Hilos
1.  Hilo UI (Win32, el principal): icono, menú, panel, atajos y eventos del sistema. Convierte todo en Event y lo manda al motor.
2.  Hilo motor (brillo-core::engine): recibe Event, decide qué reglas corren, maneja override manual y fades, y manda Command al trabajador. Duerme con recv_timeout hasta el próximo disparador horario.
3.  Hilo trabajador DDC: dueño único del BrightnessBackend. Agrupa comandos por monitor (solo el último valor pendiente) y respeta 50 ms entre escrituras al mismo monitor.
4.  Hilo pipe: atiende la named pipe y traduce cada petición a Event::Ipc.
Contratos (brillo-core)
// model.rs
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MonitorId(pub String);          // "SAM-7123-DP1"

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub index: u8,                         // 1..n, orden estable por ID
    pub id: MonitorId,
    pub alias: Option<String>,
    pub name: String,                      // nombre amigable EDID
    pub ddc: bool,
    pub brightness: Option<u8>,            // 0..=100
}

pub enum Target { All, Index(u8), Alias(String), Id(MonitorId) }
pub enum Level  { Abs(u8), Rel(i8) }
pub struct Action { pub target: Target, pub level: Level, pub fade_ms: u32 }

pub enum Trigger {
    Time { at: NaiveTime, days: DaySet },
    Sun  { kind: SunKind, offset_min: i32, days: DaySet },
    Startup, Unlock, Resume, DisplayChange,
    Foreground { exe: String },            // "mientras": revierte al salir
    Hotkey { combo: String },
}
pub struct Rule { pub name: String, pub trigger: Trigger, pub actions: Vec<Action>,
                  pub run: Option<RunSpec>, pub enabled: bool }

// backend.rs
pub trait BrightnessBackend: Send {
    fn list(&mut self) -> Result<Vec<MonitorInfo>, BackendError>;
    fn get(&mut self, id: &MonitorId) -> Result<u8, BackendError>;
    fn set(&mut self, id: &MonitorId, pct: u8) -> Result<(), BackendError>;
}
#[derive(thiserror::Error, Debug)]
pub enum BackendError { NotFound(MonitorId), NoDdc(MonitorId), Io(String) }

// engine.rs
pub enum Event {
    Tick, Startup, Unlock, Resume, DisplayChange,
    Foreground { exe: String }, Hotkey { id: u32 },
    Manual { actions: Vec<Action> },       // slider o atajo
    ConfigChanged, PauseAuto, ResumeAuto, Ipc(IpcRequest, Sender<IpcResponse>), Quit,
}
pub enum Command { Set { id: MonitorId, pct: u8 }, Refresh, Run(RunSpec) }

// ipc.rs  (JSON por línea en la pipe)
pub enum IpcRequest  { List, Get{target}, Set{actions}, Apply, Pause, Resume, Reload, Status, Rule{name} }
pub struct IpcResponse { pub ok: bool, pub code: u8, pub data: serde_json::Value, pub error: Option<String> }
mock.rs trae un MockBackend configurable (monitores, fallos programados, latencia) que usan todas las pruebas que no son de hardware.
Formato de reglas (config.toml)
Las reglas viven en un solo archivo TOML con claves en español. Este ejemplo es también el archivo que la app crea la primera vez y el que usan las pruebas del parser (docs/config-ejemplo.toml).
[general]
latitud = -33.45            # Santiago, para amanecer/atardecer
longitud = -70.67
fade_ms = 800               # fade por defecto de reglas automáticas
paso = 10                   # cuánto mueven los atajos
manual_override = "hasta_siguiente_regla"   # o "minutos:60" o "nunca"

[atajos]
subir = "Ctrl+Alt+Up"
bajar = "Ctrl+Alt+Down"

[monitores]                 # alias = ID estable (sale de: brillotray list)
principal  = "SAM-7123-DP1"
secundario = "GSM-5B7F-HDMI1"

[[regla]]
nombre = "mañana"
cuando = "07:30"
dias   = "lun-vie"          # todos | lun-vie | sab-dom | lista: "lun,mie,vie"
brillo = { todos = 80 }

[[regla]]
nombre = "atardecer"
cuando = "atardecer+30"     # amanecer|atardecer con desfase en minutos
brillo = { principal = 50, secundario = 40 }
fade_ms = 600000            # 10 minutos de transición

[[regla]]
nombre = "noche"
cuando = "22:30"
brillo = { principal = 25, secundario = "-20" }

[[regla]]
nombre = "juego"
cuando = "app:eldenring.exe"   # mientras esa app esté en primer plano
brillo = { principal = 100 }

[[regla]]
nombre = "al-desbloquear"
cuando = "desbloqueo"       # inicio | desbloqueo | reanudar | cambio_monitores
ejecutar = 'C:\scripts\avisar.bat'

[perfiles]
cine  = { todos = 20 }
trabajo = { principal = 70, secundario = 60 }
Semántica (la implementan T1 y T2; las pruebas la verifican caso a caso)
1.  Reglas de estado (HH:MM y amanecer/atardecer): rige la última cuya hora ya pasó hoy, respetando dias. Si ninguna pasó hoy, rige la última válida de los 7 días anteriores. Se reevalúan al iniciar, al reanudar, al cambiar monitores, al recargar config y al llegar su hora.
2.  Reglas de evento (inicio, desbloqueo, reanudar, cambio_monitores): corren una vez, después de reevaluar el estado, así que ganan. Su efecto dura hasta la siguiente regla de estado.
3.  Reglas de app (app:x.exe): mientras la app está en primer plano, sus valores mandan; al salir se vuelve al estado vigente. Se detecta con SetWinEventHook(EVENT_SYSTEM_FOREGROUND), sin sondeo.
4.  Prioridad de mayor a menor: app en primer plano → override manual → regla de evento → regla de estado.
5.  Suspensión: al reanudar no se repiten las reglas que se perdieron; solo se aplica la vigente.
6.  Horario de verano de Chile: si una hora no existe ese día (adelanto de septiembre), la regla corre en el primer instante válido después. Si una hora se repite (atraso de abril), corre una sola vez.
7.  Valores relativos se calculan sobre el brillo real leído del monitor en ese momento y se acotan a 0–100.
8.  Validación: alias desconocido, nombre de regla repetido, valor fuera de 0–100, hora inválida, día inválido o atajo mal escrito son errores con número de línea. Una config con errores no reemplaza a la anterior.
9.  ejecutar usa CreateProcessW con CREATE_NO_WINDOW, sin pasar por cmd salvo que sea .bat/.cmd; timeout de 30 s; stdout y stderr al log.
Tareas para subagentes
Son 13 tareas en 4 olas: T0 sola, luego 9 en paralelo, luego integración y al final hardware y revisión. Cada tarea es dueña exclusiva de sus archivos, así dos agentes nunca editan el mismo archivo.
Reglas para todos los subagentes:
• Una rama por tarea (t3-motor) y un PR con la lista de criterios marcada.
• Solo se tocan los archivos de la columna "Archivos". Si hace falta cambiar un contrato de model.rs, backend.rs, engine.rs o ipc.rs, se pide al orquestador; no se edita directo.
• Toda tarea entrega pruebas propias y deja cargo fmt, cargo clippy -D warnings y cargo test en verde.
• Lo que solo se puede probar en Windows se marca #[cfg(windows)] y se deja anotado en docs/PRUEBAS-HARDWARE.md.
• "Terminado" = todos los criterios de aceptación cumplidos, no "compila".
Tarea
Ola
Depende de
Dónde corre
Agente sugerido
Archivos
T0 Esqueleto y contratos
0
—
NUC
Claude Code
Cargo.toml, core/model.rs, backend.rs, engine.rs (solo tipos), ipc.rs (solo tipos), mock.rs, log.rs, clock.rs
T1 Parser de config
1
T0
NUC
Claude Code
core/config.rs, docs/config-ejemplo.toml
T2 Planificador y sol
1
T0
NUC
Claude Code
core/scheduler.rs, core/sun.rs
T3 Motor, fades y override
1
T0
NUC
Claude Code
core/engine.rs (lógica), core/fade.rs
T4 Backend DDC
1
T0
PC Windows
Antigravity
win/ddc.rs, win/ids.rs, win/examples/ddc_probe.rs
T5 Eventos del sistema
1
T0
PC Windows
Antigravity
win/events.rs, hotkeys.rs, single.rs, autostart.rs, watch.rs, run.rs
T6 IPC y CLI
1
T0
NUC + PC
Claude Code
core/ipc.rs (lógica), win/pipe.rs, brillotray/cli.rs
T7 Bandeja y panel
1
T0
PC Windows
Antigravity
ui/*
T8 CI y empaquetado
1
T0
NUC
Antigravity
.github/workflows/ci.yml, brillotray/res/*, build.rs
T9 Pruebas de aceptación
1
T0
NUC
Claude Code (otro agente que no hizo T1–T3)
tests/*
T10 Integración
2
T1–T9
PC Windows
Claude Code
brillotray/main.rs, app.rs
T11 Hardware y rendimiento
3
T10
PC Windows
Sebastián + Antigravity
docs/PRUEBAS-HARDWARE.md (resultados)
T12 Revisión independiente
3
T10
NUC
Claude Code (sesión nueva)
docs/REVISION.md
Las nueve tareas de la ola 1 solo dependen de los contratos de T0, por eso pueden ir en paralelo; T10 espera a que todas estén fusionadas.
T0 — Esqueleto y contratos (ola 0, bloquea todo)
• Crear el workspace con los 4 crates y el perfil release: opt-level = "z", lto = true, codegen-units = 1, panic = "abort", strip = true.
• Escribir los contratos tal cual la sección de arquitectura, más trait Clock { fn now(&self) -> DateTime<Local>; } con SystemClock y FakeClock (avanzable a mano) para que T2, T3 y T9 prueben sin esperar tiempo real.
• MockBackend: monitores configurables, cola de fallos programados, registro de cada set con marca de tiempo.
• log.rs: logger mínimo a archivo con rotación 1 MB × 3 (RF-22).
• Confirmar los 4 supuestos de la sección de resumen y anotar resultados en docs/SUPUESTOS.md.
• Aceptación: cargo check pasa en Linux y con --target x86_64-pc-windows-gnu; cargo test -p brillo-core pasa; todos los tipos públicos tienen doc comment.
T1 — Parser de config (RF-09, RF-10, RF-11, RF-13, semántica 8)
• pub fn parse(texto: &str) -> Result<Config, Vec<ConfigError>> con ConfigError { linea, columna, mensaje }.
• Parsear cuando en todas sus formas, dias, brillo (absoluto y relativo como texto "+10"), fade_ms, ejecutar, [perfiles], [atajos], [monitores].
• Reunir todos los errores, no parar en el primero.
• pub fn default_config() -> &'static str devuelve el ejemplo de la sección de reglas.
• Aceptación: al menos 25 pruebas: el ejemplo completo parsea; cada error de la semántica 8 da su línea correcta; "+10", "-10", 0, 100 válidos; 101, "+", "25:00", "lunes-viernes" inválidos.
T2 — Planificador y sol (RF-09, semántica 1, 5, 6)
• sun.rs: algoritmo NOAA de amanecer y atardecer, sin red.
• scheduler.rs: fn vigente(reglas, ahora) -> Option<&Rule> y fn proximo(reglas, ahora) -> Option<DateTime<Local>>.
• Manejar zona America/Santiago mediante la hora local del sistema (chrono Local); las pruebas usan chrono-tz solo como dev-dependency para fijar fechas.
• Aceptación: amanecer/atardecer de Santiago para 21-jun, 21-dic y 21-mar dentro de ±2 min de la tabla NOAA (los valores de referencia se copian a la prueba con su fuente); pruebas de cambio de hora de septiembre y abril de 2027; regla lun-vie evaluada un domingo cae en la del viernes; proximo nunca devuelve una hora pasada.
T3 — Motor, fades y override (RF-12, RF-14, semántica 2, 3, 4, 7)
• Bucle run(rx: Receiver<Event>, tx: Sender<Command>, clock, config) que duerme con recv_timeout(proximo - ahora).
• Fades: pasos cada 100 ms como máximo (un fade de 10 min no manda 6 000 escrituras: máximo 1 paso por cada 1 % de cambio).
• Override manual con los tres modos; pausa y reanudación.
• Aceptación: con FakeClock y MockBackend: prioridad de la semántica 4 verificada en las 4 combinaciones; fade 0→100 en 1 s produce ≤ 11 escrituras y termina en 100; un fade nuevo cancela el anterior; al salir de app: vuelve al estado vigente; en pausa no se aplica nada horario pero sí lo manual.
T4 — Backend DDC (RF-01 a RF-05, RNF-10)
• DdcBackend: BrightnessBackend con EnumDisplayMonitors + GetPhysicalMonitorsFromHMONITOR; ID estable desde QueryDisplayConfig / DisplayConfigGetDeviceInfo (fabricante EDID, producto, tipo de conector).
• Reintento VCP 0x10 (RF-04). Guard RAII que llama DestroyPhysicalMonitor siempre.
• examples/ddc_probe.rs: imprime cada monitor, ID, rango mín/máx y tiempo de lectura y escritura.
• Aceptación: en el PC, ddc_probe lista los 2 monitores con nombres reales; 1 000 escrituras alternadas sin subir HandleCount; un monitor sin DDC/CI devuelve NoDdc sin pánico.
T5 — Eventos del sistema (RF-09, RF-13, RF-15, RF-16, RF-20, RF-21)
• Ventana oculta de mensajes que traduce a Event: WTS_SESSION_UNLOCK (con WTSRegisterSessionNotification), PBT_APMRESUMEAUTOMATIC, WM_DISPLAYCHANGE, WM_HOTKEY, foco de app con SetWinEventHook.
• Parser de atajos ("Ctrl+Alt+Up" → modificadores + VK) con error claro.
• watch.rs: vigilar la carpeta de config con ReadDirectoryChangesW y espera de 500 ms.
• run.rs: ejecutar según semántica 9. single.rs: mutex + mensaje registrado para mostrar el panel. autostart.rs: clave Run.
• Aceptación: prueba manual de cada evento con línea en el log; atajo ocupado da aviso y no cierra la app; guardar config 3 veces seguidas produce una sola recarga.
T6 — IPC y CLI (RF-17, RF-18, RF-19)
• Protocolo JSON por línea, versión en cada mensaje ("v":1).
• Pipe con PIPE_REJECT_REMOTE_CLIENTS y DACL solo del usuario actual; timeout de cliente 2 s.
• CLI con pico-args (liviano); salida legible y --json.
• Aceptación: serialización ida y vuelta de cada IpcRequest probada en Linux; en Windows, brillotray set principal=40 funciona con la app corriendo y sin ella; cada código de salida tiene una prueba.
T7 — Bandeja y panel (RF-06, RF-07, RF-08, RF-23, RNF-06, RNF-11, RNF-12)
• Icono con tooltip que muestra el brillo actual; menú con los ítems de RF-08 y los perfiles.
• Panel sin bordes junto a la bandeja (respeta posición de la barra de tareas), un trackbar por monitor, casilla "Mover juntos", modo claro/oscuro.
• Se desarrolla contra MockBackend (feature mock), así no espera a T4.
• Aceptación: panel nítido a 100/125/150 %; abre en < 150 ms; arrastre de 10 s sin trabar; monitor sin DDC aparece deshabilitado.
T8 — CI y empaquetado (RNF-01, RNF-07, RNF-13)
• GitHub Actions: job ubuntu-latest (fmt, clippy, test de brillo-core, check cruzado gnu) y job windows-latest (build release msvc con crt-static, test completo, tamaño ≤ 3 MB o falla, artefacto .exe).
• app.manifest con PerMonitorV2, asInvoker, Common Controls v6; icono .ico de sol embebido con build.rs.
• Aceptación: pipeline verde en un PR vacío; el job falla a propósito si el .exe pasa de 3 MB.
T9 — Pruebas de aceptación (escritas por un agente distinto)
• Traducir cada fila de las tablas RF y RNF verificables sin hardware a una prueba en tests/ usando solo los contratos, MockBackend y FakeClock.
• Se escriben en ola 1 marcadas #[ignore = "espera T3"]; en ola 2 se quitan los ignore.
• Aceptación: una prueba por RF verificable con nombre rf_09_...; matriz RF → prueba en docs/TRAZABILIDAD.md.
T10 — Integración (ola 2)
• main.rs decide modo bandeja o CLI; app.rs crea los hilos, canales y conecta UI, motor, trabajador DDC y pipe.
• Aceptación: todas las pruebas de T9 sin ignore y en verde; la app corre 1 hora en el PC sin errores en el log.
T11 — Hardware y rendimiento (ola 3)
• Ejecutar el plan de pruebas de hardware y rendimiento de abajo y llenar docs/PRUEBAS-HARDWARE.md con resultado, fecha y evidencia.
T12 — Revisión independiente (ola 3)
• Una sesión nueva, sin el historial de los programadores, revisa el código contra esta especificación: cada RF y RNF, unsafe justificado, handles liberados, sin unwrap. Entrega docs/REVISION.md con hallazgos ordenados por gravedad.
Plan de pruebas
Hay cuatro niveles: los dos primeros corren solos en el NUC y en CI; los dos últimos necesitan el PC con los dos monitores y se anotan en docs/PRUEBAS-HARDWARE.md.
Nivel
Qué cubre
Dónde
Quién
Comando
1. Unitarias
Parser, planificador, sol, fades, motor, protocolo IPC
NUC + CI
T1, T2, T3, T6
cargo test -p brillo-core
2. Aceptación con simulador
Cada RF verificable con MockBackend + FakeClock
NUC + CI
T9
cargo test --test '*'
3. Hardware
DDC real, eventos de Windows, UI, CLI y pipe
PC Windows
T11
Lista manual de abajo
4. Rendimiento
RNF-01 a RNF-06 y RNF-10
PC Windows
T11
scripts/medir.ps1 (lo escribe T8)
Casos que sí o sí deben existir en el nivel 1 y 2
1.  Regla de estado vigente a las 00:05 cuando la última del día anterior fue 22:30.
2.  lun-vie evaluada sábado y domingo.
3.  Adelanto de hora de septiembre: regla a las 00:30 corre a la 01:00 una sola vez.
4.  Atraso de hora de abril: regla a las 23:30 corre una sola vez.
5.  Reanudar tras 8 horas suspendido: se aplica solo la regla vigente, no las 3 perdidas.
6.  App en primer plano + override manual activo: gana la app; al salir de la app vuelve el override.
7.  manual_override = "minutos:60": a los 59 min no se aplica la regla; a los 61 sí.
8.  Relativo "-20" sobre brillo 10 queda en 0.
9.  Backend que falla 2 veces y acierta a la 3ª: el valor queda aplicado; si falla 3, se registra en el log y el otro monitor igual se aplica.
10.  Config con 3 errores: se reportan los 3 con línea y la config anterior sigue activa.
11.  Fade de 10 min de 80 a 40: ≤ 41 escrituras y el valor final es 40.
12.  Arrastre simulado de slider con 200 eventos en 2 s: el trabajador escribe ≤ 20 veces y el último valor es el del último evento.
Lista de hardware (nivel 3)
[ ] brillotray list muestra los 2 monitores con nombre y marca reales.
[ ] Cada monitor a 0, 50 y 100 por separado desde el panel y desde la CLI.
[ ] "Mover juntos" mueve ambos; sin la casilla, solo el tocado.
[ ] Desactivar DDC/CI en un monitor: aparece "sin DDC/CI" y el otro sigue funcionando.
[ ] Cambiar el monitor principal en Configuración de Windows: los alias siguen apuntando al monitor correcto.
[ ] Desconectar y reconectar un monitor con la app abierta: no se cae y la regla vigente se reaplica.
[ ] Bloquear (Win+L) y desbloquear: corre la regla desbloqueo.
[ ] Suspender 5 min y reanudar: se aplica la regla vigente.
[ ] Abrir la app de la regla app:: cambia el brillo; al cambiar de ventana vuelve.
[ ] Ctrl+Alt+↑ / ↓ funcionan con otra app en primer plano y con un juego en pantalla completa sin bordes.
[ ] Editar y guardar config.toml con un error: aparece el globo con la línea.
[ ] "Iniciar con Windows": tras reiniciar el PC, la app está en la bandeja.
[ ] Doble clic en el .exe con la app ya abierta: se muestra el panel y no hay segundo icono.
[ ] Script .bat que llama brillotray set todos=30 con la app abierta y cerrada.
[ ] Escala de Windows a 125 % y 150 %: panel nítido.
[ ] Modo oscuro y claro de Windows: el panel lo sigue.
Rendimiento (nivel 4)
scripts/medir.ps1 arranca la app, espera 30 s, toma 120 muestras de RAM, CPU y handles cada 5 s, hace 1 000 cambios de brillo por la CLI y vuelve a medir. Debe imprimir una tabla con cada RNF, valor medido, meta y si pasa. El resultado completo se pega en docs/PRUEBAS-HARDWARE.md.
Verificaciones finales
La v1 está terminada cuando todas estas casillas están marcadas con evidencia (log, captura o salida de comando) enlazada en docs/PRUEBAS-HARDWARE.md.
[ ] CI verde en main: fmt, clippy con -D warnings, pruebas de Linux y de Windows.
[ ] docs/TRAZABILIDAD.md lista cada RF y RNF con su prueba y su resultado; ninguno queda sin prueba.
[ ] Los 12 casos obligatorios del nivel 1 y 2 existen y pasan.
[ ] Las 16 casillas de hardware están marcadas en el PC con los dos monitores.
[ ] scripts/medir.ps1 muestra RNF-01 a RNF-06 y RNF-10 dentro de meta.
[ ] El .exe corre en una VM limpia de Windows 10 sin instalar nada (RNF-07).
[ ] La app corrió 24 horas seguidas en el PC, pasó por al menos un amanecer, un atardecer y una suspensión, y el log no tiene errores sin explicar.
[ ] docs/REVISION.md de T12 no tiene hallazgos graves abiertos.
[ ] README.md explica instalación, formato de reglas, CLI y cómo activar DDC/CI.
Prompt para Hermes
Pega esto en Hermes junto con el enlace o la exportación en Markdown de este documento.
Proyecto nuevo: BrilloTray (app de bandeja para Windows, en Rust, que controla
el brillo de cada monitor por DDC/CI y lo automatiza con reglas).

La especificación completa está en el documento adjunto. Es la única fuente de
verdad: no cambies el stack, los contratos ni las metas sin preguntarme.

Roles:
- MiMo: orquestador. Reparte tareas, revisa PRs contra los criterios de
  aceptación y es el único que puede cambiar contratos.
- Modelo local (perfil lector): guarda el contexto del proyecto en Obsidian
  (una nota por tarea con estado, rama y bloqueos) y resume el avance.
- Claude Code y Antigravity: programadores, según la columna "Agente sugerido".

Orden:
1. Ejecuta T0 solo. Muéstrame docs/SUPUESTOS.md y espera mi visto bueno.
2. Lanza T1 a T9 en paralelo, una rama y un PR por tarea. Cada agente toca
   solo sus archivos.
3. Cuando T1 a T9 estén fusionadas, ejecuta T10.
4. Prepárame T11 (lista de hardware y scripts/medir.ps1) para correrlo en mi
   PC, y en paralelo lanza T12 en una sesión nueva.

Reglas:
- Una tarea está terminada solo si cumple todos sus criterios de aceptación,
  con la salida de cargo test / clippy pegada en el PR.
- Si algo de la especificación es ambiguo o imposible, detente y pregúntame;
  no inventes una solución.
- Al final de cada ola, dame un resumen: tareas cerradas, pruebas que pasan,
  bloqueos y qué necesitas de mí.

## Extensión T13 — Panel de automatización (pedido del usuario, 2026-12-05)

El panel de T7 gana una sección "Automatización" debajo de los controles de brillo:

- **Estado**: `Activa`, `En pausa` o `Override manual` (indicando el motivo:
  `hasta la próxima regla` o `N min`).
- **Regla vigente**: nombre, brillo y destinos; y **próxima activación** con
  cuenta regresiva (`18:42 · en 2 h 13 min`), refrescada sin repintar la ventana entera.
- **Botones** `Pausar`/`Reanudar` y `Aplicar ahora` (mismos `Event` que RF-08).
- **Perfiles**: un botón por perfil de `[perfiles]`; si no hay perfiles, la fila no aparece.
- **Lista de reglas**: una fila por `[[regla]]` con nombre, disparador y brillo, con
  casilla para activarla/desactivarla. El estado se guarda en
  `%APPDATA%\BrilloTray\reglas-deshabilitadas.json` (nombres), **NUNCA** en
  `config.toml`; al cargar la config esas reglas se excluyen y se recarga.
- La lógica pura (estado, cuenta regresiva, formato, toggles) vive en un módulo sin
  Win32 con pruebas en Linux; el glue Win32 queda delgado.

Aceptación: pruebas unitarias del estado del panel; `fmt`/`clippy` en verde;
el panel sigue abriendo en < 150 ms.

---

## Extensión T14 — Ventana de ajustes independiente (pedido del usuario, 2026-12-05)

### Por qué
Hoy el panel es un `WS_POPUP` sin marco (`WS_EX_TOOLWINDOW | WS_EX_TOPMOST`): se
cierra al hacer clic fuera y no tiene minimizar/cerrar. El usuario quiere una
**ventana normal de Windows** para configurar brillo y automatizaciones, que se
pueda **minimizar o cerrar sin que se apague la app**.

### Qué
1. **Nueva ventana de ajustes** (`WS_OVERLAPPEDWINDOW`: título, minimizar,
   maximizar, cerrar) con el MISMO contenido que el panel: controles por monitor,
   "Mover juntos" y la sección "Automatización" (T13).
2. **Apertura**: botón "Ajustes" en el panel y/o ítem "Ajustes" en el menú de
   bandeja. La ventana no es topmost.
3. **Minimizar o cerrar (X) = ocultar**, nunca terminar: la app sigue en la
   bandeja y las automatizaciones siguen corriendo. Solo el ítem **Salir** del
   menú de bandeja termina el proceso (y entonces sí destruye la ventana).
4. **Estado compartido**: un solo `UiHandle`; cambiar un control en la ventana se
   refleja en el panel y viceversa (sin duplicar estado ni lógica).
5. **Sin duplicar lógica**: reutiliza `auto_state`, `layout` (`AutoSpec`/`AutoRects`),
   `glue` y el manejo de clics ya existentes. El pintado de la sección de
   automatización se factoriza para que panel y ventana lo usen igual.
6. La ventana se crea una vez y se oculta con `SW_HIDE` en `WM_CLOSE`; se
   destruye solo al salir de la app.

### Fuera de alcance
- Persistir posición/tamaño de la ventana entre sesiones (versión futura).
- Cambiar el diseño de la bandeja ni el comportamiento del `WS_POPUP`.

### Aceptación
- `cargo fmt --check`, `clippy -D warnings -D unwrap/expect`,
  `cargo test --workspace`, `check --target x86_64-pc-windows-gnu` en verde.
- Prueba en Windows: abrir "Ajustes", mover un slider → el panel lo refleja;
  cerrar con la X → la app sigue viva (icono en bandeja) y la automatización
  aplica la próxima regla; reabrir → el estado sigue igual; "Salir" → sale todo.

---

## Extensión T15 — Creador de reglas por intervalo de horario (pedido del usuario, 2026-12-05)

### Por qué
Los perfiles funcionan, pero no hay forma de crear una automatización desde la
app: hoy las reglas se escriben a mano en `config.toml`.

### Qué
1. **Formulario "Nueva regla"** en la ventana de Ajustes (T14) que pide:
   - Nombre (obligatorio, sin repetir un nombre existente).
   - **Desde HH:MM** y **hasta HH:MM** (intervalo).
   - **Brillo del intervalo** (0–100) y **brillo fuera del intervalo** (0–100,
     por defecto el que se pida; si se deja en blanco se genera solo la regla de
     encendido).
   - Días (`todos` | `lun-vie` | `sab-dom` | lista `lun,mie,vie`), por defecto `todos`.
2. **Generación**: el intervalo se traduce al modelo de reglas de estado de la
   SPEC (la última cuya hora pasó hoy rige):
   - `[[regla]]` en `desde` → `brillo = { todos = X }`
   - `[[regla]]` en `hasta` → `brillo = { todos = Y }` (si se dio brillo exterior)
   - `nombre` = nombre dado + sufijo si hace falta para no repetir; `dias` = elegido.
3. **Persistencia**: agregar el bloque al FINAL de `%APPDATA%\BrilloTray\config.toml`
   con una función nueva en un archivo nuevo (`brillo-core/src/config_write.rs`),
   sin reformatear ni reordenar el archivo del usuario. Después de escribir se
   re-parsea: si el resultado es inválido se **revierte** (backup `config.toml.bak`
   antes de escribir) y se muestra el error con su número de línea. `config.toml`
   NO se toca si la validación previa falla.
4. Tras guardar, la app recarga la config (`reload`) y la nueva regla aparece en
   la lista de reglas del panel.

### Fuera de alcance
- Editar o borrar reglas existentes (solo crear).
- Reglas de evento/app desde la UI (solo intervalos de hora).

### Aceptación
- `fmt`/`clippy -D warnings -D unwrap/expect`/`test`/`check windows` en verde.
- Prueba unitaria: generar dos intervalos → el TOML resultante parsea, contiene
  las 2–4 reglas esperadas, y un nombre duplicado o una hora inválida produce
  error sin modificar el archivo original (backup se restaura).
- Prueba manual: crear un intervalo desde la ventana de Ajustes y verlo aplicarse.

---

## Extensión T16 — API REST local (pedido del usuario, 2026-12-05)

### Por qué
El usuario quiere que un **modelo de IA local** pueda hablar con la app mientras
esté activa (p. ej. "baja el brillo") sin tocar la GUI.

### Qué
1. **Servidor HTTP escuchando en `127.0.0.1`** mientras la app corre (hilo propio,
   `std::net::TcpListener` + parser HTTP/1.1 mínimo; **sin dependencias nuevas**).
   Puerto y habilitación en `config.toml`:
   ```toml
   [api]
   habilitada = true
   puerto = 8765
   ```
   Por defecto `habilitada = true`, puerto `8765`. Si el puerto está ocupado se
   reintenta +1 hasta 5 puertos y se loguea el elegido; si ninguno sirve, la API
   queda deshabilitada y la app sigue normal (nunca debe caerse por esto).
2. **Endpoints** (respuesta JSON `{"ok":bool,"code":int,"data":…,"error":…}`,
   mismos códigos que el CLI: 0 ok, 1 uso, 2 monitor no encontrado, 3 DDC,
   4 config, 5 app no responde):
   - `GET  /estado` → estado general (monitores, pausa, override, regla vigente).
   - `GET  /monitores` → alias, id estable y brillo actual.
   - `POST /brillo`     `{"valor": 40}` o `{"todos": 40, "principal": 30}` (0–100, `+N`/`-N`).
   - `POST /pausar` · `POST /reanudar` · `POST /aplicar`.
   - `POST /regla`      `{"nombre": "noche"}`.
   - `POST /perfil`     `{"nombre": "cine"}`.
   - `GET  /salud` → `{"ok":true,…}` (para health checks).
3. **Seguridad**: solo `127.0.0.1` (nunca 0.0.0.0), sin TLS (loopback), acepta
   solo rutas del listado (404 para el resto), ignora cuerpos sin `Content-Length`
   y limita el cuerpo a 4 KB. Sin autenticación (loopback).
4. Las respuestas salen por el mismo canal que el CLI usa hoy (el `UiHandle` /
   eventos del motor), sin duplicar lógica de negocio.

### Fuera de alcance
- Autenticación/TLS, binding en red, webhooks, SSE.

### Aceptación
- `fmt`/`clippy -D warnings -D unwrap/expect`/`test`/`check windows` en verde.
- Tests de unidad del parser de peticiones (ruta, método, JSON, límites) en el
  módulo nuevo.
- Prueba manual en Windows: con la app corriendo, `curl http://127.0.0.1:8765/salud`
  y `curl -X POST http://127.0.0.1:8765/brillo -d "{\"valor\":40}"` desde una
  terminal; verificar que el brillo cambia y que la app sigue viva.

---

## Extensión T17 — Ajustes simplificado, borrado de reglas y reloj digital (pedido del usuario, 2026-12-06)

### Por qué
El usuario quiere: (1) poder **eliminar** automatizaciones ya creadas, (2) elegir
la hora con un **reloj digital** en vez de escribirla, (3) una ventana de Ajustes
**que solo tenga la lista de automatizaciones y el formulario** (sin el resto de
controles), y (4) que la parte visual **no consuma recursos** (la app se abre y
cierra a decisión del usuario; no es un servicio permanente).

### Qué
1. **Eliminar reglas**:
   - Botón **Eliminar** en cada fila de la lista de automatizaciones, con
     confirmación ("¿Eliminar la regla 'X'? Sí / No").
   - `config_write.rs`: `eliminar_regla(toml, nombre) -> Result<String, String>`
     que quita SOLO el bloque `[[regla]]` con ese nombre, sin reformatear el resto;
     respaldo `.bak`; si el resultado no parsea, error y archivo intacto.
   - Tras eliminar: reload y la fila desaparece.
   - **Regla protegida**: `nombre = "inactividad"` (viene del ejemplo) también se
     puede eliminar — ninguna está exenta.
2. **Reloj digital** en el formulario "Nueva regla": los campos "desde" y "hasta"
   dejan de ser texto libre y pasan a un **selector digital HH:MM** con dígitos
   grandes y botones ↑/↓ por hora y por minuto (minuto paso 5), más doble clic en
   el dígito para escribir. Lógica pura en `ui3d` (testeable en Linux) con tests.
3. **Ventana de Ajustes solo de automatización**: quitar de `Kind::Settings` los
   controles de monitores (sliders/trackbars) y cualquier otra opción; quedan
   EXCLUSIVAMENTE: **lista de automatizaciones + formulario nueva regla + botón
   eliminar**. El panel popup (manual) no cambia.
4. **Rendimiento**:
   - Sin repintado continuo: repintar solo cuando el estado cambia o cada ≥1000 ms
     como máximo (usar el throttle existente); en idle, CPU prácticamente 0.
   - La ventana de Ajustes, al ocultarse, libera el repaint (no seguir corriendo
     el timer de la ventana oculta).
   - La app **no es un servicio**: arranque manual; `Salir` (bandeja) termina el
     proceso por completo; autoarranque SOLO si `autoarranque = true` en config
     (default `false`). Documentarlo en LEEME.

### Fuera de alcance
- Editar reglas existentes (sigue siendo solo crear/eliminar).
- Cambios en la API REST (T16) o en el motor.

### Aceptación
- `fmt`/`clippy -D warnings -D unwrap/expect`/`test`/`check windows` en verde.
- Tests: `eliminar_regla` (quita el bloque correcto, respeta las demás, respaldo,
  error sin tocar el archivo), selector de reloj (paso de hora/minuto, límites
  00:00–23:59, redondeo a 5 min), y que la lista de IDs de la ventana Settings ya
  no incluye los de monitores.
- Prueba manual: eliminar una regla verla desaparecer; elegir hora con el reloj;
  la ventana de Ajustes muestra solo automatizaciones; CPU idle ~0 %.

---

## Extensión T18 — Icono y renombre a MBrightNess (repo público)

El usuario mandó a renombrar la app y a darle icono propio, porque el
repositorio va a quedar **público**.

- **Icono**: `crates/brillotray/res/icono.ico` — sol dorado con 12 rayos sobre
  placa oscura redondeada, generada en 7 tamaños (16, 24, 32, 48, 64, 128, 256).
  **NO regenerar ni tocar el archivo**: ya fue producido por el orquestador y
  `build.rs` lo embebe tal cual.
- **Renombre visible**: todo lo que el usuario lee pasa a ser `MBrightNess`:
  título de la ventana de Ajustes, tooltip y menú de la bandeja, mensajes de
  log, `LEEME.txt`, `config-ejemplo.toml` y el binario (`MBrightNess.exe`).
- **Se mantienen** (son internos y renombrarlos rompe el workspace):
  nombres de crates (`brillotray`, `brillo-core`, `brillo-ui`), rutas de
  `%APPDATA%\BrilloTray` y los comandos `--json` (mismos nombres de comando).
- El binario nuevo es `MBrightNess.exe`; el despliegue debe **borrar**
  `brillotray.exe` viejo en la carpeta de destino.
- README/docs del repo: el título y la descripción usan `MBrightNess`.

## Extensión T19 — Línea temporal de automatizaciones

La configuración actual es un formulario de campos sueltos; el usuario pide
configurar sobre **una línea temporal con marcas**, más fácil de leer.

- En la ventana de Ajustes, **bajo "Nueva regla"**, va una línea horizontal de
  `00:00` a `24:00`:
  - reglas de hora en la línea como **marcas** (pin) en su posición;
  - si la regla tiene par `"X (fuera)"`, se dibuja una **banda** entre `desde`
    y `hasta` (cruza la medianoche si `hasta < desde`);
  - ticks cada hora, etiquetas cada 3 h (`00 03 06 … 24`);
  - **click en la línea** → abre el formulario con esa hora precargada;
  - **arrastrar una marca** → cambia la hora de esa regla al soltar;
  - **hover** → caja de texto con nombre, hora y brillo;
  - leyenda con el estado de cada regla (activa / deshabilitada / fuera de rango).
- La lógica (hora↔posición, banda, detección de marca bajo el cursor, clamps)
  va en un módulo **puro** `ui3d/timeline.rs` **sin Win32**, con tests
  unitarios; el glue Win32 es delgado.
- Repaint **solo cuando cambia algo** (mismo mecanismo de invalidación de T17).
- Sin dependencias nuevas.

## Extensión T20 — Tema configurable (fondo, texto y botones)

- Nuevo bloque opcional en `config.toml`:
  ```toml
  [tema]
  fondo = "#0F1115"      # fondo de ventanas
  texto = "#E5E7EB"      # color de las letras
  acento = "#3B82F6"     # marcas, progreso, foco
  boton_fondo = "#3B82F6"
  boton_texto = "#FFFFFF"
  borde = "#333941"
  ```
- Todos opcionales: si falta o es inválido se usa el valor por defecto actual
  (los colores de hoy). Parseo estricto de `#RRGGBB`; `#RGB` y valores fuera
  de rango → default + aviso en log, nunca pánico.
- En Ajustes, sección **"Apariencia"**: muestras de color (swatch) + campo
  hexadecimal para cada uno, y botón **"Tema por defecto"**. Al guardar se
  reescribe solo el bloque `[tema]` (con respaldo `.bak`) y la ventana se
  repinta al instante.
- El tema se aplica al panel, a Ajustes y a los cuadros de confirmación. El
  icono de bandeja (sol) no cambia.
- Tests: defaults, parseo, valores inválidos, guardado y recarga.

## Extensión T21 — API protegida con clave en `.env` (repo público)

El repo será público, así que el control por API no puede quedar abierto.

- **`.env.example`** commiteado (con la variable explicada) y **`.env` en
  `.gitignore`** (nunca se sube).
- Variable: `MBRIGHTNESS_API_KEY`.
- La API REST **exige** la clave en cada petición:
  cabecera `X-Api-Key: <valor>` o `Authorization: Bearer <valor>`.
  - Sin clave, con clave vacía o distinta → `401`
    `{"ok":false,"code":3,"error":"falta o no coincide MBRIGHTNESS_API_KEY"}`.
  - Sin `.env`/variable → la API queda **cerrada** (fail-closed) y lo registra
    en el log una sola vez al arrancar.
- Dónde se busca: `%MBRIGHTNESS_ENV%` → `.env` junto al exe →
  `%APPDATA%\BrilloTray\.env`. Primera coincidencia gana.
- El **CLI** (`MBrightNess.exe --json …`) y el panel usan la misma búsqueda,
  así el usuario no tiene que pegar la clave a mano.
- La ventana de Ajustes habla en proceso (no pasa por HTTP): sin cambios.
- Tests: 401 sin clave, 401 con clave mala, 200 con clave buena, orden de
  búsqueda del `.env`.
