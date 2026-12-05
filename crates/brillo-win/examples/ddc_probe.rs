//! Sonda de hardware de T4/T11: lista cada monitor con su ID estable, rango
//! VCP y tiempos de lectura y escritura.
//!
//! Uso (solo Windows):
//!
//! ```text
//! cargo run -p brillo-win --example ddc_probe            # lista y mide
//! cargo run -p brillo-win --example ddc_probe -- 1000    # + 1000 escrituras alternadas por monitor
//! ```
//!
//! La escritura de la medición reescribe el valor actual (sin cambio visible).
//! Con un número N hace N escrituras alternando entre el valor actual y uno
//! cercano, imprime el `HandleCount` del proceso antes y después (RNF-10) y
//! restaura el brillo original.

#[cfg(windows)]
fn main() {
    use std::time::Instant;

    use brillo_core::backend::BrightnessBackend;
    use brillo_win::ddc::DdcBackend;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

    fn handle_count() -> Option<u32> {
        let mut n = 0u32;
        // SAFETY: pseudo-handle del proceso actual y puntero a variable local.
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) }
            .ok()
            .map(|()| n)
    }

    let stress: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);

    let mut backend = DdcBackend::new();
    let t0 = Instant::now();
    let monitors = match backend.list() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("list falló: {e}");
            std::process::exit(3);
        }
    };
    println!(
        "{} monitor(es) en {} ms",
        monitors.len(),
        t0.elapsed().as_millis()
    );
    let details = backend.details();

    for m in &monitors {
        let detail = details.iter().find(|d| d.id == m.id);
        println!("--- Monitor {} ---", m.index);
        println!("  nombre     : {}", m.name);
        println!("  ID estable : {}", m.id);
        if let Some(d) = detail {
            println!("  fabricante : {}", d.manufacturer);
            println!("  conector   : {}", d.connector);
            match d.range {
                Some((min, max)) => println!("  rango VCP  : mín {min}, máx {max}"),
                None => println!("  rango VCP  : (sin lectura)"),
            }
        }
        println!("  DDC/CI     : {}", if m.ddc { "sí" } else { "NO" });
        if !m.ddc {
            continue;
        }

        let t = Instant::now();
        let cur = match backend.get(&m.id) {
            Ok(v) => {
                println!("  lectura    : {v} % en {} ms", t.elapsed().as_millis());
                v
            }
            Err(e) => {
                println!("  lectura    : error: {e}");
                continue;
            }
        };
        let t = Instant::now();
        match backend.set(&m.id, cur) {
            Ok(()) => println!("  escritura  : {cur} % en {} ms", t.elapsed().as_millis()),
            Err(e) => println!("  escritura  : error: {e}"),
        }

        if stress > 0 {
            let other = if cur >= 1 { cur - 1 } else { cur + 1 };
            let before = handle_count();
            let t = Instant::now();
            let mut errors = 0u32;
            for i in 0..stress {
                let v = if i % 2 == 0 { other } else { cur };
                if backend.set(&m.id, v).is_err() {
                    errors += 1;
                }
            }
            let _ = backend.set(&m.id, cur);
            println!(
                "  estrés     : {stress} escrituras en {} ms, {errors} errores",
                t.elapsed().as_millis()
            );
            println!(
                "  HandleCount: antes {before:?} -> después {:?}",
                handle_count()
            );
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ddc_probe solo funciona en Windows.");
}
