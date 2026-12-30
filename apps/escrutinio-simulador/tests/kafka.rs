//! Ejecuta el binario contra el clúster simulado de rdkafka, que vive en el proceso del test y solo
//! escucha en `localhost`: no hace falta ningún Kafka.

mod common;

use std::collections::BTreeMap;
use std::io;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use common::{DATA, run, stderr};
use escrutinio_contrato::{STATIONS_TOPIC, StationMessage};
use rdkafka::config::ClientConfig;
use rdkafka::consumer::{BaseConsumer, Consumer};
use rdkafka::message::Message;
use rdkafka::mocking::MockCluster;
use rdkafka::producer::DefaultProducerContext;
use rdkafka::topic_partition_list::{Offset, TopicPartitionList};
use rdkafka::types::{RDKafkaApiKey, RDKafkaRespErr};

/// Las mesas del extracto.
const STATIONS: usize = 183;

type Cluster = MockCluster<'static, DefaultProducerContext>;

fn cluster() -> Cluster {
    let cluster = MockCluster::new(1).expect("mock cluster");
    cluster
        .create_topic(STATIONS_TOPIC, 1, 1)
        .expect("stations topic");
    cluster
}

fn publish(cluster: &Cluster, extra: &[&str]) -> Output {
    let servers = cluster.bootstrap_servers();
    let args = [
        &["--datos", DATA, "--kafka", &servers, "--duracion", "1s"],
        extra,
    ]
    .concat();
    run(&args)
}

/// Las claves y los mensajes del topic, hasta tener `count` o agotar el plazo.
fn consume(cluster: &Cluster, count: usize) -> Vec<(String, StationMessage)> {
    let consumer: BaseConsumer = ClientConfig::new()
        .set("bootstrap.servers", cluster.bootstrap_servers())
        .set("group.id", "test")
        .create()
        .expect("consumer");
    let mut partitions = TopicPartitionList::new();
    partitions
        .add_partition_offset(STATIONS_TOPIC, 0, Offset::Beginning)
        .expect("partition");
    consumer.assign(&partitions).expect("assign");
    let deadline = Instant::now() + Duration::from_secs(20);
    std::iter::repeat_with(|| consumer.poll(Duration::from_millis(100)))
        .take_while(|_| Instant::now() < deadline)
        .flatten()
        .map(|received| {
            let message = received.expect("message");
            let key = message.key().expect("key");
            let payload = message.payload().expect("payload");
            (
                String::from_utf8_lossy(key).into_owned(),
                serde_json::from_slice(payload).expect("station message"),
            )
        })
        .take(count)
        .collect()
}

#[test]
fn publishes_every_station_with_its_province_as_key() {
    let cluster = cluster();
    let output = publish(&cluster, &[]);
    assert!(output.status.success(), "{}", stderr(&output));

    let stdout = String::from_utf8_lossy(&output.stdout);
    [
        "Publicando en escrutinio.mesas (",
        "durante 0:00:01…",
        "100 % · 183 mesas",
        "Publicadas 183 mesas en ",
    ]
    .iter()
    .for_each(|part| assert!(stdout.contains(part), "missing {part:?}\n{stdout}"));

    let received = consume(&cluster, STATIONS);
    let by_province = received
        .iter()
        .fold(BTreeMap::new(), |mut counts, (key, message)| {
            assert_eq!(key, &message.province);
            *counts.entry(key.as_str()).or_insert(0) += 1;
            counts
        });
    assert_eq!(
        by_province.keys().copied().collect::<Vec<_>>(),
        ["51", "52"]
    );
    assert_eq!(by_province.values().sum::<usize>(), STATIONS);
}

#[test]
fn a_closed_pipe_does_not_stop_the_publication() {
    let cluster = cluster();
    let (reader, writer) = io::pipe().expect("pipe");
    drop(reader);
    let output = Command::new(env!("CARGO_BIN_EXE_escrutinio-simulador"))
        .args(["--datos", DATA, "--kafka", &cluster.bootstrap_servers()])
        .args(["--duracion", "1s"])
        .stdout(writer)
        .output()
        .expect("binary runs");
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(consume(&cluster, STATIONS).len(), STATIONS);
}

#[test]
fn fails_with_1_when_the_topic_does_not_exist() {
    let output = publish(&cluster(), &["--topic", "otro"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stderr(&output), "error: el topic otro no existe en Kafka\n");
}

#[test]
fn fails_with_1_when_kafka_rejects_stations() {
    let cluster = cluster();
    // Cada petición de envío recibe un error que no se reintenta.
    cluster.request_errors(
        RDKafkaApiKey::Produce,
        &[RDKafkaRespErr::RD_KAFKA_RESP_ERR_TOPIC_AUTHORIZATION_FAILED; 1000],
    );
    let output = publish(&cluster, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).starts_with("error: "),
        "{}",
        stderr(&output)
    );
}
