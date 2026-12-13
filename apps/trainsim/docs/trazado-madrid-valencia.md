# Estudio del trazado Madrid – Valencia

Estudio previo para una segunda línea de trainsim, equivalente a la tabla `MADRID_SEVILLA` de `src/domain/line.rs`. No cambia código ni la especificación.

## Qué línea es

La línea de alta velocidad Madrid–Levante en su ramal a Valencia: doble vía, 391 km según Wikipedia. Los 27 primeros km son los de la línea de alta velocidad a Sevilla, hasta la bifurcación de Torrejón de Velasco. No es la línea convencional Aranjuez–Cuenca–Utiel–Valencia (línea 310), que es de vía única y tiene clausurado el tramo Tarancón–Utiel (Acuerdo del Consejo de Ministros de 21-02-2023, publicado en el BOE el 23-02-2023, según la Declaración sobre la Red 2027 de Adif; Wikipedia da el cierre de la circulación el 20-07-2022).

Madrid–Sevilla en trainsim sí es la línea convencional (pasa por Linares-Baeza, Córdoba…), pero la de Valencia solo se puede modelar con doble vía por la alta velocidad.

## Estaciones y distancias

PK desde Madrid-Puerta de Atocha, a la medida de `MADRID_SEVILLA` (MPA = 0). Los códigos son propios del simulador.

| # | Código | Punto | Tipo | PK (km) | Tramo (km) | Cantones |
|--:|:--|:--|:--|--:|--:|--:|
| 1 | MPA | Madrid-Puerta de Atocha | estación | 0,0 | | |
| 2 | TDV | Torrejón de Velasco | bifurcación | 27,4 | 27,4 | 4 |
| 3 | VSA | Villarrubia de Santiago | puesto | 77,3 | 49,9 | 8 |
| 4 | TRC | Tarancón | puesto | 111,3 | 34,0 | 5 |
| 5 | HCJ | Horcajada | puesto | 157,5 | 46,2 | 7 |
| 6 | CNC | Cuenca-Fernando Zóbel | estación | 187,8 | 30,3 | 5 |
| 7 | MSL | Monteagudo de las Salinas | puesto | 217,4 | 29,6 | 4 |
| 8 | MDP | Motilla del Palancar | puesto | 249,1 | 31,7 | 5 |
| 9 | INI | Iniesta | puesto | 259,7 | 10,6 | 1 |
| 10 | CDT | Caudete de las Fuentes | puesto | 303,2 | 43,5 | 7 |
| 11 | REQ | Requena-Utiel | estación | 320,2 | 17,0 | 2 |
| 12 | VLC | Valencia-Joaquín Sorolla | estación | 390,4 | 70,2 | 11 |

12 puntos, 11 tramos, 59 cantones por vía (regla GEO-10: `max(1, ⌊d / 6 km⌋)` cantones iguales, para poder frenar desde 300 km/h) y 11 apartaderos por vía (GEO-07).

Solo cuatro son estaciones con parada (MPA, CNC, REQ, VLC). Los demás son bifurcaciones y puestos de adelantamiento y banalización, que es lo que de verdad separa los tramos de esta línea.

## Fuente y cómo se ha calculado

Los kilómetros salen del diagrama de la línea de [Wikipedia (en), Madrid–Levante high-speed rail network](https://en.wikipedia.org/wiki/Madrid%E2%80%93Levante_high-speed_rail_network) (plantilla `Madrid-Levante high-speed rail network`). Ahí el origen es Madrid-Chamartín (0,0) y Atocha está en el 7,3, así que cada PK de arriba es el kilómetro del diagrama menos 7,3.

Diagrama (km desde Chamartín): Atocha 7,3 · Torrejón de Velasco 28,0 (corregido, ver más abajo) · Villarrubia de Santiago 84,6 · Tarancón 118,6 · Horcajada 164,8 · Cuenca-Fernando Zóbel 195,1 · Monteagudo de las Salinas 224,7 · Motilla del Palancar 251,6 · Iniesta 267,0 · Caudete de las Fuentes 310,5 · Requena-Utiel 327,5 · Valencia-Joaquín Sorolla 397,6.

## Dudas

- **El origen de los km.** La [página en español](https://es.wikipedia.org/wiki/L%C3%ADnea_de_alta_velocidad_Madrid-Levante) lo confirma: sus tablas empiezan en 0,000 en Madrid-Chamartín AV y dan entre paréntesis Valencia-Joaquín Sorolla en 397,550 desde Chamartín y en 390,250 desde Atocha, así que la resta de 7,300 es la de la fuente (antes era una deducción). Valencia queda a 390,3 km, que cuadra con los 391 km de la misma fuente.
- **Torrejón de Velasco, corregido.** La página en inglés lo pone en el 28,0 desde Chamartín (20,7 desde Atocha) y la española en el 34,698 (27,4). Se usa 27,4, de la página española: las dos coinciden en el resto de puntos (Villarrubia, Tarancón, Horcajada, Cuenca, Monteagudo, Iniesta, Caudete, Requena y Valencia, con diferencias de 0,05 km como mucho), así que la del diagrama inglés era la que fallaba. Que desde Chamartín el camino hasta Torrejón no tenga por qué pasar por Atocha es una hipótesis para la diferencia, no un dato.
- **Motilla del Palancar, corregida.** El diagrama inglés la pone en el 251,6 desde Chamartín (244,3 desde Atocha); `fcmaf.es` la da en el 256,400 (249,1) como puesto de cantonamiento, y se usa ese: 4,8 km de diferencia. Esa página coincide con la española en los nueve puestos que comparten, así que el diagrama inglés fallaba también aquí (como en Torrejón). La bifurcación de Albacete está en el 247,025 (239,7) en `fcmaf.es` y en el 248,100 en la página española; Gabaldón (245,710) es una base de mantenimiento.
- **Pozorrubielos de la Mancha** (262,400 en la página española, 262,4 en la inglesa) no se ha incluido: sale en la lista del ramal de Albacete, con su propio origen de PK, y por eso su número no encaja con el orden de Iniesta (267,05) en la línea de Valencia.
- **La velocidad.** La línea es de 350 km/h de proyecto y la actual es de 300 (página española). Hay limitaciones por tramo: 200 km/h entre los PK 34 y 38 desde Chamartín, 285 y 300 en tramos intermedios, 300 entre el 63,147 y el 290,083 y entre el 295,909 y el 389,958, y bajadas de 245 a 30 km/h en la entrada a Valencia. trainsim aplica 300 en todo el trazado (GEO-08); los límites por tramo no están modelados.
- **ETCS.** Según la página española: nivel 1 entre Chamartín y Torrejón de Velasco, y niveles 1 y 2 entre Torrejón y Valencia. trainsim usa nivel 2 en toda la línea (ETC-01), una simplificación.
- **Desnivel.** Ninguna de las dos páginas trae rampas ni altitudes: trainsim no tiene perfil de pendientes. Tiene una rampa de escenario que el operador pone en un tramo (GEO-11, ETC-07), pero no es un dato de la línea; el selector de pendiente determinante solo calcula la carga remolcada de mercancías.
- **No hay una fuente oficial** (Adif) con PK por punto; hay que contrastarlos antes de darlos por buenos.
- **Tramos largos.** Requena–Valencia (70,2 km) y Torrejón–Villarrubia (49,9 km) son largos, pero con cantones de 6 km o más (GEO-10) salen 11 y 8 cantones, y las filas del cuadro no se cargan.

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

### Declaración sobre la Red 2026 de Adif Alta Velocidad (`20260126_01 DR ADIF AV_LIBRO_2026`, edición 26-01-2026)

Leída entera (16.168 líneas de texto, fuente oficial). La línea es la **040, Madrid-Chamartín Clara Campoamor – Valencia-Joaquín Sorolla**, del eje 13 «A.V. Madrid Chamartín – Levante»:

- **Longitud 397,7 km**, ancho estándar de 1.435 mm, electrificación de 25 kV CA y categoría A (anexos de líneas y de tarifas). La longitud confirma el recorrido de Wikipedia: 397,550 km desde Chamartín (página española), que son 390,25 desde Atocha con los 7,3 de diferencia; con la longitud oficial, Valencia queda a 390,4 km de Atocha, que es lo que usa el simulador.
- Es una de las **líneas especializadas** para trenes de viajeros de tipo 300 km/h o más y recorridos de más de 380 km (apartado 2.4.1).
- Hay capacidad de 181 surcos y un tráfico de 89 (49 % de saturación, datos de septiembre de 2025).
- Línea 042, Bif. Albacete – Alacant Terminal: 237,8 km. Línea 024, Yeles – Bif. Los Blancales: 5,7 km.
- **ERTMS:** en servicio la versión 2.3.0d. Entre las actuaciones, «Línea 040: LTVs a PK y ERTMS Nivel 2» (pruebas en 2025, solicitud de puesta en servicio en 2026), lo que apunta a ERTMS 2 en esta línea, aunque el libro no dice por tramos dónde hay nivel 1 y dónde nivel 2.
- Los códigos de los extremos (Chamartín 17000, Valencia-Joaquín Sorolla 03216) son los del libro; los de tres letras de trainsim siguen siendo propios.

**No trae:** los PK de las estaciones, puestos y bifurcaciones intermedios, las velocidades máximas por tramo, las rampas, la longitud máxima de los trenes ni la de los bloques. El propio libro (apartados 2.3.6 a 2.3.8) los remite a los **Mapas**, un documento anexo aparte, y al «Cuadro de Velocidades Máximas e Informaciones Permanentes». Las velocidades solo se resumen así: «300 km/h o superiores» en la red de alta velocidad. Ese anexo de mapas es lo que habría que conseguir.

### fcmaf.es, línea 040 (<https://fcmaf.es/Ferrocarriles/040.htm>)

Página de aficionados, sin contrastar con Adif, pero con datos oficiales de aspecto (códigos de estación de Adif, tipos de puesto, rampas). Es la mejor fuente de PK que tenemos, aunque solo llega hasta el límite entre Cuenca y Valencia (PK 293,907).

- **Origen de los PK: Chamartín.** Sus PK coinciden con los de la página española de Wikipedia en todos los puntos que comparten (Villarrubia 84,587; Santa Cruz de la Zarza 103,839; Tarancón 118,590; Campos del Paraíso 143,932; Horcajada 164,760; Cuenca 195,100; Monteagudo 224,670; Iniesta 267,050; Minglanilla 289,545), así que las dos fuentes se apoyan y la resta de 7,3 hasta Atocha es la misma para todas.
- **Longitud 397,258 km.** Tres cifras para el final: 397,258 (esta página), 397,550 (Wikipedia en español) y 397,7 (Adif). Desde Atocha, Valencia estaría entre 389,96 y 390,4; el simulador usa 390,4. La diferencia (0,44 km) no cambia ningún reparto de cantones.
- **Bloqueo «BCA-ETCS niveles 1 y 2»** en toda la línea. BCA es el bloqueo de cantonamiento automático: bloques **fijos** con señales, que es justo lo que modela el simulador (ETC-01), con ETCS 2 vigilando el tren.
- **Tipos de puesto**: PAET (adelantamiento y estacionamiento de trenes) en Villarrubia, Tarancón, Horcajada, Monteagudo e Iniesta, más la estación de Cuenca; PB (puesto de bloqueo) en Santa Cruz de la Zarza, Campos del Paraíso y Minglanilla; y PCA (cantonamiento automático) en el resto, incluida Motilla del Palancar y, por Wikipedia, Caudete. **Solo los PAET y las estaciones tienen apartaderos**: los de Motilla y Caudete (GEO-07, un apartadero tras cada punto) no existen en la línea real.
- **Separación de puestos**: entre los 22 puestos de Seseña a Minglanilla hay de 7,7 a 17,0 km, con 11 km de media. Es la separación entre puestos, y los bloques entre ellos pueden ser más cortos; la página no da longitudes de bloque. Los cantones de 6 a 12 km del simulador están en el mismo orden de magnitud.
- **Velocidades** (PK desde Chamartín, mismas para los tipos N, A y B, que son las clases de aceleración sin compensar del libro de Adif): 285 km/h entre 38,2 y 49,2, 300 entre 49,2 y 56,7, 285 entre 56,7 y 63,1 (cerca del túnel de El Regajal, de 2.464 m), 300 entre 63,1 y 174,7, 290 entre 174,7 y 176,8, 300 entre 176,8 y 290,1, 270 entre 290,1 y 293,7 y 245 entre 293,7 y 295,9. Coincide con la página española de Wikipedia en 63,1 y en 290,1. Confirma los 300 km/h de la línea para los tres tipos; los límites por tramo no están modelados.
- **Rampas características**: 25 ‰ entre Bif. Torrejón y Valencia y entre Requena-Utiel y Cuenca, y 30 ‰ entre Cuenca y Bif. Torrejón. La página no dice qué columna es cada sentido. Son rampas máximas, no un perfil; no hay altitudes. A 25 ‰ un tren de 425 t necesita unos 104 kN solo para vencer la pendiente, casi toda la tracción que tiene a 300 km/h (8.800 kW son 105 kN), así que en esos tramos el tren real no mantiene los 300 km/h. El simulador no tiene perfil de pendientes, pero se puede poner una rampa de escenario en un tramo para ver el efecto (GEO-11, ETC-07).
- **Pendiente de Gabaldón y Villarrubia**: ambos son bases de mantenimiento (PK 245,710 y 84,862); Gabaldón no es una bifurcación.
