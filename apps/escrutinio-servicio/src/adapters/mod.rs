//! Lo que toca el mundo: la API HTTP (`http`, con sus errores en `problem`), PostgreSQL
//! (`postgres`), Kafka (`kafka`) y la consola (`cli`). `examples` son los ejemplos del OpenAPI.

pub mod cli;
pub mod examples;
pub mod http;
pub mod kafka;
pub mod postgres;
pub mod problem;

use std::error::Error;

/// El error con toda su cadena de causas, para el registro.
fn chain(error: &(dyn Error + 'static)) -> String {
    std::iter::successors(Some(error), |&error| error.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::StorageError;
    use crate::application::fakes::Down;

    #[test]
    fn logs_an_error_with_its_causes() {
        assert_eq!(
            chain(&StorageError::Unavailable(Down)),
            "no se puede acceder a los datos: caído"
        );
    }
}
