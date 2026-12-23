# CLAUDE.md

Este fichero orienta a Claude Code cuando trabaja en el proyecto `escrutinio-servicio` de este repositorio. Los comandos comunes, la CI y las convenciones están en el `CLAUDE.md` raíz (en inglés).

Servicio que consume las mesas de Kafka, las guarda en PostgreSQL y sirve los snapshots por provincia en `GET /snapshots` y la web en `GET /`. Es la segunda de las tres apps del backend del escrutinio (simulador, servicio y la TUI `apps/escrutinio`).
- `README.md` es la guía de uso.
- La fuente de verdad es `apps/escrutinio/docs/requisitos-escrutinio.html`, sección «Backend»: tablas, transacción, offsets, dead letter y API. Cada cambio de comportamiento se anota allí primero.
- Los mensajes, la validación, el snapshot y las 52 circunscripciones de 2023 (nombre, mesas y censo, módulo `districts`) son de `libs/escrutinio-contrato`, compartido con el simulador y la TUI.

**Idiomas**, como en escrutinio: en español la documentación, el rustdoc, los comentarios, lo que ve el usuario y las tablas de PostgreSQL (como en los requisitos); en inglés los identificadores, los nombres de los tests y los campos del JSON.

## Comandos

Desde la raíz del repositorio:

```bash
cargo test --manifest-path apps/escrutinio-servicio/Cargo.toml                          # unitarios, con fakes; los de integración se saltan
docker compose -f compose/escrutinio.yaml up -d --wait     # Kafka, topics y PostgreSQL
ESCRUTINIO_INTEGRACION=1 cargo test --manifest-path apps/escrutinio-servicio/Cargo.toml      # también los de integración, contra el compose
ESCRUTINIO_INTEGRACION=1 cargo llvm-cov --manifest-path apps/escrutinio-servicio/Cargo.toml  # la cobertura que mide la CI (98 %); sin la variable, ~75 %
cargo esc-srv                                              # el servicio contra el compose
cargo esc-borrar                                           # vacía los topics y las tablas antes de otra carga
cargo esc-sim --duracion 1m                                # la carga completa en un minuto
curl -s localhost:8080/snapshots                           # el resultado
cargo test --manifest-path apps/escrutinio-servicio/Cargo.toml openapi                  # valida el OpenAPI y comprueba api/openapi.json
ACTUALIZAR_OPENAPI=1 cargo test --manifest-path apps/escrutinio-servicio/Cargo.toml openapi  # lo regenera tras cambiar la interfaz
docker compose -f compose/escrutinio.yaml down             # lo para y borra los datos
```

Los tests de integración (`tests/postgres.rs`, `tests/kafka.rs` y el recorrido completo de `tests/cli.rs`) son la excepción a la regla de no usar la red del `CLAUDE.md` raíz: usan el compose en localhost y solo corren con `ESCRUTINIO_INTEGRACION=1`, que la CI activa en el job de este paquete tras levantar el compose. Cada test crea sus topics, su grupo y su esquema de PostgreSQL (`tests/common`), así que pueden ir en paralelo, y al terminar borra los topics y el esquema (`drop_topics`, `drop_schema`). Los grupos se quedan: cerrar a mano un `StreamConsumer` dentro del runtime cuelga el test en `rd_kafka_destroy`, y Kafka borra los grupos vacíos pasados 7 días. Si un test falla, sus restos llevan el prefijo `it_`. El de `cli.rs` para el servicio con SIGINT, como Ctrl+C, para que la cobertura de `main.rs` se escriba.

Tras tocar `postgres/`, `kafka.rs` o `main.rs`, prueba además la carga completa con los comandos de arriba. Al terminar, el `total` de `/snapshots` debe ser `60310/60310`, completo, con 4 rechazadas, 24.742.466 votantes y 35.140.508 de censo (los totales oficiales sin las 4 mesas de León), las 52 provincias completas, y relanzar el simulador no debe cambiarlo. Si ya tienes un servicio en marcha, pruébalo aparte con topics (`--topic`, `--topic-dlq`), grupo (`--grupo`), puerto y esquema de PostgreSQL propios, para no pisarlo.

Si tocas la reconexión o los reintentos, pasa además `./scripts/outage-test.sh` (unos 3 minutos): hace esa carga parando y congelando PostgreSQL, y comprueba los códigos de la API y los totales. Necesita que los contenedores del compose no existan, y al terminar los borra con sus datos.

## Arquitectura

Hexagonal ligera, con las dependencias hacia dentro: `main → adapters → application → domain`. Cada módulo explica en su `//!` qué hace y qué regla cumple.

- **`domain`**, puro: `classify` decide si un mensaje se registra o va al dead letter (también si su provincia no es una de las 52); `snapshot` calcula lo que sirve la API (`snapshots`, `province_snapshot`, `total`) sobre las circunscripciones del contrato: `possible`, `complete`, `estimated`, los totales y el piloto (`pulse`, RN-12, con `RECENT_SECS`). La TUI y la web no calculan nada de esto (RN-12, RN-13).
- **`application`**: `handle` (registrar una mesa; si es rechazada, anotarla con `reject` y enviarla al dead letter), `snapshots` (consultar: junta los totales de PostgreSQL con las 52 circunscripciones), `wipe` (borrar el escrutinio: Kafka primero, después PostgreSQL), `handle_with_retries` (repetir una mesa mientras el fallo sea pasajero), `Tally`, `StorageError` y los puertos `StationStore`, `DeadLetters`, `SnapshotSource` y `Wipe`. Son traits genéricos con métodos que devuelven `impl Future + Send`, sin `dyn` ni `async-trait`; las implementaciones usan `async fn`. Los fakes están en `application::fakes`.
- **`adapters`**: `postgres` (`writer`: las cuatro tablas y sus restricciones, sin migraciones, la transacción y las rechazadas; `reader`: los totales en una sola sentencia, con `TotalsRow`, que convierte las filas y se prueba sola; `error`: `PgError` y qué es de acceso; `mod`: la conexión y el plazo), `kafka` (el consumidor, el productor del dead letter, el bucle `consume` y `KafkaTopics`, que vacía los topics con `delete_records`), `http` (axum, probado con `tower::ServiceExt::oneshot`: `/snapshots` y `/`, que sirve `web/index.html` con `include_str!`), `problem` (el cuerpo de los errores HTTP), `examples` (los ejemplos del OpenAPI) y `cli`. La web (RN-15) es HTML y JavaScript sin dependencias ni build; el JS no se mide en la cobertura, así que no le pongas lógica: solo pinta el JSON. Para verla sin PostgreSQL, sirve el HTML con un `/snapshots` falso y ábrelo en el navegador.
- **`main.rs`**: la raíz de composición; sin subcomando sirve y con `borrar` vacía el escrutinio. Dos conexiones a PostgreSQL (una escribe, otra lee para la API), el bucle de Kafka y la API en el mismo runtime, con `tokio::select!`.

`postgres/writer.rs`, el bucle de `kafka.rs` y `main.rs` solo se prueban con los tests de integración, igual que las consultas de `reader`: no les pongas lógica que se pueda sacar a una función pura, como `is_unreachable`, `within` o `is_poll_exceeded`, que tienen tests unitarios.

## OpenAPI (code-first)

El código es la fuente de `api/openapi.json`: nunca lo edites a mano. Está versionado para ver en el diff los cambios de la interfaz y para leerla sin compilar. Al cambiar la API:

1. Cambia el código: `#[utoipa::path]` y `ApiDoc` en `adapters/http.rs`, o los tipos de `libs/escrutinio-contrato`, cuyos `///` son las descripciones. Una operación nueva se registra además en `adapters::http::api` con `routes!`, que no admite genéricos explícitos. `GET /` (la web) y `GET /openapi.json` (que sirve el documento) no están en él. Cada respuesta lleva su ejemplo (`example = json!(...)`), hecho en `adapters/examples.rs` con los tipos y las funciones que usa la API, no con JSON escrito a mano; un test falla si alguna no lo tiene.
2. Regenera con `ACTUALIZAR_OPENAPI=1`, también al cambiar la versión del proyecto, que es la del documento. El test lo valida antes de escribirlo.
3. Si no es válido, `roas` da la ruta de cada error: `#/info` se corrige en `ApiDoc`, `#/paths` en `#[utoipa::path]` y `#/components/schemas` en el contrato. No desactives comprobaciones (`Options` de `roas`) para que pase.

La CI ejecuta estos tests en el paso «Validate the OpenAPI document», con el filtro `openapi`: el nombre de un test nuevo sobre el documento debe contenerlo. Se valida contra la especificación, no que las respuestas cumplan los esquemas ni que los códigos sean los correctos; esto lo comprueban dos tests de `adapters::http`, y un caso de respuesta nuevo se añade a los dos:

- `answers_with_the_status_codes_of_the_http_standard`: lo que debe devolver cada petición según RFC 9110.
- `the_openapi_declares_the_status_codes_of_get_snapshots`: lo devuelto frente a lo declarado en `responses(...)`, que se escribe a mano.

## Errores

Cada capa tiene sus tipos y se traducen con `map_err` al cruzarla:

- **Dominio**: rechazar una mesa no es un error sino un valor (`Rejection`, del contrato, en `Incoming::DeadLetter`). El cálculo de los snapshots no falla.
- **Aplicación**: `StorageError` (`Unavailable` o `Internal`, para leer y para registrar), `HandleError` y `WipeError`, genéricos sobre la causa. `handle_with_retries` repite el mensaje mientras `HandleError::is_transient`; el adaptador de Kafka solo le da la espera y el registro.
- **Adaptadores**: `PgError`, `KafkaServiceError` y `ConsumeError`. `postgres::error::storage_error` traduce `PgError` a `StorageError`; qué es `Unavailable` lo decide `is_unreachable`.
- **HTTP** no tiene tipo de error: `http::status` convierte cada variante en su código, sin `_`, y el log lleva la cadena de causas.

Toda respuesta de error sale de `adapters::problem::problem` (Problem Details, RFC 9457), también las de los `fallback` del router. `Problem` es el cuerpo de la respuesta, no otro tipo de error; su `detail` no lleva la causa, que solo va al log. En `#[utoipa::path]` se declara con `body = Problem, content_type = PROBLEM_JSON`.

## Librerías

- **tokio-postgres 0.7**, sin TLS (`NoTls`): PostgreSQL es local. Necesita PostgreSQL 17 o posterior por `transaction_timeout`. No reconecta: perdida la conexión hay que crear otra (`Client::is_closed`). Los límites de sesión se aplican a cada conexión nueva, y toda operación que pueda reconectar va dentro de `within(DEADLINE, …)`.
- **rdkafka 0.40**, con la feature `tokio`: `StreamConsumer` y `FutureProducer`. Con autocommit, pero guardando el offset a mano tras el `COMMIT` (`enable.auto.offset.store=false` y `store_offset_from_message`). Si se tarda más de `max.poll.interval.ms` en pedir un mensaje, `recv` devuelve `PollExceeded`: `consume` lo registra y sigue (`is_poll_exceeded`). Para probarlo sin esperar 5 minutos, baja temporalmente `max.poll.interval.ms` y `session.timeout.ms` a 6000 en `consumer` y para PostgreSQL durante la carga. No uses `commit_message` por mensaje: con 60.000 confirmaciones asíncronas el `StreamConsumer` dejó de despertarse.
- **axum 0.8**: el router y `axum::serve`. **tower 0.5** solo en los tests.
- **utoipa 6** y **utoipa-axum 0.3**: generan el documento OpenAPI 3.1. `escrutinio-contrato` deriva `ToSchema` con su feature `openapi`.
- **roas 0.24**, solo en los tests y con la feature `v3_1`: valida el documento. Su ejecutable (`roas-cli`, `roas openapi validate`) sirve para comprobarlo a mano, pero ni los tests ni la CI lo necesitan.
