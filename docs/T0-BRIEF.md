# T0 — Esqueleto y contratos (MBrightNess)

## Contexto verificado
- Repo NUEVO y vacío: `/home/yera/brillotray` (solo existe `docs/SPEC.md`, la especificación completa pegada allí).
- `docs/SPEC.md` es la ÚNICA fuente de verdad. Léela COMPLETA antes de empezar. Las secciones que aplican a T0: "Resumen y decisiones" (stack fijo + los 4 supuestos), "Arquitectura y contratos" (estructura de carpetas, hilos, contratos), "Tareas para subagentes → T0", RF-22 (log rotado), RNF-09 (sin unwrap).
- Tu tarea es SOLO T0. NO implementes lógica de T1–T12 (parser, planificador, motor, DDC real, UI, CLI, CI).

## Entregables
1. Workspace `Cargo.toml` con los 4 crates (`brillo-core`, `brillo-win`, `brillo-ui`, `brillotray`) y perfil release exacto: `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`.
2. Estructura de carpetas de la sección "Estructura de carpetas", solo con los archivos de T0; los demás crates quedan como stubs mínimos que compilan (`lib.rs`/`main.rs` con doc comment).
3. Contratos EXACTOS de "Contratos (brillo-core)": `model.rs`, `backend.rs`, `engine.rs` (SOLO tipos, sin lógica), `ipc.rs` (SOLO tipos). Define también los tipos referenciados que falten (`RunSpec`, `DaySet`, `SunKind`, campos de cada variante de `IpcRequest`, etc.) con la interpretación más directa; anota CADA inferencia en `docs/SUPUESTOS.md` → sección "Decisiones T0".
4. `mock.rs`: `MockBackend` configurable (monitores, cola de fallos programados, registro de cada `set` con marca de tiempo) que cumpla `BrightnessBackend`.
5. `clock.rs`: `trait Clock { fn now(&self) -> DateTime<Local>; }` con `SystemClock` y `FakeClock` (avanzable a mano).
6. `log.rs`: logger mínimo a archivo con rotación 1 MB × 3 archivos (RF-22), sin `tracing`.
7. Dependencias mínimas: `chrono` (con feature `serde`), `serde`, `serde_json`, `thiserror`. NO agregues `toml` (lo usa T1). El crate `windows` (última versión estable) solo en `brillo-win`, si lo necesitas para el supuesto 1.
8. Pruebas unitarias mínimas que ejerciten `MockBackend`, `FakeClock` y la rotación del log.
9. `docs/SUPUESTOS.md` con los 4 supuestos:
   - **Supuesto 1** (módulo y feature flag de `GetPhysicalMonitorsFromHMONITOR`, `GetMonitorBrightness`, `SetMonitorBrightness`, `GetVCPFeatureAndVCPFeatureReply`, `SetVCPFeature`): confírmalo COMPILANDO. Agrega el crate `windows` a `brillo-win` con los features `Win32_*` necesarios y escribe un probe de compilación (ejemplo o módulo `#[cfg(windows)]`) que referencie esas 5 funciones y también `QueryDisplayConfig`/`DisplayConfigGetDeviceInfo` con `DISPLAYCONFIG_TARGET_DEVICE_NAME` (campos `edidManufactureId` y `edidProductCode`). Verifica con `cargo check --target x86_64-pc-windows-gnu --all-targets`. Anota versión del crate, módulo exacto (`windows::Win32::...`) y features usados.
   - **Supuesto 2** (QueryDisplayConfig entrega nombre amigable + EDID de los 2 monitores): la parte compilable queda confirmada con el probe; la EJECUCIÓN en el PC queda PENDIENTE (T4/T11). Márcalo así.
   - **Supuesto 3** (ambos monitores responden a DDC/CI): PENDIENTE de hardware (T4/T11). Márcalo.
   - **Supuesto 4** (release < 3 MB): construye `cargo build --release --target x86_64-pc-windows-gnu` (el linker mingw YA está disponible en el PATH: `~/.cargo/bin/x86_64-w64-mingw32-gcc`) y `cargo build --release` en Linux, y anota el tamaño exacto de ambos binarios (`ls -l` o `stat -c %s`). Deja claro que la meta oficial ≤ 3 MB se mide en CI con toolchain msvc (T8).
   - Sección **"Decisiones T0"**: cada tipo/interpretación que inferiste de la spec.
10. Cero `unwrap()`/`expect()` fuera de tests (RNF-09); doc comment en todo tipo público.

## Verificación obligatoria (debe pasar; pega la salida real en tu informe final)
```
cargo fmt --check        (o cargo fmt si hay que formatear)
cargo clippy --all-targets -- -D warnings
cargo test -p brillo-core
cargo check --target x86_64-pc-windows-gnu --all-targets
cargo build --release --target x86_64-pc-windows-gnu   (anota tamaño del .exe)
cargo build --release                                    (anota tamaño en Linux)
```

## Restricciones
- NO hagas `git commit`, `push`, `rebase` ni crees ramas (lo hace el orquestador).
- Toca SOLO los archivos de T0 + `docs/SUPUESTOS.md`. No modifiques `docs/SPEC.md`.
- No instales paquetes del sistema (no hay sudo).
- Idioma de código (comentarios/docs) y de todos los informes: español.
- Si un comando de build es bloqueado por el hook de alcance, repórtalo en tu informe en vez de saltártelo.
