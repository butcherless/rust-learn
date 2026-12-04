//! La conexión que lee los snapshots para la API. La conversión de filas (`TotalsRow`) es pura.

use std::sync::Arc;

use escrutinio_contrato::CandidacyTotal;
use tokio::sync::Mutex;
use tokio_postgres::Client;

use super::error::{PgError, storage_error};
use super::{DEADLINE, connect, within};
use crate::application::{SnapshotSource, StorageError};
use crate::domain::snapshot::ProvinceTotals;

/// El límite de la sesión que lee.
const READ_LIMITS: &str = "SET statement_timeout = '2s';";

/// Lo acumulado de cada provincia con alguna mesa, válida o rechazada, en una sola sentencia: así
/// las mesas, las rechazadas y los votos son de un mismo instante.
const SELECT_TOTALS: &str = "
WITH valid AS (
    SELECT p.provincia, p.mesas, p.censo, p.votantes, p.blancos, p.nulos,
           floor(extract(epoch FROM now() - p.actualizada))::bigint AS segundos,
           array_remove(array_agg(v.candidatura ORDER BY v.votos DESC, v.candidatura), NULL) AS candidaturas,
           array_remove(array_agg(c.siglas      ORDER BY v.votos DESC, v.candidatura), NULL) AS siglas,
           array_remove(array_agg(v.votos       ORDER BY v.votos DESC, v.candidatura), NULL) AS votos
    FROM provincia_snapshot p
    LEFT JOIN votos_provincia v USING (provincia)
    LEFT JOIN candidatura c ON c.codigo = v.candidatura
    GROUP BY p.provincia, p.mesas, p.censo, p.votantes, p.blancos, p.nulos, p.actualizada
), rejected AS (
    SELECT provincia, count(*) AS rechazadas FROM mesa
    WHERE motivo IS NOT NULL GROUP BY provincia
)
SELECT COALESCE(valid.provincia, rejected.provincia),
       COALESCE(valid.mesas, 0), COALESCE(rejected.rechazadas, 0),
       COALESCE(valid.censo, 0), COALESCE(valid.votantes, 0),
       COALESCE(valid.blancos, 0), COALESCE(valid.nulos, 0), valid.segundos,
       COALESCE(valid.candidaturas, '{}'::bigint[]),
       COALESCE(valid.siglas, '{}'::text[]),
       COALESCE(valid.votos, '{}'::bigint[])
FROM valid FULL JOIN rejected ON rejected.provincia = valid.provincia
ORDER BY 1";

/// Una conexión para leer, con sus límites.
async fn open_reader(url: &str) -> Result<Client, PgError> {
    let client = connect(url).await?;
    client.batch_execute(READ_LIMITS).await?;
    Ok(client)
}

/// La conexión que lee los snapshots para la API. Es `None` cuando se descartó.
pub struct PgSnapshots {
    url: String,
    client: Mutex<Option<Arc<Client>>>,
}

impl PgSnapshots {
    pub async fn connect(url: &str) -> Result<Self, PgError> {
        let client = open_reader(url).await?;
        Ok(Self {
            url: url.to_owned(),
            client: Mutex::new(Some(Arc::new(client))),
        })
    }

    /// La conexión en uso o, si se perdió, una nueva.
    async fn client(&self) -> Result<Arc<Client>, PgError> {
        let mut current = self.client.lock().await;
        if let Some(client) = current.as_ref().filter(|client| !client.is_closed()) {
            return Ok(Arc::clone(client));
        }
        let client = Arc::new(open_reader(&self.url).await?);
        *current = Some(Arc::clone(&client));
        Ok(client)
    }

    async fn read(&self) -> Result<Vec<ProvinceTotals>, PgError> {
        self.client()
            .await?
            .query(SELECT_TOTALS, &[])
            .await?
            .iter()
            .map(|row| {
                Ok(TotalsRow {
                    province: row.try_get(0)?,
                    stations: row.try_get(1)?,
                    rejected: row.try_get(2)?,
                    census: row.try_get(3)?,
                    voters: row.try_get(4)?,
                    blank: row.try_get(5)?,
                    invalid: row.try_get(6)?,
                    seconds_since_last: row.try_get(7)?,
                    candidacies: row.try_get(8)?,
                    acronyms: row.try_get(9)?,
                    votes: row.try_get(10)?,
                })
                .and_then(ProvinceTotals::try_from)
            })
            .collect()
    }
}

impl SnapshotSource for PgSnapshots {
    type Error = PgError;

    async fn totals(&self) -> Result<Vec<ProvinceTotals>, StorageError<PgError>> {
        let result = within(DEADLINE, self.read()).await;
        // Una conexión que no contesta no se cierra sola: hay que descartarla.
        if matches!(result, Err(PgError::Timeout)) {
            *self.client.lock().await = None;
        }
        result.map_err(storage_error)
    }
}

/// Una fila de `SELECT_TOTALS`, con los tipos de PostgreSQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotalsRow {
    pub province: String,
    pub stations: i64,
    pub rejected: i64,
    pub census: i64,
    pub voters: i64,
    pub blank: i64,
    pub invalid: i64,
    /// Segundos desde la última mesa válida; `NULL` si la provincia solo tiene rechazadas.
    pub seconds_since_last: Option<i64>,
    pub candidacies: Vec<i64>,
    pub acronyms: Vec<String>,
    pub votes: Vec<i64>,
}

impl TryFrom<TotalsRow> for ProvinceTotals {
    type Error = PgError;

    fn try_from(row: TotalsRow) -> Result<Self, PgError> {
        let out_of_range = || PgError::OutOfRange(row.province.clone());
        let unsigned = |n: i64| u64::try_from(n).map_err(|_| out_of_range());
        let votes = row
            .candidacies
            .iter()
            .zip(&row.acronyms)
            .zip(&row.votes)
            .map(|((&candidacy, acronym), &votes)| {
                Ok(CandidacyTotal {
                    candidacy: u32::try_from(candidacy).map_err(|_| out_of_range())?,
                    acronym: acronym.clone(),
                    votes: unsigned(votes)?,
                })
            })
            .collect::<Result<Vec<_>, PgError>>()?;
        Ok(ProvinceTotals {
            stations: u32::try_from(row.stations).map_err(|_| out_of_range())?,
            rejected: u32::try_from(row.rejected).map_err(|_| out_of_range())?,
            census: unsigned(row.census)?,
            voters: unsigned(row.voters)?,
            blank: unsigned(row.blank)?,
            invalid: unsigned(row.invalid)?,
            seconds_since_last: row.seconds_since_last.map(unsigned).transpose()?,
            votes,
            province: row.province,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> TotalsRow {
        TotalsRow {
            province: "51".to_owned(),
            stations: 2,
            rejected: 1,
            census: 200,
            voters: 106,
            blank: 2,
            invalid: 4,
            seconds_since_last: Some(7),
            candidacies: vec![1, 2],
            acronyms: vec!["AAA".to_owned(), "BBB".to_owned()],
            votes: vec![60, 40],
        }
    }

    #[test]
    fn converts_a_row_into_totals() {
        let totals = ProvinceTotals::try_from(row());
        assert_eq!(
            totals.ok(),
            Some(ProvinceTotals {
                province: "51".to_owned(),
                stations: 2,
                rejected: 1,
                census: 200,
                voters: 106,
                blank: 2,
                invalid: 4,
                seconds_since_last: Some(7),
                votes: vec![
                    CandidacyTotal {
                        candidacy: 1,
                        acronym: "AAA".to_owned(),
                        votes: 60
                    },
                    CandidacyTotal {
                        candidacy: 2,
                        acronym: "BBB".to_owned(),
                        votes: 40
                    },
                ],
            })
        );
    }

    #[test]
    fn a_province_with_only_rejected_stations_has_no_last_time() {
        let totals = ProvinceTotals::try_from(TotalsRow {
            seconds_since_last: None,
            ..row()
        });
        assert_eq!(totals.ok().map(|t| t.seconds_since_last), Some(None));
    }

    #[test]
    fn rejects_negative_or_too_large_numbers() {
        [
            TotalsRow {
                stations: -1,
                ..row()
            },
            TotalsRow {
                stations: i64::from(u32::MAX) + 1,
                ..row()
            },
            TotalsRow {
                rejected: -1,
                ..row()
            },
            TotalsRow {
                census: -1,
                ..row()
            },
            TotalsRow {
                votes: vec![60, -1],
                ..row()
            },
            TotalsRow {
                candidacies: vec![1, -2],
                ..row()
            },
            TotalsRow {
                seconds_since_last: Some(-1),
                ..row()
            },
        ]
        .into_iter()
        .for_each(|row| {
            let error = ProvinceTotals::try_from(row.clone()).map_err(|e| e.to_string());
            assert_eq!(
                error.err().as_deref(),
                Some("la fila de 51 tiene un número fuera de rango"),
                "{row:?}"
            );
        });
    }
}
