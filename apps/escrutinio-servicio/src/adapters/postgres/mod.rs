//! PostgreSQL (requisitos de escrutinio, «PostgreSQL»): las tablas, la transacción de cada mesa y
//! la lectura de los snapshots.
//!
//! `PgStore` (`writer`) y `PgSnapshots` (`reader`) usan conexiones distintas: la transacción
//! necesita la conexión en exclusiva y las lecturas de la API no deben esperarla. Las dos abren
//! otra si la pierden, y dan a cada lectura y a cada mesa el plazo `DEADLINE`. La lectura es una
//! sola sentencia, así que ve un estado coherente aunque el consumidor esté escribiendo. `error`
//! decide qué fallos son de acceso. Lo puro se prueba en cada módulo; el resto, en
//! `tests/postgres.rs`.

mod error;
mod reader;
mod writer;

use std::future::Future;
use std::time::Duration;

use tokio_postgres::{Client, NoTls};

pub use error::{OLD_SCHEMA_MESSAGE, PgError};
pub use reader::{PgSnapshots, TotalsRow};
pub use writer::PgStore;

/// El plazo de una operación completa con PostgreSQL, incluida la conexión. Cubre lo que no cubren
/// los límites de la sesión, que aplica el servidor: que este deje de contestar.
const DEADLINE: Duration = Duration::from_secs(5);

/// Abre una conexión y la atiende en una tarea de tokio.
async fn connect(url: &str) -> Result<Client, PgError> {
    let (client, connection) = tokio_postgres::connect(url, NoTls)
        .await
        .map_err(PgError::Connect)?;
    tokio::spawn(async move {
        if let Err(error) = connection.await {
            eprintln!("error: conexión con PostgreSQL: {error}");
        }
    });
    Ok(client)
}

/// El resultado de `operation`, o [`PgError::Timeout`] si no llega en `deadline`.
async fn within<T>(
    deadline: Duration,
    operation: impl Future<Output = Result<T, PgError>>,
) -> Result<T, PgError> {
    tokio::time::timeout(deadline, operation)
        .await
        .unwrap_or(Err(PgError::Timeout))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::StorageError;
    use error::storage_error;

    #[tokio::test]
    async fn gives_up_on_an_operation_that_does_not_answer() {
        let silent = std::future::pending::<Result<(), PgError>>();
        let error = within(Duration::from_millis(1), silent)
            .await
            .expect_err("no answer");
        assert_eq!(error.to_string(), "PostgreSQL no responde");
        let error = storage_error(error);
        assert!(matches!(error, StorageError::Unavailable(_)), "{error:?}");
    }
}
