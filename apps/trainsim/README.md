# trainsim

Simulador del puesto de mando (CTC) de una línea convencional Madrid – Sevilla de 571,1 km y doble
vía: 18 estaciones, 228 cantones por vía con contadores de ejes, señales Ks (código alemán) y PZB 90
en los trenes. Cada tren tiene su propio ciclo de vida con su maquinista; el puesto solo sabe lo que
le llega por los contadores de ejes, el describidor de trenes y la radio GSM-R, como en un CTC real.
La línea, los trenes y sus números son ficticios, aunque se basan en datos públicos.

Las reglas, los parámetros y sus fuentes están en la
[especificación](docs/especificacion-ctc.html), que es la fuente de verdad. Su sección «f) Versión 4»
explica cómo se comunican los trenes y el puesto en el simulador.

## Arrancar

Desde la raíz del workspace:

```bash
cargo ctc                                   # http://127.0.0.1:8080, tiempo real, sin tráfico
cargo ctc --trafico --factor 10             # con tráfico automático y el tiempo ×10
./target/release/trainsim --direccion 0.0.0.0:9000 --semilla 7
```

Abre la dirección que imprime en el navegador. Ctrl+C lo para.

| Opción | Por omisión | Qué hace |
|---|---|---|
| `--direccion` | `127.0.0.1:8080` | Dónde escucha la web. |
| `--factor` | `1` | Factor de tiempo inicial: 1, 2, 5, 10 o 50. Se cambia luego en la página. |
| `--semilla` | la hora de arranque | Semilla del tráfico automático: con la misma, el mismo tráfico. |
| `--trafico` | apagado | Arranca con el tráfico automático (cada 20 min por sentido). |

Sale con 0 al pulsar Ctrl+C y con 1 si no puede escuchar en la dirección; con argumentos no válidos,
clap sale con 2.

## El puesto de mando

- **Cabecera**: la hora simulada en UTC y en Madrid, el factor de tiempo y la pausa.
- **Indicadores**: trenes en la línea, cantones ocupados, señales en Hp 0, bloqueos y órdenes de radio
  sin confirmar.
- **Mando**: el tipo de tren, expedir por vía 1 (sentido Sevilla) o vía 2 (sentido Madrid) desde la
  estación de origen, la pendiente determinante (cambia la composición de los mercancías), el tráfico
  automático y su intervalo, y la capa de simulador.
- **Cuadro de vías**: una fila por tramo y un bloque por grupo de cantones, con las dos vías. Rojo es
  ocupado, rayado es bloqueado, y el punto de color es la señal: rojo Hp 0, amarillo Ks 2, verde Ks 1,
  con un halo blanco si tiene el Zs 1 encendido. Al pulsar un grupo se abre su detalle, cantón a
  cantón, con los botones de bloquear, encender el Zs 1 de su señal de salida (autoriza rebasarla en
  Hp 0) e insertar un tren parado.
- **Trenes**: lo que sabe el CTC (cantón según el describidor, composición) y las órdenes de radio:
  parar, continuar, orden escrita (tras un frenado de emergencia de 2000 Hz) y retirar de la línea.
- **Registro**: los últimos 150 avisos, el más reciente arriba.
- **Tablas**: los tramos, los tipos de tren y la carga de los mercancías con la pendiente actual.

La **capa de simulador** (la casilla del mando) añade lo que un CTC no ve: la posición a escala de
cada tren bajo su fila, su PK, la velocidad, el estado del PZB y lo que hace el maquinista. Un tren
del que no llega instrumentación desde hace más de 3 s se ve atenuado.

## API

La página usa tres rutas, que también sirven para guiones:

- `GET /eventos`: el panel en JSON cada 250 ms (Server-Sent Events).
- `GET /estado`: el panel en JSON una vez.
- `POST /ordenes`: una orden en JSON. Responde 204 si la acepta, 400 con el motivo si un código no
  existe, 422 si el JSON no es una orden y 503 si la simulación ha terminado.

```bash
curl -X POST localhost:8080/ordenes -H 'content-type: application/json' \
  -d '{"orden":"expedir","via":1,"tipo":"intercity"}'
```

| `orden` | Campos |
|---|---|
| `expedir` | `via` (1 o 2), `tipo` |
| `insertar` | `via`, `canton` (índice desde 0, del PK 0 hacia Sevilla), `tipo` |
| `bloqueo` | `via`, `canton`: bloquea o desbloquea |
| `zs1` | `via`, `canton`: el cantón que protege la señal; enciende o apaga su Zs 1 |
| `radio` | `tren` (número), `mensaje`: `parar`, `continuar`, `orden_escrita` o `retirar` |
| `pendiente` | `valor`: 0, 2.5, 5, 10, 12.5 o 15 ‰ |
| `trafico` | `activo`, `minutos`: 10, 20, 30 o 60 |
| `factor` | `valor`: 1, 2, 5, 10 o 50 |
| `pausa` | `activa` |

Los tipos son `intercity`, `alvia`, `regional`, `tanks`, `containers`, `coal` y `coils`. El puesto
anota en el registro las órdenes que no puede cumplir (un cantón ocupado, una pendiente que no
existe).
