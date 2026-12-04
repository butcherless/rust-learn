//! Los errores de este adaptador y su traducción a los de la aplicación.

use std::error::Error as _;

use thiserror::Error;
use tokio_postgres::error::SqlState;

use crate::application::StorageError;

/// El error de [`PgError::OldSchema`].
pub const OLD_SCHEMA_MESSAGE: &str = "la base tiene las tablas de una versión anterior; \
     bórrala con `docker compose -f compose/escrutinio.yaml down`";

#[derive(Debug, Error)]
pub enum PgError {
    #[error("no se pudo conectar con PostgreSQL")]
    Connect(#[source] tokio_postgres::Error),
    #[error("falló una sentencia de PostgreSQL")]
    Query(#[from] tokio_postgres::Error),
    #[error("PostgreSQL no responde")]
    Timeout,
    #[error("la fila de {0} tiene un número fuera de rango")]
    OutOfRange(String),
    #[error("{OLD_SCHEMA_MESSAGE}")]
    OldSchema,
}

/// Si el SQLSTATE o el estado de la conexión dicen que no se puede acceder a PostgreSQL: conexión
/// (clase 08), recursos (53), intervención, como un apagado o una consulta cancelada (57), o un
/// límite de la transacción vencido (25P03 y 25P04). Que PostgreSQL rechace la contraseña (clase
/// 28) o que la base no exista (3D000) no lo es: reintentar no lo arregla.
fn is_unreachable(disconnected: bool, code: Option<&SqlState>) -> bool {
    disconnected
        || code.is_some_and(|code| {
            ["08", "53", "57", "25P03", "25P04"]
                .iter()
                .any(|class| code.code().starts_with(class))
        })
}

/// Del error de este adaptador al de la aplicación.
pub(super) fn storage_error(error: PgError) -> StorageError<PgError> {
    let unavailable = match &error {
        PgError::Timeout => true,
        PgError::Connect(cause) | PgError::Query(cause) => {
            let io = cause.source().is_some_and(|s| s.is::<std::io::Error>());
            is_unreachable(cause.is_closed() || io, cause.code())
        }
        PgError::OutOfRange(_) | PgError::OldSchema => false,
    };
    if unavailable {
        StorageError::Unavailable(error)
    } else {
        StorageError::Internal(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_access_failures_are_unreachable() {
        [
            ("closed connection", true, None, true),
            ("connection failure", false, Some("08006"), true),
            ("too many connections", false, Some("53300"), true),
            ("admin shutdown", false, Some("57P01"), true),
            ("statement timeout", false, Some("57014"), true),
            ("idle in transaction timeout", false, Some("25P03"), true),
            ("transaction timeout", false, Some("25P04"), true),
            ("server starting up", false, Some("57P03"), true),
            ("wrong password", false, Some("28P01"), false),
            ("role that may not log in", false, Some("28000"), false),
            ("missing database", false, Some("3D000"), false),
            ("failed transaction", false, Some("25P02"), false),
            ("undefined table", false, Some("42P01"), false),
            ("check violation", false, Some("23514"), false),
            ("decoding, without SQLSTATE", false, None, false),
        ]
        .into_iter()
        .for_each(|(case, disconnected, code, expected)| {
            let code = code.map(SqlState::from_code);
            assert_eq!(
                is_unreachable(disconnected, code.as_ref()),
                expected,
                "{case}"
            );
        });
    }

    #[test]
    fn a_row_out_of_range_is_an_internal_error() {
        let error = storage_error(PgError::OutOfRange("51".to_owned()));
        assert!(matches!(error, StorageError::Internal(_)), "{error:?}");
    }
}
