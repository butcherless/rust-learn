//! La conexión que registra las mesas: el esquema, la transacción de cada mesa, las rechazadas y
//! el vaciado de las tablas.

use escrutinio_contrato::StationMessage;
use tokio_postgres::Client;

use super::error::{PgError, storage_error};
use super::{DEADLINE, connect, within};
use crate::application::{Recorded, StationStore, StorageError, Wipe};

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

/// Una conexión para escribir, con sus límites.
async fn open_writer(url: &str) -> Result<Client, PgError> {
    let client = connect(url).await?;
    client.batch_execute(LIMITS).await?;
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
    /// La conexión en uso o, si se perdió, una nueva.
    async fn client(&mut self) -> Result<&mut Client, PgError> {
        let client = match self.client.take().filter(|client| !client.is_closed()) {
            Some(client) => client,
            None => open_writer(&self.url).await?,
        };
        Ok(self.client.insert(client))
    }

    /// El resultado de una operación con plazo, para la aplicación. Si venció, descarta la conexión,
    /// y la siguiente operación abre otra.
    fn settle<T>(&mut self, result: Result<T, PgError>) -> Result<T, StorageError<PgError>> {
        if matches!(result, Err(PgError::Timeout)) {
            self.client = None;
        }
        result.map_err(storage_error)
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
        let result = within(DEADLINE, async {
            insert_station(self.client().await?, station).await
        })
        .await;
        self.settle(result)
    }

    async fn reject(
        &mut self,
        station: &StationMessage,
        reason: &str,
    ) -> Result<(), StorageError<PgError>> {
        let result = within(DEADLINE, async {
            reject_station(self.client().await?, station, reason).await
        })
        .await;
        self.settle(result)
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
        truncate_tables(self.client().await?).await
    }
}
