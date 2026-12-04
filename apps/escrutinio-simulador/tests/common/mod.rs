//! Lo que comparten los tests que ejecutan el binario.

use std::process::{Command, Output};

/// El extracto real de los ficheros de Interior: Ceuta y Melilla.
pub const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");

pub fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_escrutinio-simulador"))
        .args(args)
        .output()
        .expect("binary runs")
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}
