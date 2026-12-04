//! El adaptador de PostgreSQL contra el PostgreSQL del compose (ver `common`).

mod common;

use escrutinio_contrato::{CandidacyTotal, Pulse, StationMessage, VoteMessage};
use escrutinio_servicio::adapters::postgres::{OLD_SCHEMA_MESSAGE, PgSnapshots, PgStore};
use escrutinio_servicio::application::{
    Recorded, SnapshotSource, StationStore, StorageError, Wipe, snapshots,
};
use escrutinio_servicio::domain::snapshot::ProvinceTotals;
use tokio_postgres::error::SqlState;

#[tokio::test]
async fn records_each_station_once_and_adds_it_to_its_province() {
    if !common::enabled("records_each_station_once_and_adds_it_to_its_province") {
        return;
    }
    let url = common::schema("store").await;
    let mut store = PgStore::connect(&url).await.expect("store");
    let snapshots = PgSnapshots::connect(&url).await.expect("snapshots");
    assert_eq!(snapshots.totals().await.expect("empty"), vec![]);

    let b = StationMessage {
        votes: vec![
            VoteMessage {
                candidacy: 2,
                acronym: "BBB".to_owned(),
                votes: 40,
            },
            VoteMessage {
                candidacy: 1,
                acronym: "AAA".to_owned(),
                votes: 10,
            },
        ],
        ..common::station("51", "B")
    };
    let outcomes = [
        store.record(&common::station("51", "A")).await,
        store.record(&common::station("51", "A")).await,
        store.record(&b).await,
        store.record(&common::station("28", "U")).await,
    ]
    .map(|result| result.expect("recorded"));
    assert_eq!(
        outcomes,
        [
            Recorded::New,
            Recorded::Duplicate,
            Recorded::New,
            Recorded::New
        ]
    );

    let total = |candidacy, acronym: &str, votes| CandidacyTotal {
        candidacy,
        acronym: acronym.to_owned(),
        votes,
    };
    let mut totals = snapshots.totals().await.expect("totals");
    // Acaban de llegar: la última mesa de cada provincia es de hace unos segundos.
    assert!(
        totals
            .iter()
            .all(|t| t.seconds_since_last.is_some_and(|seconds| seconds < 5)),
        "{totals:?}"
    );
    totals.iter_mut().for_each(|t| t.seconds_since_last = None);
    assert_eq!(
        totals,
        vec![
            ProvinceTotals {
                province: "28".to_owned(),
                stations: 1,
                rejected: 0,
                census: 100,
                voters: 53,
                blank: 1,
                invalid: 2,
                seconds_since_last: None,
                votes: vec![total(1, "AAA", 30), total(2, "BBB", 20)],
            },
            ProvinceTotals {
                province: "51".to_owned(),
                stations: 2,
                rejected: 0,
                census: 200,
                voters: 106,
                blank: 2,
                invalid: 4,
                seconds_since_last: None,
                votes: vec![total(2, "BBB", 60), total(1, "AAA", 40)],
            },
        ]
    );
    common::drop_schema(&url).await;
}

#[tokio::test]
async fn notes_rejected_stations_once_and_calculates_the_snapshot() {
    if !common::enabled("notes_rejected_stations_once_and_calculates_the_snapshot") {
        return;
    }
    let url = common::schema("rejected").await;
    let mut store = PgStore::connect(&url).await.expect("store");
    let source = PgSnapshots::connect(&url).await.expect("snapshots");
    // Ceuta tiene 96 mesas: una válida, y de las otras 95 rechazamos 2 (una repetida).
    store
        .record(&common::station("51", "A"))
        .await
        .expect("recorded");
    for table in ["B", "C", "C"] {
        store
            .reject(&common::station("51", table), "voters_over_census")
            .await
            .expect("rejected");
    }
    // Una provincia con solo mesas rechazadas también cuenta.
    store
        .reject(&common::station("52", "A"), "voters_over_census")
        .await
        .expect("rejected");

    let totals = source.totals().await.expect("totals");
    assert_eq!(
        totals
            .iter()
            .map(|t| (t.province.as_str(), t.stations, t.rejected))
            .collect::<Vec<_>>(),
        [("51", 1, 2), ("52", 0, 1)]
    );

    let snapshots = snapshots(&source).await.expect("snapshots");
    let province = |code| snapshots.provinces.iter().find(|p| p.province == code);
    assert_eq!(snapshots.provinces.len(), 52);
    assert_eq!(
        province("51").map(|p| (p.stations, p.possible, p.rejected, p.complete)),
        Some((1, 94, 2, false))
    );
    assert_eq!(
        province("52").map(|p| (p.stations, p.possible, p.rejected)),
        Some((0, 86, 1))
    );
    // Ceuta acaba de recibir una mesa; Melilla solo tiene rechazadas.
    assert_eq!(province("51").map(|p| p.pulse), Some(Pulse::Updated));
    assert_eq!(province("52").map(|p| p.pulse), Some(Pulse::NoData));
    assert_eq!(snapshots.total.pulse, Pulse::Updated);
    assert_eq!(province("01").map(|p| p.possible), Some(427));
    assert_eq!((snapshots.total.stations, snapshots.total.rejected), (1, 3));
    common::drop_schema(&url).await;
}

#[tokio::test]
async fn a_valid_station_wins_over_a_rejection_in_any_order() {
    if !common::enabled("a_valid_station_wins_over_a_rejection_in_any_order") {
        return;
    }
    let url = common::schema("both").await;
    let mut store = PgStore::connect(&url).await.expect("store");
    let source = PgSnapshots::connect(&url).await.expect("snapshots");
    // La mesa A llega rechazada y después válida; la B, al revés.
    store
        .reject(&common::station("51", "A"), "voters_over_census")
        .await
        .expect("rejected");
    let outcomes = [
        store.record(&common::station("51", "A")).await,
        store.record(&common::station("51", "B")).await,
    ]
    .map(|result| result.expect("recorded"));
    assert_eq!(outcomes, [Recorded::New, Recorded::New]);
    store
        .reject(&common::station("51", "B"), "voters_over_census")
        .await
        .expect("ignored");
    assert_eq!(
        store
            .record(&common::station("51", "A"))
            .await
            .expect("again"),
        Recorded::Duplicate
    );

    let totals = source.totals().await.expect("totals");
    assert_eq!(
        totals
            .iter()
            .map(|t| (t.stations, t.rejected, t.voters))
            .collect::<Vec<_>>(),
        [(2, 0, 106)]
    );
    common::drop_schema(&url).await;
}

#[tokio::test]
async fn a_candidacy_keeps_its_first_acronym_in_every_province() {
    if !common::enabled("a_candidacy_keeps_its_first_acronym_in_every_province") {
        return;
    }
    let url = common::schema("acronym").await;
    let mut store = PgStore::connect(&url).await.expect("store");
    let source = PgSnapshots::connect(&url).await.expect("snapshots");
    let renamed = StationMessage {
        votes: vec![VoteMessage {
            candidacy: 1,
            acronym: "OTRA".to_owned(),
            votes: 10,
        }],
        ..common::station("28", "A")
    };
    for station in [common::station("51", "A"), renamed] {
        store.record(&station).await.expect("recorded");
    }
    let acronyms: Vec<_> = source
        .totals()
        .await
        .expect("totals")
        .into_iter()
        .map(|t| (t.province, t.votes.first().map(|v| v.acronym.clone())))
        .collect();
    assert_eq!(
        acronyms,
        [
            ("28".to_owned(), Some("AAA".to_owned())),
            ("51".to_owned(), Some("AAA".to_owned())),
        ]
    );
    common::drop_schema(&url).await;
}

#[tokio::test]
async fn the_database_refuses_incoherent_rows() {
    if !common::enabled("the_database_refuses_incoherent_rows") {
        return;
    }
    let url = common::schema("checks").await;
    PgStore::connect(&url).await.expect("store");
    let client = common::client(&url).await;
    client
        .batch_execute(
            "INSERT INTO candidatura VALUES (1, 'AAA');
             INSERT INTO provincia_snapshot VALUES ('28', 1, 10, 1, 0, 0)",
        )
        .await
        .expect("referenced rows");
    for (case, statement, expected) in [
        (
            "censo negativo",
            "INSERT INTO mesa VALUES ('51','1','1','1','A', -1, 0, 'malformed')",
            SqlState::CHECK_VIOLATION,
        ),
        (
            "mesa válida con más votantes que censo",
            "INSERT INTO mesa VALUES ('51','1','1','1','A', 10, 11, NULL)",
            SqlState::CHECK_VIOLATION,
        ),
        (
            "provincia con más votantes que censo",
            "INSERT INTO provincia_snapshot VALUES ('51', 1, 10, 11, 0, 0)",
            SqlState::CHECK_VIOLATION,
        ),
        (
            "votos negativos",
            "INSERT INTO votos_provincia VALUES ('28', 1, -1)",
            SqlState::CHECK_VIOLATION,
        ),
        (
            "votos de una provincia sin acumulado",
            "INSERT INTO votos_provincia VALUES ('51', 1, 1)",
            SqlState::FOREIGN_KEY_VIOLATION,
        ),
        (
            "votos de una candidatura desconocida",
            "INSERT INTO votos_provincia VALUES ('28', 2, 1)",
            SqlState::FOREIGN_KEY_VIOLATION,
        ),
    ] {
        let error = client.execute(statement, &[]).await.err();
        assert_eq!(
            error.as_ref().and_then(|e| e.code()),
            Some(&expected),
            "{case}"
        );
    }
    common::drop_schema(&url).await;
}

#[tokio::test]
async fn refuses_the_tables_of_a_previous_version() {
    if !common::enabled("refuses_the_tables_of_a_previous_version") {
        return;
    }
    for (case, table) in [
        ("dos tablas de mesas", "mesa_escrutada (provincia text)"),
        ("siglas en los votos", "votos_provincia (siglas text)"),
    ] {
        let url = common::schema("old").await;
        common::client(&url)
            .await
            .batch_execute(&format!("CREATE TABLE {table}"))
            .await
            .expect("old table");
        let error = PgStore::connect(&url).await.err().map(|e| e.to_string());
        assert_eq!(error.as_deref(), Some(OLD_SCHEMA_MESSAGE), "{case}");
        common::drop_schema(&url).await;
    }
}

#[test]
fn the_old_schema_error_says_how_to_recreate_the_database() {
    assert_eq!(
        OLD_SCHEMA_MESSAGE,
        "la base tiene las tablas de una versión anterior; \
         bórrala con `docker compose -f compose/escrutinio.yaml down`"
    );
}

#[tokio::test]
async fn fails_to_connect_to_a_closed_port() {
    let error = PgStore::connect("postgres://nadie@127.0.0.1:1/nada")
        .await
        .err()
        .map(|e| e.to_string());
    assert_eq!(error.as_deref(), Some("no se pudo conectar con PostgreSQL"));
}

#[tokio::test]
async fn wipes_the_stations_and_the_snapshots() {
    if !common::enabled("wipes_the_stations_and_the_snapshots") {
        return;
    }
    let url = common::schema("wipe").await;
    let mut store = PgStore::connect(&url).await.expect("store");
    for table in ["A", "B"] {
        store
            .record(&common::station("51", table))
            .await
            .expect("recorded");
    }
    store
        .reject(&common::station("51", "R"), "voters_over_census")
        .await
        .expect("rejected");
    // Cuenta las mesas y las rechazadas.
    assert_eq!(store.wipe().await.expect("wiped"), 3);
    let snapshots = PgSnapshots::connect(&url).await.expect("snapshots");
    assert_eq!(snapshots.totals().await.expect("read"), vec![]);
    assert_eq!(
        store
            .record(&common::station("51", "A"))
            .await
            .expect("again"),
        Recorded::New
    );
    common::drop_schema(&url).await;
}

/// Corta las conexiones con ese `application_name`, espera a que terminen y devuelve cuántas eran.
async fn terminate(url: &str, name: &str) -> usize {
    common::client(url)
        .await
        .query(
            "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity \
             WHERE application_name = $1",
            &[&name],
        )
        .await
        .expect("terminate")
        .len()
}

#[tokio::test]
async fn a_query_that_does_not_fit_the_tables_is_an_internal_error() {
    if !common::enabled("a_query_that_does_not_fit_the_tables_is_an_internal_error") {
        return;
    }
    // Un esquema sin tablas.
    let url = common::schema("errors").await;
    let source = PgSnapshots::connect(&url).await.expect("snapshots");
    let error = source.totals().await.expect_err("no tables");
    assert!(matches!(error, StorageError::Internal(_)), "{error:?}");
    common::drop_schema(&url).await;
}

#[tokio::test]
async fn reads_again_after_losing_the_connection() {
    if !common::enabled("reads_again_after_losing_the_connection") {
        return;
    }
    let url = common::schema("reconnect").await;
    PgStore::connect(&url).await.expect("tables");
    let name = common::unique("reader");
    let source = PgSnapshots::connect(&format!("{url}&application_name={name}"))
        .await
        .expect("snapshots");
    assert_eq!(terminate(&url, &name).await, 1);
    // La primera consulta puede caer todavía en la conexión cortada.
    if let Err(error) = source.totals().await {
        assert!(matches!(error, StorageError::Unavailable(_)), "{error:?}");
    }
    assert_eq!(source.totals().await.expect("reconnected"), vec![]);
    // Hay otra conexión.
    assert_eq!(terminate(&url, &name).await, 1);
    common::drop_schema(&url).await;
}

#[tokio::test]
async fn records_again_after_losing_the_connection() {
    if !common::enabled("records_again_after_losing_the_connection") {
        return;
    }
    let url = common::schema("rewrite").await;
    let name = common::unique("writer");
    let mut store = PgStore::connect(&format!("{url}&application_name={name}"))
        .await
        .expect("store");
    let station = common::station("51", "A");
    assert_eq!(terminate(&url, &name).await, 1);
    // El primer intento puede caer todavía en la conexión cortada; no registra nada.
    let first = match store.record(&station).await {
        Ok(recorded) => recorded,
        Err(error) => {
            assert!(matches!(error, StorageError::Unavailable(_)), "{error:?}");
            store.record(&station).await.expect("reconnected")
        }
    };
    assert_eq!(first, Recorded::New);
    // Repetirla no la cuenta otra vez.
    assert_eq!(
        store.record(&station).await.expect("again"),
        Recorded::Duplicate
    );
    common::drop_schema(&url).await;
}

#[tokio::test]
async fn a_database_that_is_gone_is_not_an_access_failure() {
    if !common::enabled("a_database_that_is_gone_is_not_an_access_failure") {
        return;
    }
    // Una base propia, que se borra con las dos conexiones abiertas.
    let name = common::unique("gone");
    let admin = common::client(common::POSTGRES).await;
    admin
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .expect("create database");
    let (server, _) = common::POSTGRES
        .rsplit_once('/')
        .expect("url with database");
    let url = format!("{server}/{name}");
    let mut store = PgStore::connect(&url).await.expect("store");
    let source = PgSnapshots::connect(&url).await.expect("snapshots");
    admin
        .batch_execute(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .await
        .expect("drop database");

    // La primera operación puede caer en la conexión cortada. La siguiente intenta conectar, y
    // PostgreSQL la rechaza: reintentar no lo arregla.
    let _ = source.totals().await;
    let error = source.totals().await.expect_err("no database");
    assert!(matches!(error, StorageError::Internal(_)), "{error:?}");
    let station = common::station("51", "A");
    let _ = store.record(&station).await;
    let error = store.record(&station).await.expect_err("no database");
    assert!(matches!(error, StorageError::Internal(_)), "{error:?}");
}
