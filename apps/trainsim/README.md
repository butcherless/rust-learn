# trainsim

Simulador del puesto de mando (CTC) de dos líneas de doble vía, que se eligen con `--line`: la
convencional **Madrid – Sevilla** de 571,1 km (18 estaciones, 228 cantones por vía, PZB 90 en los
trenes, que van a 160 km/h como mucho) y la de alta velocidad **Madrid – Valencia** de 390,4 km
(12 puntos, 59 cantones por vía de entre 6 y 12 km, ETCS nivel 2 a 300 km/h y solo trenes de
viajeros: AVE, Avlo, iryo, Ouigo, ICE…). Los contadores de ejes y las señales Ks (código alemán) son
los mismos. Cada tren tiene su propio ciclo de vida con su maquinista; el puesto solo sabe lo que
le llega por los contadores de ejes, el describidor de trenes y la radio GSM-R, como en un CTC real.
La línea, los trenes y sus números son ficticios, aunque se basan en datos públicos.

Las reglas, los parámetros y sus fuentes están en la
[especificación](docs/especificacion-ctc.html), que es la fuente de verdad. Su sección «f) Versión 4»
explica cómo se comunican los trenes y el puesto en el simulador.

## Arrancar

Solo hace falta Rust (ver el [README raíz](../../README.md#requirements)): no usa Docker, base de
datos ni red externa. Desde la raíz del repositorio:

```bash
cargo ctc --traffic --factor 10             # compila, arranca y deja el puesto en http://127.0.0.1:8080
```

Abre esa dirección en el navegador. La terminal muestra
`Puesto de mando en http://127.0.0.1:8080 (semilla …); Ctrl+C para salir`, y Ctrl+C lo para. La
primera vez compila unos segundos.

Otras formas de arrancarlo:

```bash
cargo ctc                                   # tiempo real y sin tráfico: la línea vacía
cargo ctc --address 127.0.0.1:8081        # en otro puerto, por ejemplo si escrutinio-servicio usa el 8080
cargo ctc --traffic --seed 7             # el mismo tráfico cada vez que se arranca con la semilla 7
cargo ctc --line madrid-valencia --traffic --factor 10   # la línea de alta velocidad, con ETCS 2
cargo build --release --manifest-path apps/trainsim/Cargo.toml           # el binario optimizado, sin cargo para ejecutarlo:
./apps/trainsim/target/release/trainsim --traffic --factor 10
```

Para ver algo enseguida:

1. Arranca con `--traffic --factor 10`: sale un tren por sentido al momento y otro cada 20 minutos
   simulados (2 minutos reales).
2. Pulsa un grupo de cantones de la fila MPA → ARJ para abrir su detalle y bloquea un cantón por
   delante del tren de vía 1: la señal que lo protege pasa a Hp 0 y el tren se detiene ante ella.
3. Pulsa **Zs 1** en el cantón anterior al bloqueado: el tren rebasa la señal en marcha a la vista y
   la Zs 1 se apaga sola.
4. En la tabla de trenes, **Parar** y **Continuar** envían órdenes por radio: el registro muestra la
   orden y, unos segundos simulados después, el acuse del maquinista.

| Opción | Por omisión | Qué hace |
|---|---|---|
| `--line` | `madrid-sevilla` | La línea: `madrid-sevilla` o `madrid-valencia`. |
| `--address` | `127.0.0.1:8080` | Dónde escucha la web. |
| `--factor` | `1` | Factor de tiempo inicial: 1, 2, 5, 10 o 50. Se cambia luego en la página. |
| `--seed` | la hora de arranque | Semilla del tráfico automático: con la misma, el mismo tráfico. |
| `--traffic` | apagado | Arranca con el tráfico automático (cada 20 min por sentido). |

Ctrl+C o `kill` (SIGTERM) lo cierran: deja de aceptar conexiones, cierra las de las páginas,
detiene los trenes y escribe `Cerrado`. Si una petición se queda a medias, la espera 5 s. Para saber
qué proceso es, `pgrep -fl trainsim`.

Sale con 0 al cerrarse así y con 1 si no puede escuchar en la dirección; con argumentos no válidos,
clap sale con 2.

## El puesto de mando

- **Cabecera**: la hora simulada en UTC y en Madrid, el factor de tiempo y la pausa.
- **Indicadores**: trenes en la línea, cantones ocupados, señales en Hp 0, bloqueos y órdenes de radio
  sin confirmar.
- **Mando**: el tipo de tren, expedir por vía 1 (sentido Sevilla) o vía 2 (sentido Madrid) desde la
  estación de origen (el tren arranca parado y frena hasta detenerse en la estación final), la
  pendiente determinante (cambia la composición de los mercancías), en Madrid – Valencia la
  **rampa** de un tramo (una subida para una vía y una bajada para la otra, de 0 a 30 ‰: un
  escenario para ver cómo aceleran y frenan los trenes, no un dato de la línea; el tramo se dibuja
  con los carriles en ámbar), y el tráfico automático y su intervalo.
- **Cuadro de vías**: un dibujo por tramo, Madrid arriba, con el código y el PK de cada estación a
  los lados y, en Madrid – Sevilla, su altitud. Los **puntos** por
  fuera de cada vía dicen si sus trenes suben (rojo), bajan (verde) o van en llano (gris); al pasar
  por ellos se lee la pendiente. El perfil de Madrid – Sevilla es inventado, pero influye en cómo
  aceleran y frenan los trenes. Tiene cuatro carriles: la vía 2
  (←, sentido Madrid) sobre la vía 1 (→, sentido Sevilla), y por fuera sus apartaderos.
  - Cada **tren** va dentro de su carril, con su velocidad en km/h dentro y detrás su nombre
    (delante si detrás no cabe), con ▲ si está subiendo o ▼ si está bajando. La forma dice la familia y el color, el tipo. Los **viajeros** son
    una flecha de morro afilado con ventanillas (Intercity azul, Alvia violeta, regional turquesa).
    Las **mercancías** son un rectángulo de testero plano, con la locomotora al frente más oscura
    y vagones con el dibujo de su carga: cisternas (marrón), contenedores (azul), carbón (hueso),
    bobinas (lima) y automóviles (malva). El frente marca por dónde va. La flecha está a escala,
    pero nunca es más corta que el número. Al pasar de un dibujo al siguiente, la
    cola se sigue viendo al final del anterior hasta que sale de él. Al pulsarlo se selecciona. Se
    ve atenuado si no llega su posición desde hace más de 3 s.
  - Un cantón **ocupado** lleva una franja roja del ancho de un tren, que no llega a las señales
    (cian si lo ocupa el tren seleccionado). Sigue ocupado, con su señal en Hp 0 y la anterior en
    Ks 2, hasta que la flecha sale del todo de él, algo después de que el enclavamiento lo dé por
    libre. Un cantón **bloqueado** tiene un borde naranja discontinuo.
  - Las **señales** están a la derecha del sentido de la marcha, al final de cada cantón: rojo Hp 0,
    amarillo Ks 2, verde Ks 1; los tres puntos blancos (∴) son un Zs 1 encendido. La grande es la de
    salida del grupo.
  - Hay un **apartadero** después de cada estación en cada vía, una línea azul discontinua al final
    de su cantón, que desemboca en el siguiente. Su triángulo, antes del margen de seguridad, es su
    señal: gris si está libre, rojo con un tren asignado o dentro y ámbar cuando se le autoriza a
    salir.
  - Al pasar por encima de una vía se ven los cantones del grupo con su estado y su señal. Al pulsar
    un grupo se abre su detalle, cantón a cantón, con los botones de bloquear, encender el Zs 1 de su
    señal de salida (autoriza rebasarla en Hp 0) e insertar un tren parado.
- **Trenes**: de cada uno, su hora estimada de llegada a la estación final (ETA, hora de Madrid,
  suponiendo la vía libre), su cantón según el describidor, la composición, el PK, la velocidad, el
  estado de la PZB, lo que hace el maquinista y las órdenes de radio: parar, continuar, orden escrita
  (tras un frenado de emergencia de 2000 Hz) y retirar de la línea. Las dos últimas columnas dicen
  qué tren le persigue, **Anterior** (el más cercano por detrás en su vía), y a qué distancia viene,
  **Distancia**: los metros libres entre la cola del tren de la fila y la cabeza del que le sigue.
  Al pulsar una fila se selecciona el tren.
- **Adelantamientos**: **Apartar**, en la fila del tren que va delante, lo manda al siguiente
  apartadero libre que esté al menos tres cantones por delante. Cada apartadero está al final de su
  cantón: un desvío de 54 m, 888 m útiles, la señal, 200 m de margen por si se rebasa y el desvío de
  salida, ya en el cantón siguiente. La señal anterior al cantón se pone en ámbar (Ks 2), el tren
  sigue por la vía general hasta el desvío, lo toma a 70 km/h como máximo, se detiene ante la señal
  y deja libre la vía general, y el de detrás pasa. Con el tren entero en el apartadero, el cantón
  no figura como ocupado, porque el tren no lo pisa, pero sus señales quedan en rojo mientras entra
  o sale. **Reanudar** se puede pulsar en cualquier momento desde que está
  apartado: sale solo cuando quedan libres su cantón, el siguiente (donde desemboca) y los dos
  anteriores, y no pasa de 70 km/h hasta que deja atrás el desvío de salida. Antes de entrar en el
  apartadero, anula el apartamiento. Si se pulsa antes de que el otro tren esté a dos cantones, sale
  sin esperar a que lo adelante.
- **Registro**: los últimos 150 avisos, el más reciente arriba, con la hora UTC de quien los emite.
- **Tablas**: los tramos, los tipos de tren y la carga de los mercancías con la pendiente actual.

## El mapa

El enlace **Mapa** de la cabecera abre `http://127.0.0.1:8080/map`, una vista aparte de la línea
Madrid – Sevilla entera, a escala y con el norte arriba. Entre estaciones la vía es una recta, no el
trazado real. Madrid – Valencia no tiene mapa.

- Cada **tren** va a la derecha de su sentido de la marcha, con el color de su tipo: una flecha los
  viajeros y un bloque las mercancías. Lleva un anillo rojo si está parado.
- Su **etiqueta** es el nombre; **Velocidad en la etiqueta** le añade los km/h. Las etiquetas se
  apartan para no pisarse; si alguna no cabe, su tren se sigue viendo.
- Al pulsar un tren, en el mapa o en la lista, se ven su sentido, velocidad, PK, próxima estación,
  ETA, estado y composición.

El mapa no envía órdenes: el factor de tiempo y la pausa se cambian en el puesto de mando.

## Qué sabe el puesto

La ETA, el tren anterior, el PK, la velocidad, la PZB y la posición de cada tren en el cuadro los da
el simulador: un CTC
real no los conoce, y el puesto no los usa para decidir.

## API

El puesto de mando usa las tres primeras rutas y el mapa, solo `GET /events`; todas sirven para guiones:

- `GET /events`: el panel en JSON cada 250 ms de media (Server-Sent Events).
- `GET /state`: el panel en JSON una vez.
- `POST /orders`: una orden en JSON. Responde 204 si la acepta, 422 con el motivo si no es una
  orden o si una vía, un tipo, un mensaje, una pendiente, un intervalo o un factor no existen, 400
  si no es JSON y 503 si la simulación ha terminado.
- `GET /trains`: el viaje de cada tren en la línea, en JSON. `GET /trains/{number}`: el de uno, o
  404 si no está.

```bash
curl -X POST localhost:8080/orders -H 'content-type: application/json' \
  -d '{"order":"dispatch","track":1,"kind":"intercity"}'
```

| `order` | Campos |
|---|---|
| `dispatch` | `track` (1 o 2), `kind` |
| `insert` | `track`, `canton` (índice desde 0, del PK 0 hacia Sevilla), `kind` |
| `block` | `track`, `canton`: bloquea o desbloquea |
| `zs1` | `track`, `canton`: el cantón que protege la señal; enciende o apaga su Zs 1 |
| `radio` | `train` (número), `message`: `stop` (parar), `proceed` (continuar), `written_order` (orden escrita) o `withdraw` (retirar) |
| `grade` | `value`: la pendiente, 0, 2.5, 5, 10, 12.5 o 15 ‰; en Madrid – Sevilla, 0 se rechaza en el registro |
| `slope` | `section` (índice del tramo desde 0), `value`: la rampa de escenario en ‰, de −30 a 30 en saltos de 5; positiva sube la vía 1 y baja la 2. Solo en Madrid – Valencia (ETCS 2) |
| `traffic` | `enabled`, `minutes`: 10, 20, 30 o 60 |
| `factor` | `value`: 1, 2, 5, 10 o 50 |
| `pause` | `paused` |
| `take_siding` | `train`: lo aparta en el siguiente apartadero libre |
| `leave_siding` | `train`: anula el apartamiento o lo devuelve a la vía cuando esté libre |

Los tipos son `intercity`, `alvia`, `regional`, `tanks`, `containers`, `coal`, `coils` y `cars`
(portacoches), en Madrid – Sevilla; y en Madrid – Valencia, `regional`, `intercity`, `alvia`, `avant`,
`ave100`, `ave112`, `ave103`, `ave106`, `iryo`, `ouigo`, `ice3` e `ice4`. El puesto anota en el
registro las órdenes que no puede cumplir, como insertar en un cantón ocupado o pedir un tipo que no
circula por la línea.

### Seguir un tren

```bash
curl localhost:8080/trains/101
```

| Campo | Qué es |
|---|---|
| `number`, `label`, `kind`, `track` | El tren. |
| `destination` | Su estación final: `code`, `name` y `pk`. |
| `time`, `age` | La hora simulada (UTC) del dato y su antigüedad en segundos. |
| `status`, `kmh`, `pk` | Qué hace el maquinista, la velocidad y el PK de la cabeza. |
| `travelled_m`, `remaining_m` | Metros recorridos desde que apareció y metros que le faltan. |
| `current` | El cantón de su cabeza: `id` (el de las órdenes) y `name`. |
| `visited`, `pending` | Los cantones visitados y por visitar, en orden de marcha. |
| `eta`, `eta_s` | Hora estimada de llegada (UTC) y segundos simulados que faltan desde `time`. |

La ETA supone la vía libre desde ese instante e incluye la frenada final. No cuenta señales, otros
trenes ni órdenes de parada, así que un tren detenido muestra la que tendría si arrancara ya.
