//! PostgreSQL (requisitos de escrutinio, «PostgreSQL»): las tablas, la transacción de cada mesa y
//! la lectura de los snapshots.
//!
//! `PgStore` y `PgSnapshots` usan conexiones distintas: la transacción necesita la conexión en
//! exclusiva y las lecturas de la API no deben esperarla. Las dos abren otra si la pierden, y dan a
//! cada lectura y a cada mesa el plazo `DEADLINE`. La lectura es una sola sentencia, así que
//! ve un estado coherente aunque el consumidor esté escribiendo. La conversión de filas
//! (`TotalsRow`) es pura y se prueba aquí; el resto, en `tests/postgres.rs`.

use std::error::Error as _;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use escrutinio_contrato::{CandidacyTotal, StationMessage};
use thiserror::Error;
use tokio::sync::Mutex;
use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, NoTls};

use crate::application::{Recorded, SnapshotSource, StationStore, StorageError, Wipe};
use crate::domain::snapshot::ProvinceTotals;

/// Las tablas, si no existen. En `mesa`, `motivo` es `NULL` en las válidas y el índice parcial
/// sirve para contar las rechazadas sin recorrer las demás.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS mesa (
    provincia text NOT NULL,
    municipio text NOT NULL,
    distrito  text NOT NULL,
    seccion   text NOT NULL,
    mesa      text NOT NULL,
    censo     bigint NOT NULL,
    votantes  bigint NOT NULL,
    motivo    text,
    recibida  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (provincia, municipio, distrito, seccion, mesa),
    CHECK (censo >= 0 AND votantes >= 0),
    CHECK (motivo IS NOT NULL OR votantes <= censo)
);
CREATE INDEX IF NOT EXISTS mesa_rechazada_idx ON mesa (provincia) WHERE motivo IS NOT NULL;
CREATE TABLE IF NOT EXISTS provincia_snapshot (
    provincia text PRIMARY KEY,
    mesas     bigint NOT NULL,
    censo     bigint NOT NULL,
    votantes  bigint NOT NULL,
    blancos   bigint NOT NULL,
    nulos     bigint NOT NULL,
    actualizada timestamptz NOT NULL DEFAULT now(),
    CHECK (mesas >= 0 AND censo >= 0 AND blancos >= 0 AND nulos >= 0),
    CHECK (votantes >= 0 AND votantes <= censo)
);
CREATE TABLE IF NOT EXISTS candidatura (
    codigo bigint PRIMARY KEY,
    siglas text NOT NULL
);
CREATE TABLE IF NOT EXISTS votos_provincia (
    provincia   text NOT NULL REFERENCES provincia_snapshot (provincia),
    candidatura bigint NOT NULL REFERENCES candidatura (codigo),
    votos       bigint NOT NULL CHECK (votos >= 0),
    PRIMARY KEY (provincia, candidatura)
);
";

/// Si el esquema actual tiene las tablas de una versión anterior. No hay migraciones: crear `mesa`
/// junto a unos acumulados ya sumados contaría otra vez las mesas que volvieran a llegar.
const OLD_SCHEMA: &str = "
SELECT EXISTS (
    SELECT 1 FROM information_schema.columns
    WHERE table_schema = current_schema()
      AND (table_name = 'mesa_escrutada'
           OR (table_name = 'votos_provincia' AND column_name = 'siglas'))
)";

/// Los límites de la sesión que escribe (requisitos, «PostgreSQL»): transacciones cortas.
const LIMITS: &str = "
SET transaction_timeout = '5s';
SET statement_timeout = '2s';
SET idle_in_transaction_session_timeout = '1s';
";

/// El límite de la sesión que lee.
const READ_LIMITS: &str = "SET statement_timeout = '2s';";

/// El plazo de una operación completa con PostgreSQL, incluida la conexión. Cubre lo que no cubren
/// los límites de la sesión, que aplica el servidor: que este deje de contestar.
const DEADLINE: Duration = Duration::from_secs(5);

/// Inserta la mesa o, si estaba rechazada, la pasa a válida. No toca una que ya es válida.
const INSERT_STATION: &str = "
INSERT INTO mesa (provincia, municipio, distrito, seccion, mesa, censo, votantes)
VALUES ($1, $2, $3, $4, $5, $6, $7)
ON CONFLICT (provincia, municipio, distrito, seccion, mesa) DO UPDATE SET
    censo    = EXCLUDED.censo,
    votantes = EXCLUDED.votantes,
    motivo   = NULL,
    recibida = now()
WHERE mesa.motivo IS NOT NULL";

const INSERT_REJECTED: &str = "
INSERT INTO mesa (provincia, municipio, distrito, seccion, mesa, censo, votantes, motivo)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
ON CONFLICT DO NOTHING";

const UPSERT_SNAPSHOT: &str = "
INSERT INTO provincia_snapshot (provincia, mesas, censo, votantes, blancos, nulos)
VALUES ($1, 1, $2, $3, $4, $5)
ON CONFLICT (provincia) DO UPDATE SET
    mesas    = provincia_snapshot.mesas + 1,
    censo    = provincia_snapshot.censo + EXCLUDED.censo,
    votantes = provincia_snapshot.votantes + EXCLUDED.votantes,
    blancos  = provincia_snapshot.blancos + EXCLUDED.blancos,
    nulos    = provincia_snapshot.nulos + EXCLUDED.nulos,
    actualizada = now()";

/// Las candidaturas de la mesa que aún no estaban: valen las primeras siglas de cada código.
const INSERT_CANDIDACIES: &str = "
INSERT INTO candidatura (codigo, siglas)
SELECT c, s FROM unnest($1::bigint[], $2::text[]) AS t(c, s)
ON CONFLICT DO NOTHING";

const UPSERT_VOTES: &str = "
INSERT INTO votos_provincia (provincia, candidatura, votos)
SELECT $1, c, v FROM unnest($2::bigint[], $3::bigint[]) AS t(c, v)
ON CONFLICT (provincia, candidatura) DO UPDATE SET votos = votos_provincia.votos + EXCLUDED.votos";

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
/// límite de la transacción vencido (25P03 y 25P04).
fn is_unreachable(disconnected: bool, code: Option<&SqlState>) -> bool {
    disconnected
        || code.is_some_and(|code| {
            ["08", "53", "57", "25P03", "25P04"]
                .iter()
                .any(|class| code.code().starts_with(class))
        })
}

/// Del error de este adaptador al de la aplicación.
fn storage_error(error: PgError) -> StorageError<PgError> {
    let unavailable = match &error {
        PgError::Connect(_) | PgError::Timeout => true,
        PgError::Query(cause) => {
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

/// Una conexión para escribir, con sus límites.
async fn open_writer(url: &str) -> Result<Client, PgError> {
    let client = connect(url).await?;
    client.batch_execute(LIMITS).await?;
    Ok(client)
}

/// Una conexión para leer, con sus límites.
async fn open_reader(url: &str) -> Result<Client, PgError> {
    let client = connect(url).await?;
    client.batch_execute(READ_LIMITS).await?;
    Ok(client)
}

/// Los votantes de una mesa como `bigint`.
fn voters(station: &StationMessage) -> Result<i64, PgError> {
    i64::try_from(station.voters()).map_err(|_| PgError::OutOfRange(station.id()))
}

/// La conexión que registra las mesas. Es `None` cuando se descartó.
pub struct PgStore {
    url: String,
    client: Option<Client>,
}

impl PgStore {
    /// Conecta, crea las tablas si faltan y fija los límites de la sesión. Falla si están las de
    /// una versión anterior.
    pub async fn connect(url: &str) -> Result<Self, PgError> {
        let client = connect(url).await?;
        if client.query_one(OLD_SCHEMA, &[]).await?.try_get(0)? {
            return Err(PgError::OldSchema);
        }
        client.batch_execute(SCHEMA).await?;
        client.batch_execute(LIMITS).await?;
        Ok(Self {
            url: url.to_owned(),
            client: Some(client),
        })
    }

    /// La conexión en uso o, si se perdió, una nueva. Quien la toma la devuelve; si no llega a
    /// hacerlo porque venció el plazo, la siguiente operación abre otra.
    async fn take_client(&mut self) -> Result<Client, PgError> {
        match self.client.take().filter(|client| !client.is_closed()) {
            Some(client) => Ok(client),
            None => open_writer(&self.url).await,
        }
    }

    async fn insert(&mut self, station: &StationMessage) -> Result<Recorded, PgError> {
        let mut client = self.take_client().await?;
        let result = insert_station(&mut client, station).await;
        self.client = Some(client);
        result
    }

    async fn insert_rejected(
        &mut self,
        station: &StationMessage,
        reason: &str,
    ) -> Result<(), PgError> {
        let client = self.take_client().await?;
        let result = reject_station(&client, station, reason).await;
        self.client = Some(client);
        result
    }

    async fn truncate(&mut self) -> Result<u64, PgError> {
        let mut client = self.take_client().await?;
        let result = truncate_tables(&mut client).await;
        self.client = Some(client);
        result
    }
}

/// Registra una mesa y la suma a su provincia, en una transacción.
async fn insert_station(
    client: &mut Client,
    station: &StationMessage,
) -> Result<Recorded, PgError> {
    let voters = voters(station)?;
    let transaction = client.transaction().await?;
    let inserted = transaction
        .execute(
            INSERT_STATION,
            &[
                &station.province,
                &station.municipality,
                &station.district,
                &station.section,
                &station.table,
                &i64::from(station.census),
                &voters,
            ],
        )
        .await?;
    if inserted == 0 {
        transaction.commit().await?;
        return Ok(Recorded::Duplicate);
    }
    transaction
        .execute(
            UPSERT_SNAPSHOT,
            &[
                &station.province,
                &i64::from(station.census),
                &voters,
                &i64::from(station.blank),
                &i64::from(station.invalid),
            ],
        )
        .await?;
    let candidacies: Vec<i64> = station
        .votes
        .iter()
        .map(|v| i64::from(v.candidacy))
        .collect();
    let acronyms: Vec<&str> = station.votes.iter().map(|v| v.acronym.as_str()).collect();
    let votes: Vec<i64> = station.votes.iter().map(|v| i64::from(v.votes)).collect();
    transaction
        .execute(INSERT_CANDIDACIES, &[&candidacies, &acronyms])
        .await?;
    transaction
        .execute(UPSERT_VOTES, &[&station.province, &candidacies, &votes])
        .await?;
    transaction.commit().await?;
    Ok(Recorded::New)
}

/// Anota una mesa rechazada, si no estaba ya.
async fn reject_station(
    client: &Client,
    station: &StationMessage,
    reason: &str,
) -> Result<(), PgError> {
    let voters = voters(station)?;
    client
        .execute(
            INSERT_REJECTED,
            &[
                &station.province,
                &station.municipality,
                &station.district,
                &station.section,
                &station.table,
                &i64::from(station.census),
                &voters,
                &reason,
            ],
        )
        .await?;
    Ok(())
}

impl StationStore for PgStore {
    type Error = PgError;

    async fn record(
        &mut self,
        station: &StationMessage,
    ) -> Result<Recorded, StorageError<PgError>> {
        within(DEADLINE, self.insert(station))
            .await
            .map_err(storage_error)
    }

    async fn reject(
        &mut self,
        station: &StationMessage,
        reason: &str,
    ) -> Result<(), StorageError<PgError>> {
        within(DEADLINE, self.insert_rejected(station, reason))
            .await
            .map_err(storage_error)
    }
}

/// Vacía las cuatro tablas en una transacción y devuelve cuántas mesas había.
async fn truncate_tables(client: &mut Client) -> Result<u64, PgError> {
    let transaction = client.transaction().await?;
    let stations: i64 = transaction
        .query_one("SELECT count(*) FROM mesa", &[])
        .await?
        .try_get(0)?;
    transaction
        .batch_execute("TRUNCATE mesa, provincia_snapshot, votos_provincia, candidatura")
        .await?;
    transaction.commit().await?;
    u64::try_from(stations).map_err(|_| PgError::OutOfRange("mesa".to_owned()))
}

impl Wipe for PgStore {
    type Error = PgError;

    async fn wipe(&mut self) -> Result<u64, PgError> {
        self.truncate().await
    }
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
    fn only_access_failures_are_unreachable() {
        [
            ("closed connection", true, None, true),
            ("connection failure", false, Some("08006"), true),
            ("too many connections", false, Some("53300"), true),
            ("admin shutdown", false, Some("57P01"), true),
            ("statement timeout", false, Some("57014"), true),
            ("idle in transaction timeout", false, Some("25P03"), true),
            ("transaction timeout", false, Some("25P04"), true),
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
