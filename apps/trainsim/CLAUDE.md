# CLAUDE.md

Este fichero orienta a Claude Code cuando trabaja en el proyecto `trainsim` de este repositorio. Los comandos comunes, la CI y las convenciones están en el `CLAUDE.md` raíz (en inglés).

Simulador del puesto de mando de dos líneas, Madrid – Sevilla (convencional, con PZB) y Madrid – Valencia (alta velocidad, con ETCS 2), con una web servida por el propio proceso. La línea se elige con `--line`; la segunda está en la sección «g)» de la especificación (GEO-08 a GEO-10, ETC-01 a ETC-06, TRN-13, IMP-18) y sus datos, sin contrastar con Adif, en `docs/trazado-madrid-valencia.md`. Las altitudes de las estaciones de Madrid – Sevilla (GEO-12), sus coordenadas (GEO-14), sus fuentes y el perfil de pendientes inventado (GEO-13, TRN-14) están en `docs/trazado-madrid-sevilla.md`.
- `README.md` es la guía de uso: opciones, el panel y la API de órdenes.
- La fuente de verdad es `docs/especificacion-ctc.html`. Cada regla tiene un identificador (GEO-, BLQ-, SEN-, PZB-, TRN-, TMP-, COM-, IMP-…) y cada parámetro su fuente. Cada cambio de comportamiento o de valor se anota allí primero; lo que no tiene fuente pública se dice explícitamente como decisión del simulador. La sección «f) Versión 4» tiene los canales de comunicación (COM-) y la implementación (IMP-).

**Idiomas**: en español la documentación, el rustdoc, los comentarios y los textos del registro y del panel; en inglés los conceptos de la interfaz (rutas, órdenes y campos de JSON, opciones del comando), los identificadores y los nombres de los tests, que empiezan por el identificador de la regla que comprueban (`pzb_05_…`, `com_08_…`).

## Comandos

Desde la raíz del repositorio:

```bash
cargo ctc --traffic --factor 10               # arranca la web en http://127.0.0.1:8080
cargo ctc --line madrid-valencia --traffic    # la línea de alta velocidad
cargo test --manifest-path apps/trainsim/Cargo.toml                        # unitarios, actores con el reloj de tokio en pausa y tests/simulation.rs
cargo test --manifest-path apps/trainsim/Cargo.toml --test simulation      # los escenarios y las propiedades de seguridad, unos 10 s
cargo llvm-cov --manifest-path apps/trainsim/Cargo.toml                    # cobertura; --open para el HTML
```

Tras tocar `view/`, `web.rs`, `web/index.html` o `web/map.html`, arranca la web y mírala: los tests comprueban el JSON, no cómo se pinta.

## Arquitectura

Actores con estado propio que solo se comunican por mensajes, y cuyo comportamiento es una función pura (IMP-06). Cada módulo explica en su `//!` qué hace y qué reglas cumple.

- **`domain`**, puro y síncrono, sin tokio. Cada actor es un valor con una transición `handle`/`tick` que recibe el estado y un mensaje y devuelve el estado nuevo y lo que envía:
  - `slope`: la rampa de escenario de un tramo (GEO-11, ETC-07). Vive en el enclavamiento (`Command::SetSlope`, solo con ETCS 2), que la publica en `Trackside` y en `CtcState`; el tren frena y acelera con ella (`TrainType::on_slope`, `acceleration_on`) y calcula sus curvas con la peor que le queda por delante.
  - `profile`: las rampas fijas de la línea (GEO-13, TRN-14), de `Line::profile`; el tren les suma la de escenario. Si cambias `MADRID_SEVILLA_PROFILE`, rehaz la tabla de `docs/trazado-madrid-sevilla.md`.
  - `line` (geometría, cantones con su regla `CantonRule`, grupos de pantalla, señales, apartaderos, y por línea su `Protection`, su velocidad máxima y sus tipos de tren; `LineId` las construye), `rolling_stock` (tipos, composición, tracción y carga), `units`, `train_id`, `log`, `rng` (SplitMix64 propio, para no depender de `rand`), `jitter` (la dispersión de los temporizadores, TMP-10).
  - `interlocking`: contadores de ejes, describidor, aspectos de las señales, bloqueos, Zs 1, expedición e inserción, apartaderos (TRN-10, TRN-11; su señal en el panel, TRN-12). Publica `Trackside` (lo que ve el tren en la vía) y `CtcState` (lo que ve el puesto).
  - `train`: el tren con su maquinista y su `pzb`. Solo sabe lo que ve (señales a 1000 m, la cola de delante a 500 m), lo que le dicen los imanes y lo que recibe por radio. Con ETCS 2 (`Line::protection`) no hay imanes: `Train::authority` da el final de la autorización (la primera señal en Hp 0 por delante, sin límite de visibilidad) y la `pzb` solo guarda el frenado de emergencia (`Pzb::hold`, `etcs_trip`).
  - `itinerary`: el viaje de cada tren, con los cantones visitados y por visitar (TRN-08), las distancias y el tiempo con vía libre de la ETA (TRN-09).
  - `radio`: GSM-R con latencia, acuse con repetición, reintentos y números de secuencia.
  - `post`: el puesto de mando: órdenes del operador, llamadas de los trenes, reintentos de radio, tráfico automático y el registro.
  - `world`: la física compartida (dónde está cada tren de verdad), para la vista del maquinista y la alarma de colisión. El puesto no la usa.
- **`simulation`**: el ejecutor determinista, que avanza todos los actores en pasos de 250 ms sin tokio. Es lo que usan los tests de propiedades (`tests/simulation.rs`).
- **`runtime`**: el ejecutor de tokio, con una tarea por actor y por tren, y `clock` (la hora simulada sobre el reloj de tokio, con factor y pausa). Las clases de mensaje (IMP-04): el control va por `mpsc` sin límite, que nunca espera ni pierde; el estado, por `watch`; la instrumentación, por un `mpsc` acotado con `try_send` y TTL de 1 s. Ningún actor espera a otro (IMP-05). Toda tarea se lanza con `Actors::spawn`, nunca con `tokio::spawn`: así el cierre la detiene y la espera (IMP-15). Lo que se guarde por tren se suelta cuando el tren termina (IMP-16).
- **`view`**: el `Panel`, todo lo que pinta la página, calculado con lo que publican los actores; `view/tables` tiene las tablas de tramos, tipos y cargas, y `view/trips`, los viajes de `GET /trains`.
- **`web`**: axum. `GET /`, `GET /map` (el mapa, IMP-20), `GET /state`, `GET /events` (SSE cada 250 ms de media), `GET /trains`, `GET /trains/{number}` y `POST /orders`. `web/index.html` y `web/map.html` van incluidos en el binario y solo pintan.
- **`console`**: `print_line`, las líneas de `main` sin que una tubería cerrada pare el servidor.
- **`main.rs`**: la raíz de composición (clap, los actores y el servidor).
- **`fixtures`**, solo en los tests unitarios: la hora de arranque y la línea de la especificación, que no se repiten en cada módulo.

Reglas propias:
- La velocidad máxima de un tipo sale siempre de `Line::vmax`, nunca de `effective_vmax` (que es solo la de PZB de Madrid – Sevilla), y los tipos que sirve una línea, de `Line::kinds`: nada recorre `TrainKind::ALL` fuera de los tests.
- Las dos ejecuciones comparten el dominio: un cambio de comportamiento va al dominio, nunca a `simulation` o `runtime`, que solo entregan mensajes. Si una regla necesita un mensaje nuevo, añádelo a los dos ejecutores.
- El puesto nunca lee `World` ni la posición de un tren: solo contadores, describidor y radio (COM-01). Lo que el CTC no sabría va en la capa de simulador de la vista.
- Nada de tiempo real en el dominio: recibe `now` y `dt`. Los periodos están en tiempo simulado.
- Los textos del registro que comprueban varios tests son constantes públicas (`COLLISION`).

## Librerías

- **tokio**: `mpsc`, `watch`, `time` y `signal`; en los tests, `start_paused` y `advance` (feature `test-util`, solo en dev) controlan el reloj, y `metrics().num_alive_tasks()` comprueba que no quedan tareas.
- **tokio-util** (`rt`): `CancellationToken` y `TaskTracker`, para el cierre ordenado.
- **axum 0.8**, sin la feature `ws`: el panel va por Server-Sent Events (`response::sse`) con un `futures_util::stream::unfold`, porque el WebSocket de axum traería tungstenite y ocho crates duplicados. **tower** (`util`) solo para `oneshot` en los tests.
- **jiff 1**: `Timestamp` y `SignedDuration` para la hora simulada; `in_tz("Europe/Madrid")` para la hora del panel.
- **serde** y **serde_json**: el JSON del panel y de las órdenes. Los valores que se eligen de una lista (vía, tipo, aspecto, nivel, orden de radio, pendiente, intervalo y factor) son enumeraciones del dominio que se serializan con su código o su número (`rename_all`, o `into`/`try_from` con un `TryFrom` cuyo error explica el valor), así que serde rechaza lo que no existe y nadie compara cadenas. **clap**, **thiserror** y **anyhow** (solo en `main.rs`), como en los demás proyectos.
