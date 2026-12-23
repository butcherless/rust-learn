# escrutinio-servicio

Consume las mesas que publica [escrutinio-simulador](../escrutinio-simulador) en Kafka, las guarda en
PostgreSQL y sirve el acumulado de cada circunscripción en `GET /snapshots`, para la TUI y la web. Cada mesa
se cuenta una sola vez, aunque llegue repetida, y lo que no es una mesa válida (más votantes que
censo, una provincia que no existe, una candidatura repetida, un mensaje ilegible) va al dead letter. Es quien calcula: cuántas
mesas se han escrutado de las posibles y si cada provincia, y España, está completa.

El diseño (tablas, transacción, offsets y API) está en los
[requisitos de escrutinio](../escrutinio/docs/requisitos-escrutinio.html), sección «Backend».

## Arrancar

`compose/escrutinio.yaml` levanta Kafka, con sus dos topics, y PostgreSQL 17. Desde la raíz del
repositorio:

```bash
docker compose -f compose/escrutinio.yaml up -d --wait   # Kafka, los topics y PostgreSQL
cargo esc-srv                                            # el servicio, en http://localhost:8080
```

En otra terminal, la carga y la consulta:

```bash
cargo esc-seguir                                         # la TUI: consulta cada 10 s y su luz parpadea en rojo
cargo esc-sim --duracion 5m                              # publica las mesas en 5 minutos
curl -s localhost:8080/snapshots                         # el acumulado por circunscripción, en JSON
```

Y en el navegador, **http://localhost:8080**: la web, con la misma tabla que la TUI. Pide el JSON
cada 10 s (`http://localhost:8080/?cada=5` lo cambia, de 1 a 60 s) y su luz hace el mismo doble
destello rojo en cada consulta.

`Ctrl+C` para el servicio; al volver a arrancarlo, sigue donde lo dejó.

Si la base tiene las tablas de una versión anterior, el servicio y `borrar` terminan con un error:
no hay migraciones. Bórrala con `docker compose -f compose/escrutinio.yaml down`, que también borra
los mensajes de Kafka, y vuelve a arrancar el compose.

Para ver en el navegador los mensajes que consume y su retraso, arranca el compose con el
[visor web de Kafka](../escrutinio-simulador/README.md#visor-web-de-kafka).

## Borrar el escrutinio

Para empezar otro escrutinio desde cero, sin que se acumule con el anterior:

```bash
cargo esc-borrar     # vacía escrutinio.mesas, su dead letter y las tablas de PostgreSQL
```

Hazlo con el simulador parado; el servicio puede seguir arrancado. Muestra lo borrado:
`Escrutinio borrado: 60318 mensajes en Kafka y 60314 mesas en PostgreSQL.` (las mesas incluyen las 4
rechazadas, y los mensajes, además, sus 4 del dead letter). Admite las mismas
opciones de Kafka, topics y PostgreSQL que el servicio (`cargo esc-borrar --topic otro`).

`docker compose -f compose/escrutinio.yaml down` también lo borra todo, pero para Kafka y PostgreSQL.

## API

`GET /snapshots` devuelve siempre las 52 circunscripciones en el orden de la tabla, con su código y
su nombre (con ceros las que aún no tienen mesas), y el total de España, con todo calculado. La
interfaz, con todos los campos y un ejemplo de cada respuesta, está en [`api/openapi.json`](api/openapi.json)
(OpenAPI 3.1), y el servicio en marcha la sirve en `GET /openapi.json`. Un ejemplo:

```json
{"provinces":[{"province":"24","name":"León","stations":718,"possible":718,"rejected":4,
               "complete":true,"census":373582,"electorate":374272,"estimated":261990,
               "voters":271986,"blank":1533,"invalid":2415,"pulse":"complete",
               "votes":[{"candidacy":5,"acronym":"PP","votes":99688}, …]}, …],
 "total":{"stations":60310,"possible":60310,"rejected":4,"complete":true,"voters":24742466,
          "electorate":35141198,"estimated":24598816,"pulse":"complete"}}
```

- `stations` y `possible` se pintan como `N'/N`, por ejemplo `718/718`.
- Mientras llegan las rechazadas, `possible` baja: León empieza en 722 y acaba en 718.
- `electorate` es el censo de 2023, y `estimated`, la participación estimada al 70 % de ese censo.
- `pulse`, el piloto, es `updated` si recibió una mesa en los últimos 15 s. El del total sigue a sus
  circunscripciones.

Si no puede leer los datos, contesta 503 cuando no se puede acceder a PostgreSQL y 500 si el fallo es
otro. Cuando PostgreSQL vuelve, la API se recupera sola. Los errores, también 404 y 405, siguen Problem Details (RFC 9457), en
`application/problem+json`:

```json
{"type":"about:blank","title":"Service Unavailable","status":503,"detail":"no se pueden leer los snapshots"}
```

## Opciones

| Opción | Por defecto | Qué hace |
|---|---|---|
| `--kafka <SERVIDORES>` | `localhost:9092` | Servidores de Kafka |
| `--topic <TOPIC>` | `escrutinio.mesas` | Topic de las mesas |
| `--topic-dlq <TOPIC_DLQ>` | `escrutinio.mesas.dlq` | Dead letter |
| `--grupo <GRUPO>` | `escrutinio-servicio` | Grupo de consumidores; uno nuevo empieza desde el principio |
| `--postgres <URL>` | `postgres://escrutinio:escrutinio@localhost:5432/escrutinio` | PostgreSQL, el del compose |
| `--puerto <PUERTO>` | 8080 | Puerto de la API |

Muestra el avance cada 5.000 mensajes: mesas registradas, repetidas y enviadas al dead letter.

## Códigos de salida

0 al pulsar `Ctrl+C` o al terminar `borrar`, 1 si no puede conectar con PostgreSQL al arrancar o falla Kafka, la API o una
operación de PostgreSQL que repetir no arregla (al arrancarlo de nuevo, recibe otra vez lo que no
llegó a confirmar), y 2 si los argumentos no son válidos.

Si PostgreSQL deja de estar accesible con el servicio en marcha, no termina: reintenta la misma mesa,
con esperas de 1 a 30 s, hasta que vuelve. Si al volver rechaza la contraseña o la base ya no existe,
sí termina, porque reintentar no lo arregla.
