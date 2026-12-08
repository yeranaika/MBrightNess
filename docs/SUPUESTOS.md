# MBrightNess — Supuestos verificados en T0

> [!DONE]
> **Visto bueno del orquestador/usuario: 2026-12-05** — se aprueban los 4 supuestos
> y las 37 Decisiones T0 tal como están. A partir de aquí son contrato.

Fecha: 2026-12-05 · Entorno: NUC Debian, `rustc 1.99.1`, `cargo 1.99.1`,
targets `x86_64-unknown-linux-gnu` y `x86_64-pc-windows-gnu` (mingw-w64 GCC 14 posix).

| # | Supuesto | Estado |
|---|----------|--------|
| 1 | Módulo y feature flag de las funciones DDC/CI | ✅ Confirmado compilando |
| 2 | `QueryDisplayConfig` entrega nombre amigable + EDID de los 2 monitores | 🟡 Parte compilable confirmada · ejecución PENDIENTE (T4/T11) |
| 3 | Ambos monitores responden a DDC/CI | ⏳ PENDIENTE de hardware (T4/T11) |
| 4 | Binario release < 3 MB | 🟡 Esqueleto muy por debajo; meta oficial se mide en CI msvc (T8) |

---

## Supuesto 1 — Módulo y feature flag de las funciones DDC/CI ✅

**Confirmado** con `cargo check --target x86_64-pc-windows-gnu --all-targets`
(y `cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings`) sobre
el probe [`crates/brillo-win/src/probe.rs`](../crates/brillo-win/src/probe.rs)
(`#[cfg(windows)]`), que llama a todas las funciones con sus firmas reales.

- **Crate:** `windows = "0.101"` (resuelto a **0.101.0**, última estable al 2026-12-05).
  Solo en `brillo-win`, como dependencia `[target.'cfg(windows)'.dependencies]`
  (en Linux ni se descarga ni se compila).
- **Features usados:** `Win32_Foundation`, `Win32_Devices_Display`, `Win32_Graphics_Gdi`.

| Función / tipo | Módulo exacto | Feature | DLL |
|---|---|---|---|
| `GetNumberOfPhysicalMonitorsFromHMONITOR` | `windows::Win32::Devices::Display` | `Win32_Devices_Display` (+ `Win32_Graphics_Gdi` por `HMONITOR`) | dxva2 |
| `GetPhysicalMonitorsFromHMONITOR` | `windows::Win32::Devices::Display` | `Win32_Devices_Display` + `Win32_Graphics_Gdi` | dxva2 |
| `DestroyPhysicalMonitor` | `windows::Win32::Devices::Display` | `Win32_Devices_Display` | dxva2 |
| `GetMonitorBrightness` | `windows::Win32::Devices::Display` | `Win32_Devices_Display` | dxva2 |
| `SetMonitorBrightness` | `windows::Win32::Devices::Display` | `Win32_Devices_Display` | dxva2 |
| `GetVCPFeatureAndVCPFeatureReply` | `windows::Win32::Devices::Display` | `Win32_Devices_Display` | dxva2 |
| `SetVCPFeature` | `windows::Win32::Devices::Display` | `Win32_Devices_Display` | dxva2 |
| `GetDisplayConfigBufferSizes`, `QueryDisplayConfig` | `windows::Win32::Devices::Display` | `Win32_Devices_Display` (+ `Win32_Foundation` por `WIN32_ERROR`) | user32 |
| `DisplayConfigGetDeviceInfo`, `DISPLAYCONFIG_TARGET_DEVICE_NAME` | `windows::Win32::Devices::Display` | `Win32_Devices_Display` + `Win32_Foundation` | user32 |
| `HMONITOR` | `windows::Win32::Graphics::Gdi` | `Win32_Graphics_Gdi` | — |

Firmas relevantes para T4 (0.101.0):

- `GetPhysicalMonitorsFromHMONITOR(HMONITOR, &mut [PHYSICAL_MONITOR]) -> windows::core::Result<()>`
  y `DestroyPhysicalMonitor(HANDLE) -> Result<()>`.
- `GetMonitorBrightness`, `SetMonitorBrightness`, `GetVCPFeatureAndVCPFeatureReply`,
  `SetVCPFeature` devuelven `i32` (0 = fallo; no son `Result`).
  `GetVCPFeatureAndVCPFeatureReply(h, code, Option<*mut MC_VCP_CODE_TYPE>, *mut u32, Option<*mut u32>)`.
- `QueryDisplayConfig(...)` y `GetDisplayConfigBufferSizes(...)` devuelven `WIN32_ERROR`;
  `DisplayConfigGetDeviceInfo(*mut DISPLAYCONFIG_DEVICE_INFO_HEADER) -> i32`.

> [!WARNING]
> Hallazgos para T4:
> - El campo se llama **`edidProductCodeId`** (no `edidProductCode`). `edidManufactureId`
>   sí coincide. Además están `connectorInstance` y `outputTechnology` (para el sufijo `DP1`/`HDMI1` de RF-02).
> - `PHYSICAL_MONITOR` es `#[repr(packed(1))]`: tomar `&pm.szPhysicalMonitorDescription`
>   es error E0793; hay que copiar el campo antes (`{ pm.szPhysicalMonitorDescription }`).
> - El crate `windows` 0.101 enlaza con `raw-dylib`, así que el build cruzado
>   necesita `x86_64-w64-mingw32-dlltool` en el PATH (ver supuesto 4).

## Supuesto 2 — `QueryDisplayConfig` entrega nombre amigable + EDID 🟡

- **Parte compilable: CONFIRMADA.** `probe::probe_display_config()` recorre las rutas activas
  (`QDC_ONLY_ACTIVE_PATHS`), pide `DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME` y lee
  `monitorFriendlyDeviceName`, `edidManufactureId`, `edidProductCodeId`, `connectorInstance`
  y `outputTechnology`. Compila para `x86_64-pc-windows-gnu`.
- **Ejecución en el PC con los 2 monitores: PENDIENTE (T4 con `examples/ddc_probe.rs`, T11).**
  No se puede ejecutar en el NUC.

## Supuesto 3 — Ambos monitores responden a DDC/CI ⏳

**PENDIENTE de hardware (T4/T11).** Requiere el PC con Windows (prueba con el
BrilloTray.exe anterior, ClickMonitorDDC o el `ddc_probe` de T4). El probe de T0
(`probe::probe_hmonitor`) ya lee por ambas vías (`GetMonitorBrightness` y VCP 0x10)
para facilitar esa prueba.

## Supuesto 4 — Binario release < 3 MB 🟡

Perfil release del workspace: `opt-level = "z"`, `lto = true`, `codegen-units = 1`,
`panic = "abort"`, `strip = true`.

| Binario (esqueleto T0) | Comando | Tamaño |
|---|---|---|
| `target/x86_64-pc-windows-gnu/release/brillotray.exe` | `cargo build --release --target x86_64-pc-windows-gnu` | **245 760 bytes** (240 KiB) |
| `target/release/brillotray` (Linux) | `cargo build --release` | **281 304 bytes** (275 KiB) |

- El binario actual es solo el esqueleto (main de T0 enlazando los 4 crates; el probe no
  se referencia desde `main`, así que LTO lo elimina). Sirve como línea base, no como
  medición de la app final.
- **La meta oficial RNF-01 (≤ 3 MB) se mide en CI con toolchain `x86_64-pc-windows-msvc`
  y `+crt-static` (T8)**, y se re-mide en el PC en T11.

> [!IMPORTANT]
> El build release gnu falló la primera vez con
> `error calling dlltool 'x86_64-w64-mingw32-dlltool': No such file or directory`:
> el wrapper `~/.cargo/bin/x86_64-w64-mingw32-gcc` está en el PATH, pero `dlltool` vive en
> `~/.local/mingw/usr/bin/`, que no lo está. Se resolvió **solo para el comando**, sin tocar
> nada fuera del repo:
> `PATH="$HOME/.local/mingw/usr/bin:$PATH" cargo build --release --target x86_64-pc-windows-gnu`.
> `cargo check` no lo necesita. Recomendación para el orquestador: agregar esa carpeta al
> PATH del NUC (o un wrapper `x86_64-w64-mingw32-dlltool` en `~/.cargo/bin`).

---

## Decisiones T0

Interpretaciones tomadas donde la spec no fija el detalle. Todas son contrato y
solo el orquestador puede cambiarlas.

### Workspace y lints
1. `resolver = "2"`, edición 2021, versión `0.1.0` común vía `[workspace.package]`.
2. Lints de workspace (heredados por los 4 crates con `[lints] workspace = true`):
   `clippy::unwrap_used = "deny"`, `clippy::expect_used = "deny"` (RNF-09) y
   `missing_docs = "warn"` (con `-D warnings` obliga doc comment en todo ítem público).
   `clippy.toml` permite `unwrap`/`expect` solo en pruebas (`allow-unwrap-in-tests`,
   `allow-expect-in-tests`).
3. `thiserror` versión 2 (última estable); `chrono 0.4` con features por defecto + `serde`.
4. `brillotray` depende de los otros 3 crates por ruta; `brillo-win`/`brillo-ui` dependen de `brillo-core`.
5. Se crean solo los archivos de T0. No se crean `config.rs`, `scheduler.rs`, `sun.rs`,
   `fade.rs` (T1–T3), ni los módulos de `brillo-win`/`brillo-ui` (T4–T7), ni `res/`,
   `build.rs`, `tests/`, `.github/` (T8/T9). `brillo-win/src/lib.rs`, `brillo-ui/src/lib.rs`
   y `brillotray/src/main.rs` son stubs con doc comment.
6. Probe del supuesto 1 como módulo `brillo_win::probe` (`#[cfg(windows)]`), no como
   ejemplo, para no ocupar `examples/ddc_probe.rs` (de T4). T4 puede borrarlo o absorberlo.

### `model.rs`
7. Derives agregados (aditivos) además de los de la spec, para pruebas y para JSON de IPC:
   `MonitorInfo` suma `PartialEq, Eq`; `Target`, `Level`, `Action`, `Trigger`, `Rule`,
   `DaySet`, `SunKind`, `RunSpec` llevan `Clone, Debug, PartialEq, Eq, Hash, Serialize,
   Deserialize` (`Level`, `DaySet`, `SunKind` además `Copy`).
8. `MonitorId` implementa `Display` (muestra el string; lo usan los mensajes de `BackendError`).
9. Enums serializados en `snake_case` (`"all"`, `{"index":1}`, `{"abs":45}`, `{"rel":-10}`,
   `"sunrise"`/`"sunset"`).
10. `DaySet(pub u8)`: máscara de bits, bit 0 = lunes … bit 6 = domingo
    (`Weekday::num_days_from_monday`). Constantes `NONE`, `ALL` (`"todos"`, y `Default`),
    `WEEKDAYS` (`"lun-vie"`), `WEEKEND` (`"sab-dom"`); helpers `contains(Weekday)` y `with(Weekday)`.
11. `SunKind { Sunrise, Sunset }` (nombres en inglés como el resto de los contratos).
12. `RunSpec { command: String, timeout_ms: u32 }`: `command` es el texto de `ejecutar` tal cual
    (separar programa/argumentos y decidir si va por `cmd` es de T5, semántica 9);
    `RunSpec::new(cmd)` usa `DEFAULT_TIMEOUT_MS = 30_000` (RF-16).
13. `Level::Rel(i8)` cubre −128..=127; valores fuera de 0–100 en absolutos los rechaza T1.
14. Perfiles (`[perfiles]`), `[general]`, `[atajos]` y `[monitores]` no tienen tipo en los
    contratos: los define T1 dentro de `Config` en `config.rs`.

### `backend.rs`
15. `BackendError` suma `Clone, PartialEq, Eq` (para la cola de fallos del mock y `assert_eq!`)
    y mensajes `#[error]` en español: `NotFound` → "monitor no encontrado: {id}",
    `NoDdc` → "el monitor {id} no soporta DDC/CI", `Io` → "error de E/S: {msg}".

### `engine.rs` (solo tipos)
16. `Sender` es `std::sync::mpsc::Sender` (la spec usa `recv_timeout`, de `std::sync::mpsc`).
17. `Event` deriva `Clone, Debug` (no `PartialEq`: `Sender` no lo implementa).
    `Command` deriva `Clone, Debug, PartialEq, Eq`.
18. `Event::Tick`: despertar por tiempo (próximo disparador o paso de fade).

### `ipc.rs` (solo tipos)
19. Campos de las variantes: `Get { target: Target }` (`Target::All` = todos),
    `Set { actions: Vec<Action> }`, `Rule { name: String }`.
20. `IpcRequest` se serializa con etiqueta interna `"op"` en snake_case:
    `{"op":"list"}`, `{"op":"get","target":"all"}`, `{"op":"rule","name":"noche"}`.
    El sobre con versión `"v":1` lo agrega T6 alrededor de este tipo.
21. `IpcResponse` deriva `Clone, Debug, PartialEq, Serialize, Deserialize`
    (sin `Eq` por `serde_json::Value`).
22. Constantes de código alineadas con RF-19: `CODE_OK = 0`, `CODE_USAGE = 1`,
    `CODE_MONITOR_NOT_FOUND = 2`, `CODE_DDC_FAILURE = 3`, `CODE_CONFIG_ERROR = 4`,
    `CODE_NO_RESPONSE = 5`.

### `clock.rs`
23. `trait Clock` exactamente como la spec, sin supertraits (`Send`/`Sync` se piden donde
    haga falta, por ejemplo `Arc<dyn Clock + Send + Sync>`). Impl genéricas para `Arc<C>`,
    `&C` y `Box<C>`.
24. `FakeClock` usa `Arc<Mutex<DateTime<Local>>>`: sus clones comparten la hora.
    Métodos `new(start)`, `advance(chrono::Duration)` (admite negativos) y `set(instant)`.
25. Mutex envenenado: se recupera con `into_inner()` en vez de hacer pánico (RNF-09).

### `mock.rs`
26. `MockBackend` siempre compilado en `brillo-core` (no detrás de un feature), para que
    T3, T7 y T9 lo usen sin configuración; LTO lo elimina del release si no se usa.
    La "feature mock" de T7 puede ser un feature de `brillo-ui`.
27. Los clones de `MockBackend` comparten estado (`Arc<Mutex<_>>`): la prueba se queda
    con uno y entrega otro al hilo trabajador.
28. Cola de fallos: `fail_next(op, id, error)` / `fail_times(..., n)` con
    `MockOp { List, Get, Set, Any }` e `id: Option<MonitorId>` (`None` = cualquiera).
    Cada llamada consume el **primer** fallo pendiente que coincida.
29. Cada `set` (exitoso o fallido) queda en `sets()` como
    `SetRecord { at, id, pct, result }`; `at` sale del `Clock` del mock
    (`with_clock`, por defecto `SystemClock`).
30. Latencia artificial con `with_latency(Duration)` (`thread::sleep` sin tener el candado).
31. Monitores con DDC sin brillo inicial parten en 50 %; sin DDC, `brightness = None`
    y `get`/`set` devuelven `NoDdc`. `set` con `pct > 100` devuelve `Io`.
32. Utilidades: `two_monitors()` (`SAM-7123-DP1`/`principal`/70 % y
    `GSM-5B7F-HDMI1`/`secundario`/60 %), `monitor(...)`, `set_ddc`, `set_monitors`,
    `brightness_of`, `pending_failures`, `clear_sets`.

### `log.rs`
33. "1 MB × 3" = archivo actual `brillotray.log` + respaldos `brillotray.log.1` y
    `brillotray.log.2` (máximo 3 archivos, cada uno ≤ 1 048 576 bytes salvo una línea
    individual mayor que el límite).
34. Se rota **antes** de escribir la línea que haría pasar el límite; el archivo se cierra
    antes de renombrarlo (necesario en Windows).
35. Formato de línea: `AAAA-MM-DD HH:MM:SS.mmm NIVEL mensaje`, niveles
    `ERROR`, `WARN`, `INFO`, `DEBUG`. Hora con `chrono::Local::now()`.
36. `Logger` es `Send + Sync` (se comparte con `Arc<Logger>`), no hay logger global;
    los métodos devuelven `io::Result<()>` y nunca hacen pánico.
37. `default_log_dir()` = `%LOCALAPPDATA%\BrilloTray\logs` (`None` si la variable no existe).
    `Logger::with_limits(dir, max_bytes, max_files)` existe para pruebas.
