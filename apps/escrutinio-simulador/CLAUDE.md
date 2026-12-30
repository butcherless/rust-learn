# CLAUDE.md

Este fichero orienta a Claude Code cuando trabaja en el proyecto `escrutinio-simulador` de este repositorio. Los comandos comunes, la CI y las convenciones están en el `CLAUDE.md` raíz (en inglés).

Comando que publica en Kafka las mesas del Congreso de 2023, cada una en su momento. Es la primera de las tres apps del backend del escrutinio (simulador, servicio y la TUI `apps/escrutinio`).
- `README.md` es la guía de uso.
- La fuente de verdad es `apps/escrutinio/docs/requisitos-escrutinio.html`: el formato de los ficheros de Interior, las comprobaciones, el mensaje de Kafka y la curva de llegada. Cada cambio de comportamiento se anota allí primero.

**Idiomas**, como en escrutinio: en español la documentación, el rustdoc, los comentarios y lo que ve el usuario; en inglés los identificadores, los nombres de los tests y los campos del JSON de Kafka.

## Comandos

Desde la raíz del repositorio:

```bash
cargo esc-sim --solo-comprobar                # comprueba los ficheros de apps/escrutinio-simulador/datos
cargo test --manifest-path apps/escrutinio-simulador/Cargo.toml            # unitarios y tests/cli.rs y tests/kafka.rs, que ejecutan el binario
cargo llvm-cov --manifest-path apps/escrutinio-simulador/Cargo.toml        # cobertura; --open para el HTML
docker compose -f compose/escrutinio.yaml up -d   # Kafka local con los dos topics
cargo esc-sim --duracion 1m                       # la carga completa contra ese Kafka, en un minuto
docker compose -f compose/escrutinio.yaml down    # lo para y vacía los topics
```

El README («Kafka» y «Lanzar la carga») tiene la secuencia completa y cómo ver lo publicado. Pruébalo así tras tocar `kafka.rs`, `application.rs` o el mensaje: el clúster simulado de los tests no es un Kafka real.

`tests/data` es un extracto real de los ficheros de Interior: las mesas de Ceuta y Melilla (183), con sus filas de CERA y, en `07`, también el total de España, para probar los filtros.

Los tests nunca conectan con un Kafka real. `tests/kafka.rs` publica el extracto en el clúster simulado de rdkafka (`MockCluster`), que vive en el proceso del test y solo escucha en `localhost`: comprueba las claves y los mensajes, el topic que no existe y las mesas que Kafka rechaza. `tests/common/mod.rs` tiene lo que comparte con `tests/cli.rs`.

## Arquitectura

Hexagonal ligera, con las dependencias hacia dentro: `main → adapters → application → domain`. Cada módulo explica en su `//!` qué hace y qué regla cumple.

- **`domain`**, puro: `station` (las filas, `build` con las comprobaciones que rechazan el fichero entero, y `Summary`), `schedule` (la curva de llegada, el orden y el momento al azar de cada mesa dentro de su hueco, con semilla) y `message` (convierte una mesa en el `StationMessage` del contrato). Los mensajes son de `libs/escrutinio-contrato`, compartido con el servicio. El simulador no valida las mesas, solo informa de cuántas rechazará el servicio (`Summary`): publicar todas es lo que permite al servicio saber cuántas mesas posibles tiene cada provincia.
- **`application`**: `run` publica el plan, cada mesa en su momento; `Publisher` y `Pacer` son los puertos (traits genéricos, sin `dyn`), con fakes en los tests.
- **`adapters`**: `interior` (los ficheros de ancho fijo en Latin-1), `kafka` (el productor), `clock` (duerme hasta cada mesa) y `cli` (clap, los textos y `print_line`, que no falla si se cierra la tubería).
- **`main.rs`**: la raíz de composición; imprime el error con sus causas.

`kafka.rs` y la parte de `main.rs` que publica solo se prueban ejecutando el binario: no les pongas lógica.

## Librerías

- **rdkafka 0.40**, sin las features por defecto (tokio) y con `libz`: el `BaseProducer` síncrono basta. Compila librdkafka desde C (make y un compilador C; sin CMake), unos 15 s la primera vez. Al conectar pide los metadatos del topic con `allow.auto.create.topics=false`, para fallar pronto si Kafka o el topic no están. Su módulo `mocking` (API experimental) solo se usa en los tests.
- **serde_json**: el mensaje. **clap 4.6** y **thiserror**, como en los demás proyectos.
