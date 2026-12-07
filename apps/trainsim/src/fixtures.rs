//! Los datos de prueba que comparten los tests unitarios.

use std::sync::Arc;

use jiff::Timestamp;

use crate::domain::line::Line;

/// La hora de arranque de los tests: el lunes 7 de diciembre de 2026 a las 06:00 en Madrid.
pub fn start() -> Timestamp {
    "2026-12-07T05:00:00Z".parse().expect("hora válida")
}

/// La línea de la especificación.
pub fn line() -> Line {
    Line::madrid_sevilla().expect("la línea de la especificación es válida")
}

/// La línea de la especificación, compartida como la comparten los actores.
pub fn shared_line() -> Arc<Line> {
    Arc::new(line())
}
