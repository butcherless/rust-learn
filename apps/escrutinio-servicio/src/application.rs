//! Los casos de uso (requisitos de escrutinio, «Servicio»): *registrar una mesa*, que también
//! anota las rechazadas, y *consultar los snapshots*, ya calculados. PostgreSQL y el dead letter de
//! Kafka son puertos: traits genéricos, sin `dyn`, con fakes en memoria en los tests.

use std::error::Error;
use std::future::Future;
use std::time::Duration;

use escrutinio_contrato::{DeadLetterMessage, Snapshots, StationMessage};
use thiserror::Error;

use crate::domain::snapshot::{ProvinceTotals, snapshots as build_snapshots};
use crate::domain::{Incoming, classify};

/// Si una mesa se ha contado ahora o ya estaba contada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded {
    New,
    Duplicate,
}

/// Por qué falla el almacén, en términos de la aplicación. La causa es el error del adaptador, que
/// decide la variante.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StorageError<E: Error + 'static> {
    /// El almacén no está accesible: puede pasarse.
    #[error("no se puede acceder a los datos")]
    Unavailable(#[source] E),
    /// Cualquier otro fallo: reintentar no lo arregla.
    #[error("falló la operación con los datos")]
    Internal(#[source] E),
}

/// Donde se registran las mesas: una transacción por mesa, que la cuenta una sola vez.
pub trait StationStore {
    type Error: Error + Send + Sync + 'static;

    /// Una mesa válida gana a un rechazo anterior con su misma clave.
    fn record(
        &mut self,
        station: &StationMessage,
    ) -> impl Future<Output = Result<Recorded, StorageError<Self::Error>>> + Send;

    /// Anota una mesa rechazada y su motivo, una sola vez: cuenta para saber cuántas mesas posibles
    /// le quedan a su provincia. No cambia una mesa ya anotada.
    fn reject(
        &mut self,
        station: &StationMessage,
        reason: &str,
    ) -> impl Future<Output = Result<(), StorageError<Self::Error>>> + Send;
}

/// El dead letter.
pub trait DeadLetters {
    type Error: Error + Send + Sync + 'static;

    fn send(
        &mut self,
        key: Option<&str>,
        message: &DeadLetterMessage,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// De donde se leen los snapshots.
pub trait SnapshotSource {
    type Error: Error + Send + Sync + 'static;

    /// Lo acumulado de las provincias que tienen alguna mesa, válida o rechazada.
    fn totals(
        &self,
    ) -> impl Future<Output = Result<Vec<ProvinceTotals>, StorageError<Self::Error>>> + Send;
}

/// Consultar los snapshots: las 52 circunscripciones y el total, con todo calculado, para que quien
/// los pinte no sume ni compare nada.
pub async fn snapshots<S: SnapshotSource>(source: &S) -> Result<Snapshots, StorageError<S::Error>> {
    source.totals().await.map(build_snapshots)
}

/// Qué ha pasado con un mensaje.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Recorded,
    Duplicate,
    DeadLetter,
}

#[derive(Debug, Error)]
pub enum HandleError<S: Error + 'static, D: Error + 'static> {
    #[error("no se pudo registrar la mesa {0}")]
    Store(String, #[source] StorageError<S>),
    #[error("no se pudo enviar al dead letter")]
    DeadLetter(#[source] D),
}

/// Registra un mensaje de `escrutinio.mesas` o lo manda al dead letter.
pub async fn handle<S: StationStore, D: DeadLetters>(
    payload: &[u8],
    store: &mut S,
    dead_letters: &mut D,
) -> Result<Outcome, HandleError<S::Error, D::Error>> {
    match classify(payload) {
        Incoming::Station(station) => match store.record(&station).await {
            Ok(Recorded::New) => Ok(Outcome::Recorded),
            Ok(Recorded::Duplicate) => Ok(Outcome::Duplicate),
            Err(error) => Err(HandleError::Store(station.id(), error)),
        },
        Incoming::DeadLetter { key, message } => {
            if let Some(station) = &message.station {
                store
                    .reject(station, &message.reason)
                    .await
                    .map_err(|error| HandleError::Store(station.id(), error))?;
            }
            dead_letters
                .send(key.as_deref(), &message)
                .await
                .map(|()| Outcome::DeadLetter)
                .map_err(HandleError::DeadLetter)
        }
    }
}

impl<S: Error + 'static, D: Error + 'static> HandleError<S, D> {
    /// Si repetir el mensaje puede salir bien: solo cuando no se accede al almacén.
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Store(_, StorageError::Unavailable(_)) => true,
            Self::Store(_, StorageError::Internal(_)) | Self::DeadLetter(_) => false,
        }
    }
}

/// La espera antes del reintento `attempt`, desde 0: se dobla en cada uno, de 1 a 30 s.
pub fn retry_delay(attempt: u32) -> Duration {
    const MAX_SECS: u64 = 30;
    let secs = 1_u64
        .checked_shl(attempt)
        .map_or(MAX_SECS, |secs| secs.min(MAX_SECS));
    Duration::from_secs(secs)
}

/// Como [`handle`], pero repite el mensaje mientras el fallo sea pasajero. Antes de cada reintento
/// llama a `pause` con el error y la espera. Repetir no cuenta nada dos veces.
pub async fn handle_with_retries<S, D, F>(
    payload: &[u8],
    store: &mut S,
    dead_letters: &mut D,
    mut pause: impl FnMut(&HandleError<S::Error, D::Error>, Duration) -> F,
) -> Result<Outcome, HandleError<S::Error, D::Error>>
where
    S: StationStore,
    D: DeadLetters,
    F: Future<Output = ()>,
{
    let mut attempt: u32 = 0;
    loop {
        match handle(payload, store, dead_letters).await {
            Err(error) if error.is_transient() => {
                pause(&error, retry_delay(attempt)).await;
                attempt = attempt.saturating_add(1);
            }
            result => return result,
        }
    }
}

/// Las cuentas de lo procesado, para el registro de la consola.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub recorded: usize,
    pub duplicates: usize,
    pub dead_letters: usize,
}

impl Tally {
    pub fn with(self, outcome: Outcome) -> Self {
        match outcome {
            Outcome::Recorded => Self {
                recorded: self.recorded + 1,
                ..self
            },
            Outcome::Duplicate => Self {
                duplicates: self.duplicates + 1,
                ..self
            },
            Outcome::DeadLetter => Self {
                dead_letters: self.dead_letters + 1,
                ..self
            },
        }
    }

    pub fn total(&self) -> usize {
        self.recorded + self.duplicates + self.dead_letters
    }
}

/// Algo que se puede vaciar para empezar otro escrutinio: devuelve cuántos elementos borró.
pub trait Wipe {
    type Error: Error + Send + Sync + 'static;

    fn wipe(&mut self) -> impl Future<Output = Result<u64, Self::Error>> + Send;
}

/// Lo borrado al vaciar el escrutinio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wiped {
    pub messages: u64,
    pub stations: u64,
}

#[derive(Debug, Error)]
pub enum WipeError<K: Error + 'static, P: Error + 'static> {
    #[error("no se pudieron borrar los mensajes de Kafka")]
    Kafka(#[source] K),
    #[error("no se pudieron borrar las mesas de PostgreSQL")]
    Postgres(#[source] P),
}

/// Borra el escrutinio: primero los mensajes de Kafka, para que no vuelvan a contarse, y después
/// las mesas y los snapshots de PostgreSQL.
pub async fn wipe<K: Wipe, P: Wipe>(
    kafka: &mut K,
    postgres: &mut P,
) -> Result<Wiped, WipeError<K::Error, P::Error>> {
    let messages = kafka.wipe().await.map_err(WipeError::Kafka)?;
    let stations = postgres.wipe().await.map_err(WipeError::Postgres)?;
    Ok(Wiped { messages, stations })
}

#[cfg(test)]
pub(crate) mod fakes {
    use std::collections::{BTreeMap, BTreeSet, VecDeque};
    use std::fmt;

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Down;

    impl fmt::Display for Down {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.pad("caído")
        }
    }

    impl Error for Down {}

    /// Guarda las mesas registradas y las rechazadas con su motivo. Antes, falla una vez con cada
    /// error de `failures`.
    #[derive(Default)]
    pub struct FakeStore {
        pub ids: BTreeSet<String>,
        pub rejected: BTreeMap<String, String>,
        pub failures: VecDeque<StorageError<Down>>,
    }

    impl StationStore for FakeStore {
        type Error = Down;

        async fn record(
            &mut self,
            station: &StationMessage,
        ) -> Result<Recorded, StorageError<Down>> {
            if let Some(error) = self.failures.pop_front() {
                return Err(error);
            }
            if self.ids.insert(station.id()) {
                self.rejected.remove(&station.id());
                Ok(Recorded::New)
            } else {
                Ok(Recorded::Duplicate)
            }
        }

        async fn reject(
            &mut self,
            station: &StationMessage,
            reason: &str,
        ) -> Result<(), StorageError<Down>> {
            if let Some(error) = self.failures.pop_front() {
                return Err(error);
            }
            self.rejected.insert(station.id(), reason.to_owned());
            Ok(())
        }
    }

    #[derive(Default)]
    pub struct FakeDeadLetters {
        pub sent: Vec<(Option<String>, DeadLetterMessage)>,
        pub down: bool,
    }

    impl DeadLetters for FakeDeadLetters {
        type Error = Down;

        async fn send(
            &mut self,
            key: Option<&str>,
            message: &DeadLetterMessage,
        ) -> Result<(), Down> {
            if self.down {
                return Err(Down);
            }
            self.sent.push((key.map(str::to_owned), message.clone()));
            Ok(())
        }
    }

    /// Devuelve `count` al vaciarse, o falla; `wiped` dice si se llegó a vaciar.
    #[derive(Default)]
    pub struct FakeWipe {
        pub count: u64,
        pub down: bool,
        pub wiped: bool,
    }

    impl Wipe for FakeWipe {
        type Error = Down;

        async fn wipe(&mut self) -> Result<u64, Down> {
            if self.down {
                return Err(Down);
            }
            self.wiped = true;
            Ok(self.count)
        }
    }

    /// Devuelve siempre los mismos totales, o falla.
    pub struct FakeSnapshots(pub Result<Vec<ProvinceTotals>, StorageError<Down>>);

    impl SnapshotSource for FakeSnapshots {
        type Error = Down;

        async fn totals(&self) -> Result<Vec<ProvinceTotals>, StorageError<Down>> {
            self.0.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use escrutinio_contrato::StationMessage;

    use super::fakes::*;
    use super::*;
    use crate::domain::fixtures::{json, station};

    #[tokio::test]
    async fn records_a_station_once_and_ignores_it_after() {
        let (mut store, mut dead) = (FakeStore::default(), FakeDeadLetters::default());
        let payload = json(&station("A"));
        assert_eq!(
            handle(&payload, &mut store, &mut dead).await.ok(),
            Some(Outcome::Recorded)
        );
        assert_eq!(
            handle(&payload, &mut store, &mut dead).await.ok(),
            Some(Outcome::Duplicate)
        );
        assert_eq!(store.ids.len(), 1);
        assert!(dead.sent.is_empty());
    }

    #[tokio::test]
    async fn sends_what_cannot_be_counted_to_the_dead_letter() {
        let (mut store, mut dead) = (FakeStore::default(), FakeDeadLetters::default());
        let invalid = json(&StationMessage {
            census: 10,
            ..station("A")
        });
        for payload in [invalid.as_slice(), b"no es json"] {
            let outcome = handle(payload, &mut store, &mut dead).await;
            assert_eq!(outcome.ok(), Some(Outcome::DeadLetter));
        }
        assert!(store.ids.is_empty());
        assert_eq!(
            dead.sent
                .iter()
                .map(|(key, m)| (key.as_deref(), m.reason.as_str()))
                .collect::<Vec<_>>(),
            [(Some("51"), "voters_over_census"), (None, "malformed")]
        );
    }

    #[tokio::test]
    async fn notes_each_rejected_station_before_sending_it_to_the_dead_letter() {
        let (mut store, mut dead) = (FakeStore::default(), FakeDeadLetters::default());
        let invalid = json(&StationMessage {
            census: 10,
            ..station("A")
        });
        // Dos veces: la anota una vez y la manda las dos, para no perderla si falló el envío.
        for _ in 0..2 {
            handle(&invalid, &mut store, &mut dead).await.ok();
        }
        // Un mensaje ilegible no es de ninguna provincia: no se anota.
        handle(b"x", &mut store, &mut dead).await.ok();
        assert_eq!(
            store.rejected.into_iter().collect::<Vec<_>>(),
            [(
                "51-001-01-001-A".to_owned(),
                "voters_over_census".to_owned()
            )]
        );
        assert_eq!(dead.sent.len(), 3);
    }

    #[tokio::test]
    async fn serves_the_snapshots_calculated_and_fails_with_postgres() {
        use crate::domain::snapshot::fixtures::totals;
        let snapshots = snapshots(&FakeSnapshots(Ok(vec![totals("51", 96, 0)]))).await;
        let ceuta = snapshots
            .as_ref()
            .ok()
            .and_then(|s| s.provinces.iter().find(|p| p.province == "51"));
        assert_eq!(
            ceuta.map(|p| (p.stations, p.possible, p.complete)),
            Some((96, 96, true))
        );
        assert_eq!(snapshots.map(|s| s.provinces.len()).ok(), Some(52));
        // El caso de uso no cambia el error del puerto.
        for error in [
            StorageError::Unavailable(Down),
            StorageError::Internal(Down),
        ] {
            let result = super::snapshots(&FakeSnapshots(Err(error.clone()))).await;
            assert_eq!(result.err(), Some(error));
        }
    }

    #[tokio::test]
    async fn fails_when_postgres_or_the_dead_letter_fail() {
        let mut store = FakeStore {
            failures: [StorageError::Internal(Down)].into(),
            ..FakeStore::default()
        };
        let mut dead = FakeDeadLetters {
            down: true,
            ..FakeDeadLetters::default()
        };
        let stored = handle(&json(&station("A")), &mut store, &mut dead).await;
        assert!(matches!(
            &stored,
            Err(HandleError::Store(id, StorageError::Internal(Down))) if id == "51-001-01-001-A"
        ));
        assert_eq!(
            stored.map_err(|e| e.to_string()).err().as_deref(),
            Some("no se pudo registrar la mesa 51-001-01-001-A")
        );
        let dead_letter = handle(b"x", &mut store, &mut dead).await;
        assert!(matches!(dead_letter, Err(HandleError::DeadLetter(Down))));
    }

    /// Procesa `payload` con un almacén que falla con `failures`, y devuelve el resultado, las
    /// esperas pedidas y los dead letters enviados.
    async fn retried(
        payload: &[u8],
        failures: Vec<StorageError<Down>>,
        dead_letters_down: bool,
    ) -> (Result<Outcome, String>, Vec<u64>, usize) {
        let mut store = FakeStore {
            failures: failures.into(),
            ..FakeStore::default()
        };
        let mut dead = FakeDeadLetters {
            down: dead_letters_down,
            ..FakeDeadLetters::default()
        };
        let mut waits = Vec::new();
        let result = handle_with_retries(payload, &mut store, &mut dead, |_, delay| {
            waits.push(delay.as_secs());
            std::future::ready(())
        })
        .await
        .map_err(|error| error.to_string());
        (result, waits, dead.sent.len())
    }

    #[tokio::test]
    async fn retries_a_station_while_the_store_is_unavailable() {
        let down = || StorageError::Unavailable(Down);
        let station = json(&station("A"));
        let recorded = retried(&station, vec![down(), down(), down()], false).await;
        assert_eq!(recorded, (Ok(Outcome::Recorded), vec![1, 2, 4], 0));

        // Una rechazada tampoco se pierde, y va una sola vez al dead letter.
        let rejected = json(&StationMessage {
            census: 1,
            ..self::station("B")
        });
        let sent = retried(&rejected, vec![down()], false).await;
        assert_eq!(sent, (Ok(Outcome::DeadLetter), vec![1], 1));
    }

    #[tokio::test]
    async fn does_not_retry_other_failures() {
        let store = retried(
            &json(&station("A")),
            vec![StorageError::Internal(Down)],
            false,
        )
        .await;
        assert_eq!(
            store,
            (
                Err("no se pudo registrar la mesa 51-001-01-001-A".to_owned()),
                vec![],
                0
            )
        );
        let dead_letter = retried(b"x", vec![], true).await;
        assert_eq!(
            dead_letter,
            (
                Err("no se pudo enviar al dead letter".to_owned()),
                vec![],
                0
            )
        );
    }

    #[test]
    fn doubles_the_wait_up_to_30_seconds() {
        let waits = [0, 1, 2, 3, 4, 5, 63, 64, u32::MAX].map(|n| retry_delay(n).as_secs());
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30, 30]);
    }

    #[tokio::test]
    async fn wipes_kafka_and_then_postgres() {
        let mut kafka = FakeWipe {
            count: 60_314,
            ..FakeWipe::default()
        };
        let mut postgres = FakeWipe {
            count: 60_310,
            ..FakeWipe::default()
        };
        assert_eq!(
            wipe(&mut kafka, &mut postgres).await.ok(),
            Some(Wiped {
                messages: 60_314,
                stations: 60_310
            })
        );
        assert!(kafka.wiped && postgres.wiped);
    }

    #[tokio::test]
    async fn does_not_touch_postgres_when_kafka_fails() {
        let mut kafka = FakeWipe {
            down: true,
            ..FakeWipe::default()
        };
        let mut postgres = FakeWipe::default();
        let result = wipe(&mut kafka, &mut postgres).await;
        assert!(matches!(result, Err(WipeError::Kafka(Down))), "{result:?}");
        assert!(!postgres.wiped);
        let result = wipe(
            &mut FakeWipe::default(),
            &mut FakeWipe {
                down: true,
                ..FakeWipe::default()
            },
        )
        .await;
        assert_eq!(
            result.map_err(|e| e.to_string()).err().as_deref(),
            Some("no se pudieron borrar las mesas de PostgreSQL")
        );
    }

    #[test]
    fn tallies_the_outcomes() {
        let tally = [
            Outcome::Recorded,
            Outcome::Recorded,
            Outcome::Duplicate,
            Outcome::DeadLetter,
        ]
        .into_iter()
        .fold(Tally::default(), Tally::with);
        assert_eq!(
            tally,
            Tally {
                recorded: 2,
                duplicates: 1,
                dead_letters: 1
            }
        );
        assert_eq!(tally.total(), 4);
    }
}
