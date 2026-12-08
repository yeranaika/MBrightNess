//! Binario de MBrightNess: sin argumentos arranca el modo bandeja; con
//! argumentos (`list`, `set`, `--json`, …) actúa como CLI (RF-17).

mod app;

use std::ffi::OsString;

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let code = if args.is_empty() {
        app::run_tray()
    } else {
        app::run_cli(args)
    };
    std::process::exit(code);
}
