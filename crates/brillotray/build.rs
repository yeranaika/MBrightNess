//! Embebe icono y manifest (PerMonitorV2, asInvoker, Common Controls v6) en el
//! .exe. Fuera de Windows es un no-op, así `cargo build` en Linux no se rompe.
//! Con msvc usa `rc.exe`; con gnu usa `windres`. Si falta el compilador de
//! recursos al cruzar desde Linux, solo avisa y compila sin recursos; en CI
//! (variable `CI`) los recursos son obligatorios.

use std::path::{Path, PathBuf};

/// Ruta apta para un script .rc (barras normales, sin prefijo `\\?\`).
fn ruta_rc(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn main() {
    println!("cargo:rerun-if-changed=res/icono.ico");
    println!("cargo:rerun-if-changed=manifest/app.manifest");
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let (Some(raiz), Some(out)) = (
        std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from),
        std::env::var_os("OUT_DIR").map(PathBuf::from),
    ) else {
        println!("cargo:warning=CARGO_MANIFEST_DIR/OUT_DIR no definidos");
        return;
    };

    // El .rc se genera en OUT_DIR con rutas absolutas: independiente del cwd
    // de rc.exe / windres.
    let rc = format!(
        "1 ICON \"{}\"\n1 24 \"{}\"\n",
        ruta_rc(&raiz.join("res/icono.ico")),
        ruta_rc(&raiz.join("manifest/app.manifest")),
    );
    let rc_path = out.join("brillotray.rc");
    if let Err(e) = std::fs::write(&rc_path, rc) {
        println!("cargo:warning=no se pudo escribir el .rc: {e}");
        std::process::exit(1);
    }

    let resultado = embed_resource::compile(&rc_path, embed_resource::NONE);
    let r = if std::env::var_os("CI").is_some() {
        resultado.manifest_required()
    } else {
        resultado.manifest_optional()
    };
    if let Err(e) = r {
        println!("cargo:warning=no se pudieron embeber recursos: {e}");
        std::process::exit(1);
    }
}
