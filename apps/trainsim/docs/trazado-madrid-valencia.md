# Estudio del trazado Madrid – Valencia

Estudio previo para una segunda línea de trainsim, equivalente a la tabla `MADRID_SEVILLA` de `src/domain/line.rs`. No cambia código ni la especificación.

## Qué línea es

La línea de alta velocidad Madrid–Levante en su ramal a Valencia: doble vía, 391 km según Wikipedia. Los 28 primeros km son los de la línea de alta velocidad a Sevilla, hasta la bifurcación de Torrejón de Velasco. No es la línea convencional Aranjuez–Cuenca–Utiel–Valencia (línea 310), que es de vía única y tiene clausurado el tramo Tarancón–Utiel (Acuerdo del Consejo de Ministros de 21-02-2023, publicado en el BOE el 23-02-2023, según la Declaración sobre la Red 2027 de Adif; Wikipedia da el cierre de la circulación el 20-07-2022).

Madrid–Sevilla en trainsim sí es la línea convencional (pasa por Linares-Baeza, Córdoba…), pero la de Valencia solo se puede modelar con doble vía por la alta velocidad.

## Estaciones y distancias

PK desde Madrid-Puerta de Atocha, a la medida de `MADRID_SEVILLA` (MPA = 0). Los códigos son propios del simulador.

| # | Código | Punto | Tipo | PK (km) | Tramo (km) | Cantones |
|--:|:--|:--|:--|--:|--:|--:|
| 1 | MPA | Madrid-Puerta de Atocha | estación | 0,0 | | |
| 2 | TDV | Torrejón de Velasco | bifurcación | 20,7 | 20,7 | 8 |
| 3 | VSA | Villarrubia de Santiago | puesto | 77,3 | 56,6 | 23 |
| 4 | TRC | Tarancón | puesto | 111,3 | 34,0 | 14 |
| 5 | HCJ | Horcajada | puesto | 157,5 | 46,2 | 18 |
| 6 | CNC | Cuenca-Fernando Zóbel | estación | 187,8 | 30,3 | 12 |
| 7 | MSL | Monteagudo de las Salinas | puesto | 217,4 | 29,6 | 12 |
| 8 | MDP | Motilla del Palancar | bifurcación | 244,3 | 26,9 | 11 |
| 9 | INI | Iniesta | puesto | 259,7 | 15,4 | 6 |
| 10 | CDT | Caudete de las Fuentes | puesto | 303,2 | 43,5 | 17 |
| 11 | REQ | Requena-Utiel | estación | 320,2 | 17,0 | 7 |
| 12 | VLC | Valencia-Joaquín Sorolla | estación | 390,3 | 70,1 | 28 |

12 puntos, 11 tramos, 156 cantones por vía (regla GEO-02: `max(1, round(d / 2,5 km))`) y 11 apartaderos por vía (GEO-07).

Solo cuatro son estaciones con parada (MPA, CNC, REQ, VLC). Los demás son bifurcaciones y puestos de adelantamiento y banalización, que es lo que de verdad separa los tramos de esta línea.

## Fuente y cómo se ha calculado

Los kilómetros salen del diagrama de la línea de [Wikipedia (en), Madrid–Levante high-speed rail network](https://en.wikipedia.org/wiki/Madrid%E2%80%93Levante_high-speed_rail_network) (plantilla `Madrid-Levante high-speed rail network`). Ahí el origen es Madrid-Chamartín (0,0) y Atocha está en el 7,3, así que cada PK de arriba es el kilómetro del diagrama menos 7,3.

Diagrama (km desde Chamartín): Atocha 7,3 · Torrejón de Velasco 28,0 · Villarrubia de Santiago 84,6 · Tarancón 118,6 · Horcajada 164,8 · Cuenca-Fernando Zóbel 195,1 · Monteagudo de las Salinas 224,7 · Motilla del Palancar 251,6 · Iniesta 267,0 · Caudete de las Fuentes 310,5 · Requena-Utiel 327,5 · Valencia-Joaquín Sorolla 397,6.

## Dudas

- **El origen de los km no está escrito.** Es una deducción: con el origen en Chamartín, Valencia queda a 390,3 km de Atocha, que cuadra con los 391 km oficiales. Si en realidad fuera Atocha, todos los PK subirían 7,3 km.
- **Pozorrubielos de la Mancha** (262,4 en el diagrama) no se ha incluido: está después de Iniesta (267,0) pero con un km menor, así que uno de los dos es erróneo. Iniesta es coherente con el orden y se ha dejado.
- **La velocidad** de la línea no consta en la fuente (la línea es de 350 km/h de proyecto). trainsim limita Madrid–Sevilla a 160 km/h; habría que decidir si esta usa lo mismo o más.
- **No hay una fuente oficial** (Adif) con PK por punto; hay que contrastarlos antes de ponerlos en la especificación.
- **Tramos largos.** Requena–Valencia (70,1 km) y Torrejón–Villarrubia (56,6 km) son largos: con 28 y 23 cantones, el cuadro de mando tendrá filas muy cargadas, aunque el de Madrid–Sevilla ya tiene un tramo de 89,8 km (Valdepeñas–Linares-Baeza).

## Material rodante candidato (solo viajeros)

Datos de las infoboxes de Wikipedia (en) de cada serie y de las hojas de datos de los fabricantes; solo la Euroduplex, la Frecciarossa 1000 y los ICE tienen ficha de fabricante a mano. Pendiente de contrastar con Renfe, Alstom, Talgo y Siemens antes de ir a la especificación. «Vmáx» es la de explotación en España cuando la fuente la da; entre paréntesis, la de diseño.

| Tipo | Servicio | Largo (m) | Masa (t) | Potencia (kW) | Esfuerzo de arranque (kN) | Vmáx (km/h) |
|:--|:--|--:|--:|--:|--:|--:|
| Regional FLIRT 160 (ya está) | regional | 80,7 | 150 (est.) | 2.600 | 200 | 160 |
| Intercity BR 101 (ya está) | Intercity | 309,5 | 604 | 6.400 | 300 | 200 |
| Alvia S-130 (ya está) | Alvia | 184,2 | 312 | 4.800 | 220 | 250 |
| Avant S-114 (Alstom) | Avant | 107,9 | — | — | — | 250 |
| AVE S-100 (Alstom, derivado del TGV) | AVE | 200,15 | 392,6–421,5 | 8.800 | 220 | 300 |
| AVE S-102 / Avlo S-112 (Talgo 350) | AVE / Avlo | 200 | 322 | 8.000 | 200 | 330 (350) |
| AVE S-103 (Siemens Velaro E) | AVE | 200 | 425 (sin contrastar) | 8.800 | 283 (sin contrastar) | 350 |
| AVE S-106 / Avlo (Talgo Avril) | AVE / Avlo | 201,8 | 325 | 8.800 | — | 300 (380) |
| iryo S-109 (Frecciarossa 1000) | iryo | 202 | 500 | 9.800 | 370 | 300 (360–400) |
| Ouigo (Alstom Avelia Euroduplex) | Ouigo | 200,19 | 399 | 9.280 | — | 320 |
| ICE 3 (Velaro D, BR 407) | ICE | 200 | 454 (vacío) | 8.000 | — | 320 |
| ICE 4 de 7 coches (BR 412) | ICE | 200 | 470 (sin contrastar) | 4.950 | — | 230 |
| ICE 4 de 12 coches | ICE | 346 | 820 (sin contrastar) | 9.900 | — | 250 |

Huecos: largo de la S-103 y de la S-104/114, esfuerzo de arranque de varias series, y las deceleraciones y la resistencia al avance de todas.

Los ICE no circulan en España (15 kV 16,7 Hz, sin ASFA ni ETCS español): serían trenes ficticios, a anotar como decisión del simulador.

## Contraste con fuentes oficiales (13-12-2026)

Lo que sí consta en una fuente oficial, y lo que no.

| Dato | Fuente oficial | Cambio respecto a la tabla de arriba |
|:--|:--|:--|
| Velaro D (ICE 3, BR 407): 200 m, 8 coches, 320 km/h, 8.000 kW, **454 t en vacío**, 32 ejes | [Siemens, Fact Sheet Velaro D](https://assets.new.siemens.com/siemens/assets/api/uuid:f87cebe5-71ab-4224-985d-baa30a934ff0/factsheet-velaro-d-de.pdf) y [Siemens, Velaro D (BR 407)](https://assets.new.siemens.com/siemens/assets/api/uuid:c993a507-4e7c-406f-b644-9a9641b8a639/factsheet-high-speed-trainset-velaro-e.pdf) (el nombre del fichero dice «velaro-e» pero es la ficha del Velaro D) | La masa de 409–435 t de Wikipedia era de los BR 403/406: la del 407 es 454 t. Largo 200 m, no 200,72. |
| ICE 4: 7 coches, **230 km/h**, 200 m, 4,95 MW, 28 ejes; 12 coches, 250 km/h, 346 m, 9,9 MW, 48 ejes. Sin masas | [Siemens, hoja de datos del ICE 4](https://assets.new.siemens.com/siemens/assets/api/uuid:7fcccac1-32f9-4fb2-9763-a4584bed5cc8/data-sheet-ice4-e.pdf) | El de 7 coches es de 230, no 250; los 265 km/h de Wikipedia no constan. Las masas (470 y 820 t) siguen sin fuente oficial. |
| S-103 (Velaro E): 200 m, 8 coches, **350 km/h**, **8.800 kW** | [Siemens, Velaro E](https://www.mobility.siemens.com/global/en/portfolio/references/velaro-e.html) y el [folleto Velaro](https://assets.new.siemens.com/siemens/assets/api/uuid:f8bb84ab18e118497745eb3d7221e0ce7c2d1b9b/siemens-mobility-velaro-brochure-en.pdf) | La página dice 8.000 kW en el texto y 8.800 en la tabla; el folleto da 8.800. La masa (425 t) y el esfuerzo (283 kN) no constan. |
| S-112: 330 km/h, 365 plazas, 12 coches. S-114: 107,9 m, 250 km/h, 238 plazas. S-121: 280 plazas. S-130: 11 coches Talgo 7 y 2 cabezas, 250 km/h en alta velocidad, 299 plazas | [Nota de prensa del Ministerio de Fomento (Adif)](https://www.lamoncloa.gob.es/serviciosdeprensa/notasprensa/Documents/290915%20Nuevos%20trenes%20de%20alta%20velocidad.pdf) | El largo del S-121 que daba la tabla (106,2 m) no consta; consta el del S-114. Sin masas ni potencias. |
| Frecciarossa 1000 (iryo S-109): 202 m, 8 coches, 9.800 kW, 360 km/h comerciales, 400 km/h de diseño, **«certificado para 300 km/h»**, arranque de 0,7 m/s², 455 plazas | [Hitachi Rail](https://www.hitachirail.com/products-and-solutions/rolling-stock/high-speed-trains/etr1000-frecciarossa/), [Trenitalia](https://www.trenitalia.com/en/connections/frecciarossa-1000.html) y [FS Italiane](https://www.fsitaliane.it/en/innovation/transport-technology/frecciarossa-1000.html) | La masa (500 t) y el esfuerzo (370 kN) no constan; sí la aceleración de arranque, 0,7 m/s², que sirve de control. |
| Euroduplex de Ouigo: adaptado con ERTMS de Alstom para la red española, con Madrid–Valencia entre sus primeros destinos | [Alstom, nota de prensa 7-5-2021](https://www.alstom.com/es/press-releases-news/2021/5/puesta-en-servicio-de-trenes-euroduplex-adaptados-la-red-espanola-por) | Sin cifras técnicas oficiales: largo, masa y potencia siguen siendo de Wikipedia. |

**Sin dato oficial accesible:** la masa de todos los trenes salvo la del Velaro D, el esfuerzo de arranque de todos, las deceleraciones de todos, y todo lo del S-100, el S-102/S-112, el Avril (Talgo, que falla el certificado de su web) y el Euroduplex. Estas cifras se quedan como estimación de fuentes del sector y habrá que anotarlas así en la especificación, como ya se hace con la masa del FLIRT.

**Datos de la línea (PK, velocidad, ETCS):** no contrastados. adif.es rechaza los clientes automáticos (403) y no se ha evitado el bloqueo. Los documentos están en la [Declaración sobre la Red de Adif](https://www.adif.es/sobre-adif/declaracion-red) y en la de [Adif Alta Velocidad](https://www.adifaltavelocidad.es/sobre-adif-av/declaracion-red); con el PDF descargado a mano se pueden leer en local.

### Declaración sobre la Red 2027 de Adif (`20261211_01_DR_ADIF_V1_LIBRO`)

Leída entera (15.387 líneas de texto). **No trae la línea de alta velocidad Madrid–Valencia**: es el libro de Adif (red de ancho ibérico y mixta) y esa línea es de Adif Alta Velocidad, que publica su propio libro. Ninguno de los 11 puntos (Torrejón de Velasco, Villarrubia de Santiago, Tarancón, Horcajada, Cuenca-Fernando Zóbel, Monteagudo de las Salinas, Motilla del Palancar, Iniesta, Caudete de las Fuentes, Requena-Utiel) aparece con PK. Solo da:

- La línea 300 Madrid-Chamartín–Valencia-Estació del Nord es de ancho ibérico y 3 kV CC, y la 310 Aranjuez–Valencia La Font de Sant Lluís, la convencional ya citada.
- Los trenes de hasta 750 m pueden circular en el trayecto Madrid–Valencia y Bif. Teruel–Sagunto (sin decir por cuál de las dos líneas).
- ERTMS: «actualmente en servicio v 2.3.0d», con ETCS y GSM-R. Sirve para anotar la versión de ETCS, pero no es de esta línea.
- Los datos agregados de la red (57,1 km de alta velocidad de ancho estándar puro, 384,4 km con ERTMS) son de la red titularidad de Adif, no de Adif Alta Velocidad.

Falta, por tanto, el libro de **Adif Alta Velocidad** de la misma edición (en el nombre, `ADIF_AV`).
