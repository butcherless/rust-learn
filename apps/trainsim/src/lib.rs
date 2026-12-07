//! Simulador de puesto de mando de la línea Madrid – Sevilla. La fuente de verdad es
//! `docs/especificacion-ctc.html`; cada módulo cita las reglas que cumple.

pub mod domain;
#[cfg(test)]
pub(crate) mod fixtures;
pub mod runtime;
pub mod simulation;
pub mod view;
pub mod web;
