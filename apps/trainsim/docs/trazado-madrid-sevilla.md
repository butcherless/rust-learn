# Altitudes de las estaciones de Madrid – Sevilla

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
- **Pendientes**: son medias entre estaciones y ocultan las rampas reales, como las de Despeñaperros entre Valdepeñas y Linares-Baeza. El simulador no las usa.
