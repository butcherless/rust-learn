//! Simulador de puesto de mando de las líneas Madrid – Sevilla (PZB 90) y Madrid – Valencia (ETCS 2). La fuente de verdad es
//! `docs/especificacion-ctc.html`; cada módulo cita las reglas que cumple.

pub mod console;
pub mod domain;
#[cfg(test)]
pub(crate) mod fixtures;
pub mod runtime;
pub mod simulation;
pub mod view;
pub mod web;
