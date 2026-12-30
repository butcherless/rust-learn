# Altitudes, coordenadas y perfil de pendientes de Madrid – Sevilla

De dónde sale la altitud de cada estación de la tabla `MADRID_SEVILLA` de `src/domain/line.rs` (regla GEO-12). La línea es la convencional, por Alcázar de San Juan y Linares-Baeza, no la de alta velocidad. Consultado el 29-12-2026; **sin contrastar con Adif**.

| Código | Estación | PK (km) | Altitud (m) | Fuente | EU-DEM (m) | SRTM (m) | Pendiente media desde la anterior (‰) |
|:--|:--|--:|--:|:--|--:|--:|--:|
| MPA | Madrid-Puerta de Atocha | 0,0 | 627 | EU-DEM | 627 | 630 | |
| ARJ | Aranjuez | 48,7 | 493,63 | Wikipedia | 494 | 497 | −2,7 |
| VCA | Villacañas | 120,0 | 672,28 | Wikipedia | 664 | 665 | +2,5 |
| ASJ | Alcázar de San Juan | 148,1 | 648,78 | Wikipedia | 652 | 652 | −0,8 |
| MZN | Manzanares | 197,3 | 656,56 | Wikipedia | 658 | 658 | +0,2 |
| VDP | Valdepeñas | 224,9 | 698,45 | Wikipedia | 699 | 700 | +1,5 |
| LBZ | Linares-Baeza | 314,7 | 281,02 | Wikipedia | 287 | 287 | −4,6 |
| ESP | Espeluy | 340,9 | 248,53 | Wikipedia | 250 | 250 | −1,2 |
| AND | Andújar | 362,8 | 199 | Wikipedia | 200 | 200 | −2,3 |
| VDR | Villa del Río | 387,4 | 166,73 | Wikipedia | 166 | 165 | −1,3 |
| MTR | Montoro | 397,6 | 199 | Wikipedia | 201 | 199 | +3,2 |
| COR | Córdoba | 442,0 | 125 | EU-DEM | 125 | 126 | −1,7 |
| PSD | Posadas | 472,5 | 90 | Wikipedia | 91 | 92 | −1,1 |
| PDR | Palma del Río | 492,8 | 63 | Wikipedia | 64 | 60 | −1,3 |
| LDR | Lora del Río | 515,9 | 41 | Wikipedia | 43 | 42 | −1,0 |
| BRN | Brenes | 550,1 | 22 | EU-DEM y SRTM | 21 | 22 | −0,6 |
| LRC | La Rinconada | 559,9 | 14,35 | Wikipedia | 14 | 14 | −0,8 |
| SSJ | Sevilla-Santa Justa | 571,1 | 9 | Wikipedia | 18 | 22 | −0,5 |

## Fuentes

- **Wikipedia**: la ficha en español de cada estación («Estación de …»), por ejemplo [Aranjuez](https://es.wikipedia.org/wiki/Estaci%C3%B3n_de_Aranjuez).
- **Modelos del terreno**: EU-DEM (25 m) y SRTM (30 m), consultados en [OpenTopoData](https://www.opentopodata.org/) con las coordenadas de cada estación en Wikidata o, si faltan, en Wikipedia.

## Dudas

- **Atocha y Córdoba**: sus fichas no dan altitud, así que se usa EU-DEM. Mide la superficie, con los edificios, y no la cota de la vía; la de Atocha es la cifra menos segura.
- **Brenes**: su ficha dice 32,65 m, pero los dos modelos dan unos 22 m, y se usa ese valor.
- **Santa Justa**: los modelos dan 18 y 22 m, pero se mantienen los 9 m de su ficha por el mismo motivo que hace dudosa la de Atocha.
- **Villacañas y Linares-Baeza**: la ficha y los modelos difieren entre 6 y 9 m; se mantiene la ficha.
- **Altitud de la población**: no se usa, porque se mide en otro punto (Madrid 657 m, Córdoba 111 m, Brenes 18 m, según Wikipedia).
- **Pendientes de la tabla**: son medias entre estaciones y ocultan las rampas reales, como las de Despeñaperros entre Valdepeñas y Linares-Baeza.

## Coordenadas

Las de la ficha de cada estación en Wikipedia en español, redondeadas a cinco decimales (GEO-14); consultadas el 30-12-2026 y **sin contrastar con Adif**. Solo sirven para dibujar el mapa (IMP-20).

| Código | Estación | Latitud (°) | Longitud (°) |
|:--|:--|--:|--:|
| MPA | Madrid-Puerta de Atocha | 40,4075 | −3,69167 |
| ARJ | Aranjuez | 40,03488 | −3,61828 |
| VCA | Villacañas | 39,62197 | −3,33033 |
| ASJ | Alcázar de San Juan | 39,39572 | −3,20567 |
| MZN | Manzanares | 39,0058 | −3,37065 |
| VDP | Valdepeñas | 38,7634 | −3,39592 |
| LBZ | Linares-Baeza | 38,06919 | −3,58928 |
| ESP | Espeluy | 38,01014 | −3,83225 |
| AND | Andújar | 38,02819 | −4,06603 |
| VDR | Villa del Río | 37,9814 | −4,28382 |
| MTR | Montoro | 38,00801 | −4,38234 |
| COR | Córdoba | 37,88848 | −4,78958 |
| PSD | Posadas | 37,80394 | −5,10631 |
| PDR | Palma del Río | 37,71808 | −5,29278 |
| LDR | Lora del Río | 37,66114 | −5,53097 |
| BRN | Brenes | 37,5463 | −5,86677 |
| LRC | La Rinconada | 37,48 | −5,94009 |
| SSJ | Sevilla-Santa Justa | 37,39247 | −5,97481 |

Entre cada dos estaciones, los km de vía son entre 1,01 y 1,36 veces la línea recta, así que las coordenadas son coherentes con los PK. El mapa une las estaciones con rectas: no dibuja el trazado real.

## Perfil de pendientes (inventado)

**No es el perfil real**: las altitudes de las estaciones son las de arriba, pero los puntos intermedios se inventaron una vez, con un sorteo y retoques a mano para cumplir el criterio de GEO-13, y quedaron fijos en `MADRID_SEVILLA_PROFILE` (`src/domain/line.rs`). Los trenes aceleran y frenan con él (TRN-14).

Son 51 rampas y la más fuerte es de 7,2 ‰, con un límite de 7,5. La pendiente es la de la vía 1 (hacia Sevilla): positiva si sube; en la vía 2 cambia de signo.

| Tramo | Rampa | Desde PK (km) | Hasta PK (km) | Longitud (km) | Altitud inicial (m) | Altitud final (m) | Pendiente (‰) |
|:--|--:|--:|--:|--:|--:|--:|--:|
| MPA – ARJ | 1 | 0,0 | 10,0 | 10,0 | 627 | 575 | −5,2 |
| MPA – ARJ | 2 | 10,0 | 17,5 | 7,5 | 575 | 556 | −2,5 |
| MPA – ARJ | 3 | 17,5 | 32,5 | 15,0 | 556 | 496 | −4,0 |
| MPA – ARJ | 4 | 32,5 | 48,7 | 16,2 | 496 | 493,63 | −0,1 |
| ARJ – VCA | 1 | 48,7 | 63,7 | 15,0 | 493,63 | 562 | +4,6 |
| ARJ – VCA | 2 | 63,7 | 73,7 | 10,0 | 562 | 560 | −0,2 |
| ARJ – VCA | 3 | 73,7 | 86,2 | 12,5 | 560 | 606 | +3,7 |
| ARJ – VCA | 4 | 86,2 | 98,7 | 12,5 | 606 | 601 | −0,4 |
| ARJ – VCA | 5 | 98,7 | 113,7 | 15,0 | 601 | 673 | +4,8 |
| ARJ – VCA | 6 | 113,7 | 120,0 | 6,3 | 673 | 672,28 | −0,1 |
| VCA – ASJ | 1 | 120,0 | 127,5 | 7,5 | 672,28 | 683 | +1,4 |
| VCA – ASJ | 2 | 127,5 | 137,5 | 10,0 | 683 | 645 | −3,8 |
| VCA – ASJ | 3 | 137,5 | 148,1 | 10,6 | 645 | 648,78 | +0,4 |
| ASJ – MZN | 1 | 148,1 | 160,6 | 12,5 | 648,78 | 619 | −2,4 |
| ASJ – MZN | 2 | 160,6 | 170,6 | 10,0 | 619 | 649 | +3,0 |
| ASJ – MZN | 3 | 170,6 | 188,1 | 17,5 | 649 | 660 | +0,6 |
| ASJ – MZN | 4 | 188,1 | 197,3 | 9,2 | 660 | 656,56 | −0,4 |
| MZN – VDP | 1 | 197,3 | 209,8 | 12,5 | 656,56 | 679 | +1,8 |
| MZN – VDP | 2 | 209,8 | 217,3 | 7,5 | 679 | 709 | +4,0 |
| MZN – VDP | 3 | 217,3 | 224,9 | 7,6 | 709 | 698,45 | −1,4 |
| VDP – LBZ | 1 | 224,9 | 239,9 | 15,0 | 698,45 | 646 | −3,5 |
| VDP – LBZ | 2 | 239,9 | 247,4 | 7,5 | 646 | 605 | −5,5 |
| VDP – LBZ | 3 | 247,4 | 257,4 | 10,0 | 605 | 605 | 0,0 |
| VDP – LBZ | 4 | 257,4 | 267,4 | 10,0 | 605 | 560 | −4,5 |
| VDP – LBZ | 5 | 267,4 | 277,4 | 10,0 | 560 | 488 | −7,2 |
| VDP – LBZ | 6 | 277,4 | 289,9 | 12,5 | 488 | 430 | −4,6 |
| VDP – LBZ | 7 | 289,9 | 302,4 | 12,5 | 430 | 348 | −6,6 |
| VDP – LBZ | 8 | 302,4 | 314,7 | 12,3 | 348 | 281,02 | −5,4 |
| LBZ – ESP | 1 | 314,7 | 324,7 | 10,0 | 281,02 | 255 | −2,6 |
| LBZ – ESP | 2 | 324,7 | 340,9 | 16,2 | 255 | 248,53 | −0,4 |
| ESP – AND | 1 | 340,9 | 348,4 | 7,5 | 248,53 | 216 | −4,3 |
| ESP – AND | 2 | 348,4 | 362,8 | 14,4 | 216 | 199 | −1,2 |
| AND – VDR | 1 | 362,8 | 370,3 | 7,5 | 199 | 183 | −2,1 |
| AND – VDR | 2 | 370,3 | 387,4 | 17,1 | 183 | 166,73 | −1,0 |
| VDR – MTR | 1 | 387,4 | 397,6 | 10,2 | 166,73 | 199 | +3,2 |
| MTR – COR | 1 | 397,6 | 402,6 | 5,0 | 199 | 195 | −0,8 |
| MTR – COR | 2 | 402,6 | 412,6 | 10,0 | 195 | 176 | −1,9 |
| MTR – COR | 3 | 412,6 | 427,6 | 15,0 | 176 | 170 | −0,4 |
| MTR – COR | 4 | 427,6 | 442,0 | 14,4 | 170 | 125 | −3,1 |
| COR – PSD | 1 | 442,0 | 452,0 | 10,0 | 125 | 104 | −2,1 |
| COR – PSD | 2 | 452,0 | 459,5 | 7,5 | 104 | 105 | +0,1 |
| COR – PSD | 3 | 459,5 | 472,5 | 13,0 | 105 | 90 | −1,2 |
| PSD – PDR | 1 | 472,5 | 480,0 | 7,5 | 90 | 69 | −2,8 |
| PSD – PDR | 2 | 480,0 | 492,8 | 12,8 | 69 | 63 | −0,5 |
| PDR – LDR | 1 | 492,8 | 505,3 | 12,5 | 63 | 62 | −0,1 |
| PDR – LDR | 2 | 505,3 | 515,9 | 10,6 | 62 | 41 | −2,0 |
| LDR – BRN | 1 | 515,9 | 525,9 | 10,0 | 41 | 23 | −1,8 |
| LDR – BRN | 2 | 525,9 | 535,9 | 10,0 | 23 | 30 | +0,7 |
| LDR – BRN | 3 | 535,9 | 550,1 | 14,2 | 30 | 22 | −0,6 |
| BRN – LRC | 1 | 550,1 | 559,9 | 9,8 | 22 | 14,35 | −0,8 |
| LRC – SSJ | 1 | 559,9 | 571,1 | 11,2 | 14,35 | 9 | −0,5 |

### Comparación con la línea real

Rampas características por zona y sentido (la que se usa para calcular la carga máxima), y la mayor del perfil en ella. Un test comprueba que ninguna rampa inventada supera la real.

| Zona | PK (km) | Real hacia Sevilla (‰) | Perfil | Real hacia Madrid (‰) | Perfil |
|:--|:--|--:|--:|--:|--:|
| Madrid – Aranjuez | 0,0 – 48,7 | 9 | 0,0 | 11 | 5,2 |
| Aranjuez – Castillejo-Añover | 48,7 – 64,2 | 6 | 4,6 | 5 | 0,2 |
| Castillejo-Añover – Villacañas | 64,2 – 120,0 | 10 | 4,8 | 7 | 0,4 |
| Villacañas – Alcázar de San Juan | 120,0 – 148,1 | 6 | 1,4 | 7 | 3,8 |
| Alcázar de San Juan – Marañón | 148,1 – 163,9 | 6 | 3,0 | 5 | 2,4 |
| Marañón – Herrera de la Mancha | 163,9 – 184,8 | 6 | 3,0 | 0 | 0,0 |
| Herrera de la Mancha – Manzanares | 184,8 – 197,3 | 6 | 0,6 | 5 | 0,4 |
| Manzanares – Santa Cruz de Mudela | 197,3 – 239,0 | 7 | 4,0 | 4 | 3,5 |
| Santa Cruz de Mudela – Peñalajo | 239,0 – 248,5 | 13 | 0,0 | 7 | 5,5 |
| Peñalajo – Almuradiel | 248,5 – 256,0 | 13 | 0,0 | 0 | 0,0 |
| Almuradiel – Venta de Cárdenas | 256,0 – 266,0 | 0 | 0,0 | 15 | 4,5 |
| Venta de Cárdenas – Vadollano | 266,0 – 306,7 | 0 | 0,0 | 16 | 7,2 |
| Vadollano – Linares-Baeza | 306,7 – 314,7 | — | 0,0 | — | 5,4 |
| Linares-Baeza – Espeluy | 314,7 – 340,9 | 5 | 0,0 | 13 | 2,6 |
| Espeluy – Córdoba | 340,9 – 442,0 | 11 | 3,2 | 12 | 4,3 |
| Córdoba – Lora del Río | 442,0 – 515,9 | 8 | 0,1 | 19 | 2,8 |
| Lora del Río – Sevilla | 515,9 – 571,1 | 5 | 0,7 | 4 | 1,8 |

- **Fuentes**: el mapa 2 de la [Declaración sobre la Red 2026 de Adif](https://www.adif.es/documents/20124/51142867/20260227_03_DR_Adif_2026_Mapas.pdf/d75ddbec-1272-ee73-c0f5-be1f732ae8a6) (enero de 2026), que da un valor por tramo largo, y FCMAF, [línea 300](https://fcmaf.es/Ferrocarriles/300.htm) y [línea 400](https://fcmaf.es/Ferrocarriles/400.htm) (página de aficionados), que lo detalla hasta Jaén. Entre Aranjuez y Vadollano coinciden: el mapa da el mayor de los valores de FCMAF en cada tramo (de Manzanares a Santa Cruz no pone ninguno, y ahí solo está FCMAF).
- **Madrid – Aranjuez**: el mapa pone 22 ‰ en los dos sentidos, pero en una zona con varias líneas y sin que quede claro a cuál corresponde. Se usan los de FCMAF, que son menores.
- **Vadollano – Linares-Baeza**: el mapa no pone un valor propio para esos 8 km.
- **Lora del Río – Sevilla**: el valor del mapa está entre Los Rosales y Sevilla; de Lora a Los Rosales no pone otro, y se aplica el mismo.
- **PK aproximados**: el de Castillejo-Añover y el de Marañón son los de sus subestaciones; el de Herrera, el inicio de la variante contigua; el de Vadollano, los 8 km hasta Linares-Baeza del mapa.
- **Rampa máxima real**: 18 ‰, del PK 268,0 al 266,6 hacia Madrid. El perfil es mucho más suave que Despeñaperros.
- **Límite normativo**: no se ha encontrado; los 7,5 ‰ son una decisión del simulador.
