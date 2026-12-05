//! Binario de BrilloTray: decide entre modo bandeja y CLI y cablea los hilos
//! (UI, motor, trabajador DDC y pipe).
//!
//! Stub de T0: `cli.rs` lo agrega T6 y `main.rs`/`app.rs` reales los escribe T10.

mod ui3d;

fn main() {
    println!("BrilloTray {} (esqueleto T0)", env!("CARGO_PKG_VERSION"));
}
