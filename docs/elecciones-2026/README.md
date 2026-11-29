# Elecciones generales del 29-11-2026

Datos de la jornada del 29 de noviembre de 2026, recogidos mientras ocurre, para preparar la
simulación de 2026 cuando haya resultados definitivos (hoy, `escrutinio-simulador` reproduce 2023).
Las reglas del escrutinio están en
[requisitos-escrutinio.html](../../apps/escrutinio/docs/requisitos-escrutinio.html).

## Qué hay

| Fichero | Contenido |
|---|---|
| [provincias.csv](provincias.csv) | Las 52 circunscripciones: mesas, censo, hora de apertura y la diferencia con 2023 |
| `README.md` | Origen, calendario, cómo se pidieron los datos y qué falta |

### `provincias.csv`

Una fila por circunscripción, en el orden de la web (alfabético, con Ceuta y Melilla en su sitio).

| Columna | Qué es |
|---|---|
| `code`, `name` | Código de provincia del INE y nombre, como los da la web (en mayúsculas) |
| `ccaa_code`, `ccaa` | Comunidad autónoma, con su código |
| `stations` | Mesas electorales (`numMesas`) |
| `census` | Electores CER (`censoINE`): residentes en España, sin el CERA |
| `opened_at_utc` | Cuándo se constituyeron las mesas de la circunscripción, en UTC |
| `stations_2023`, `census_2023` | Lo mismo en 2023, de `libs/escrutinio-contrato` (`districts`) |
| `stations_delta`, `census_delta` | 2026 menos 2023 |

Totales: **61.033 mesas** y **35.953.542 electores** (2023: 60.314 y 35.141.198; **+719** mesas y
**+812.344** electores). Los que más crecen: Madrid (+490 mesas, +188.501 electores), Cádiz (+89) y
Barcelona (+76); bajan Asturias (-85) y León (-46).

Estado a las **10:28 del 29-11-2026** (hora peninsular, la última constitución, en Santa Cruz de
Tenerife): **61.033 de 61.033 mesas constituidas (100 %)**, 0 suspendidas y todo el censo abierto.
Las primeras abrieron a las 07:55 UTC (Almería y Ceuta) y las últimas a las 09:28 UTC.

Comprobado: la suma de las 52 filas da los totales de la web, el censo de cada provincia coincide con
`apps/escrutinio/src/census.rs` (RN-01) y las mesas, con la tabla de «Mesas y urnas de 2026» de los
requisitos. La web da, por tanto, las mismas cifras del INE que ya usa el proyecto.

## Calendario de la jornada

Según la web (hora peninsular; en Canarias, una hora menos):

| Hora | Fase |
|---|---|
| 08:00 | Constitución de mesas, en directo |
| 14:00 | 1.er avance de participación |
| 18:00 | 2.º avance de participación |
| 20:00 | Inicio del escrutinio |
| 21:00 | Resultados provisionales |

## Origen

- <https://resultados.29neleccionesgenerales.com> y <https://resultados.29neleccionesgenerales.com/mesas>
  (constitución de mesas, por comunidad y provincia).
- No he comprobado quién opera la web. El dominio `.com` se registró el 2026-10-08 y la propia web
  enlaza descargas en `resultados.29neleccionesgenerales.es`. Cuando haya resultados definitivos,
  contrastarlos con el Ministerio del Interior, que es la fuente de 2023
  ([descargas](https://infoelectoral.interior.gob.es/es/elecciones-celebradas/area-de-descargas/)).
- `curl` recibe un 403 de CloudFront, así que las páginas se leyeron en el navegador. No se ha
  intentado esquivar ese bloqueo.

### Lo que la página pide

Son las llamadas de la propia página, sin documentar. Se leyeron desde el navegador con las mismas
peticiones que ella hace:

| Petición | Qué devuelve |
|---|---|
| `/backend-difu/web/getConfig` | Configuración: versión, fase y avance actuales, `polling` (30 s, inactivo hoy) y las carpetas de descargas |
| `/backend-difu/nomenclator/getNomenclator` | Los ámbitos (España, comunidades, provincias, municipios), con su identificador. Pesa 15 MB |
| `/backend-difu/nomenclator/getPartidosColorAgrup` | Los partidos de cada elección y convocatoria, con siglas, nombre y color |
| `/backend-difu/scope/data/getScopeData/<ámbito>/1/2/0/1/30` | Los datos de un ámbito y de sus provincias. Para España: `00000000000000000000000b` |
| `/shared-assets/<versión>/maps/1/<ámbito>/30.topojson` | El mapa de las provincias |

`getScopeData` devuelve `scope` (el ámbito: `codigo`, `nivel` 1 España, 20 comunidad y 30 provincia,
`numMesas`, `censoINE`, `censoNoche`, `apertura`, `avances`, `escrutinio`, `convocatoria`: `11-26`) y
`mapa` (lo mismo para cada provincia). Elecciones: `2` es el Congreso y `3`, el Senado. Hoy
`escrutinio` es `null` y la fase y el avance son 0 (`scrutinyRecordsAvailable: false`).

## Partidos

El catálogo del Congreso de la convocatoria `11-26` tiene **80** partidos o agrupaciones (la de
2023, 84), y el del Senado, 71. Los identificadores no se conservan de una convocatoria a otra: el
PSOE es el 2 en 2023 y el 1 en 2026, y hay entradas distintas por circunscripción (PSOE de Huelva,
UPN-PP, Junts, ERC, EH Bildu, PNV, BNG, Teruel Existe, SALF o Podemos, entre otros). No he
guardado la lista entera, porque la salida se cortó y no quise transcribirla a medias: se recupera con
`getPartidosColorAgrup`.

## Qué falta

1. **14:00 y 18:00:** guardar el avance de participación por provincia (`avances` de `getScopeData`).
   Sirve para calibrar la curva de participación que hoy simula el proyecto.
2. **Desde las 20:00:** guardar el escrutinio provisional que vaya publicando la web, con sus horas,
   y compararlo con la curva de llegada del simulador.
3. **Resultados definitivos:** la configuración lista carpetas de descarga `pro` y `def` para
   Congreso y Senado en el `.es`. No se ha descargado nada. Cuando existan, comprobar si traen las
   mesas una a una, que es lo que necesita `escrutinio-simulador`; si no, Interior.
4. **Datos de 2023 para comparar:** el avance de participación de 2023 por provincia (14:00 y
   18:00) y las horas reales de llegada del escrutinio, de Interior. No se han buscado todavía.
5. **Decisiones del proyecto:** de dónde saca el servicio las mesas de 2026 (RN-13) y cómo se elige
   entre 2023 y 2026 (RN-10), como dicen los pendientes de los requisitos.
