//! La geometría fija de la línea (GEO-01 a GEO-06, SEN-01, SEN-03, COM-02): estaciones, tramos,
//! cantones reales, juntas con contador de ejes, señales y grupos de pantalla.
//!
//! - [`Line::new`] divide cada tramo en cantones (GEO-02) y sus grupos de pantalla (GEO-03).
//! - [`Line::canton_at`] asigna un PK a un cantón según el sentido (GEO-05).
//! - [`Line::signal`] y [`Line::exit_signal`] sitúan las señales (SEN-01, SEN-03).
//! - [`Line::has_siding`] dice qué cantones tienen apartadero (GEO-07).
//! - [`Line::crossed_junctions`] da las juntas que cruza un punto del tren al moverse (COM-02).
//! - [`Line::profile`] da sus rampas (GEO-13) y [`Line::admits_grade`], lo que exigen a la carga
//!   de los mercancías (TRN-14).
//! - [`Place::plane`] proyecta las coordenadas de una estación en el mapa (GEO-14).
//! - [`Line::canton_name`] y [`Line::group_name`] nombran cantones y grupos (GEO-06).

use std::ops::Range;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::profile::Profile;
use super::rolling_stock::{Grade, LINE_VMAX_KMH, MAX_TRAIN_LENGTH, TrainKind, TrainType};
use super::units::{Meters, Mps, mps};

/// La longitud estándar de un cantón (GEO-02).
pub const STANDARD_CANTON: Meters = 2_500.0;

/// La menor pendiente determinante en una línea con perfil (TRN-14).
pub const PROFILE_MIN_GRADE: Grade = Grade::TwoAndHalf;

/// La parte útil de un apartadero: un 20 % más que el tren más largo (GEO-07).
pub const SIDING_LENGTH: Meters = 1.2 * MAX_TRAIN_LENGTH;
/// Lo que mide cada uno de sus dos desvíos, de los que admiten 80 km/h (GEO-07).
pub const SIDING_SWITCH: Meters = 54.0;
/// El margen de deslizamiento tras su señal, para una entrada a más de 60 km/h (GEO-07).
pub const SIDING_OVERLAP: Meters = 200.0;
/// Lo que ocupa dentro de su cantón, desde el principio del desvío de entrada hasta el final.
pub const SIDING_SPAN: Meters = SIDING_SWITCH + SIDING_LENGTH + SIDING_OVERLAP;

/// La parte del tramo que, como mínimo, queda entre una estación y el final del cantón de su
/// apartadero, para que quepa en el cuadro (GEO-07, IMP-17).
pub const SIDING_ROOM: f64 = 0.055;

/// El máximo de grupos de pantalla por tramo (GEO-03).
pub const MAX_GROUPS: usize = 5;

/// Un cantón, numerado de 0 en adelante en sentido creciente de PK; el mismo índice existe en
/// las dos vías (GEO-04).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CantonId(pub usize);

/// Una junta entre cantones, con su contador de ejes (COM-02): la junta `j` está al principio del
/// cantón `j`; la última, al final de la línea.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JunctionId(pub usize);

/// La vía. Vía 1: ida, PK creciente, trenes impares. Vía 2: vuelta, PK decreciente, trenes pares.
/// En el JSON, su número.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "u8", try_from = "u8")]
pub enum Track {
    V1,
    V2,
}

impl Track {
    pub const ALL: [Track; 2] = [Track::V1, Track::V2];

    /// El signo del avance: +1 en vía 1, −1 en vía 2.
    pub fn direction(self) -> f64 {
        match self {
            Track::V1 => 1.0,
            Track::V2 => -1.0,
        }
    }

    /// El índice para tablas por vía.
    pub fn index(self) -> usize {
        match self {
            Track::V1 => 0,
            Track::V2 => 1,
        }
    }

    /// El número que ve el operador: 1 o 2.
    pub fn number(self) -> u8 {
        match self {
            Track::V1 => 1,
            Track::V2 => 2,
        }
    }
}

/// Una vía que no existe.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("la vía {0} no existe")]
pub struct UnknownTrack(pub u8);

impl TryFrom<u8> for Track {
    type Error = UnknownTrack;

    fn try_from(number: u8) -> Result<Track, UnknownTrack> {
        Track::ALL
            .into_iter()
            .find(|t| t.number() == number)
            .ok_or(UnknownTrack(number))
    }
}

impl From<Track> for u8 {
    fn from(track: Track) -> u8 {
        track.number()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Station {
    /// El código de tres letras, propio del simulador.
    pub code: &'static str,
    pub name: &'static str,
    pub pk: Meters,
    /// Sobre el nivel del mar; `None` si no hay fuente (GEO-12). Solo se muestra.
    pub altitude: Option<Meters>,
    /// Dónde está; `None` si no se ha buscado (GEO-14). Solo se muestra, en el mapa.
    pub place: Option<Place>,
}

/// Un punto del terreno: latitud y longitud en grados (GEO-14).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub lat: f64,
    pub lon: f64,
}

/// El paralelo en el que el mapa no deforma, en grados: el del centro de Madrid – Sevilla (GEO-14).
const MAP_PARALLEL: f64 = 38.9;
/// Los km de un grado de latitud.
const KM_PER_DEGREE: f64 = 111.32;

impl Place {
    /// Su proyección en el mapa, en km hacia el este y hacia el sur: equirrectangular, que en una
    /// línea de este tamaño conserva las distancias con un error menor del 3 % (GEO-14).
    pub fn plane(self) -> (f64, f64) {
        (
            self.lon * MAP_PARALLEL.to_radians().cos() * KM_PER_DEGREE,
            -self.lat * KM_PER_DEGREE,
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Canton {
    pub id: CantonId,
    /// El tramo al que pertenece.
    pub section: usize,
    /// Su número dentro del tramo, desde 1 (GEO-06).
    pub number: usize,
    pub start: Meters,
    pub end: Meters,
}

impl Canton {
    pub fn length(&self) -> Meters {
        self.end - self.start
    }
}

/// Un tramo entre dos estaciones consecutivas: una fila del cuadro de mando.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// El índice de su estación de origen; la de destino es la siguiente.
    pub from: usize,
    /// Los índices de sus cantones.
    pub cantons: Range<usize>,
    /// Los grupos de pantalla, como rangos de índices de cantón (GEO-03).
    pub groups: Vec<Range<usize>>,
}

/// Una señal: pertenece al cantón que deja atrás (`owner`), está a su salida y protege el
/// siguiente (SEN-01).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Signal {
    pub track: Track,
    pub protects: CantonId,
    pub owner: CantonId,
    pub position: Meters,
}

#[derive(Clone, Debug, Error, PartialEq)]
pub enum LineError {
    #[error("una línea necesita al menos dos estaciones")]
    TooFewStations,
    #[error("la estación {0} no está después de la anterior")]
    NotIncreasing(&'static str),
}

/// Qué sistema protege la marcha de los trenes en una línea (GEO-08).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Protection {
    /// PZB 90 con imanes, limitada a 160 km/h (PZB-09).
    Pzb,
    /// ETCS nivel 2: autorización de movimiento continua por radio y curvas de frenado a bordo
    /// (ETC-01).
    Etcs2,
}

/// Las líneas que el simulador sabe construir; en la opción `--line`, su código.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineId {
    #[default]
    MadridSevilla,
    MadridValencia,
}

/// Un código de línea que no existe.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("la línea «{0}» no existe: use madrid-sevilla o madrid-valencia")]
pub struct UnknownLine(pub String);

impl LineId {
    pub const ALL: [LineId; 2] = [LineId::MadridSevilla, LineId::MadridValencia];

    pub fn code(self) -> &'static str {
        match self {
            LineId::MadridSevilla => "madrid-sevilla",
            LineId::MadridValencia => "madrid-valencia",
        }
    }

    /// Construye la geometría de la línea.
    pub fn build(self) -> Result<Line, LineError> {
        match self {
            LineId::MadridSevilla => Line::madrid_sevilla(),
            LineId::MadridValencia => Line::madrid_valencia(),
        }
    }
}

impl std::str::FromStr for LineId {
    type Err = UnknownLine;

    fn from_str(code: &str) -> Result<LineId, UnknownLine> {
        LineId::ALL
            .into_iter()
            .find(|id| id.code() == code)
            .ok_or_else(|| UnknownLine(code.to_string()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub name: &'static str,
    protection: Protection,
    vmax_kmh: f64,
    kinds: &'static [TrainKind],
    stations: Vec<Station>,
    cantons: Vec<Canton>,
    sections: Vec<Section>,
    profile: Profile,
}

/// Las 18 estaciones de la línea Madrid – Sevilla, con códigos propios del simulador, su PK, su
/// altitud (GEO-12) y sus coordenadas (GEO-14): latitud y longitud, en grados. De dónde salen está
/// en `docs/trazado-madrid-sevilla.md`.
const MADRID_SEVILLA: [(&str, &str, Meters, Meters, f64, f64); 18] = [
    (
        "MPA",
        "Madrid-Puerta de Atocha",
        0.0,
        627.0,
        40.4075,
        -3.69167,
    ),
    ("ARJ", "Aranjuez", 48_700.0, 493.63, 40.03488, -3.61828),
    ("VCA", "Villacañas", 120_000.0, 672.28, 39.62197, -3.33033),
    (
        "ASJ",
        "Alcázar de San Juan",
        148_100.0,
        648.78,
        39.39572,
        -3.20567,
    ),
    ("MZN", "Manzanares", 197_300.0, 656.56, 39.0058, -3.37065),
    ("VDP", "Valdepeñas", 224_900.0, 698.45, 38.7634, -3.39592),
    (
        "LBZ",
        "Linares-Baeza",
        314_700.0,
        281.02,
        38.06919,
        -3.58928,
    ),
    ("ESP", "Espeluy", 340_900.0, 248.53, 38.01014, -3.83225),
    ("AND", "Andújar", 362_800.0, 199.0, 38.02819, -4.06603),
    ("VDR", "Villa del Río", 387_400.0, 166.73, 37.9814, -4.28382),
    ("MTR", "Montoro", 397_600.0, 199.0, 38.00801, -4.38234),
    ("COR", "Córdoba", 442_000.0, 125.0, 37.88848, -4.78958),
    ("PSD", "Posadas", 472_500.0, 90.0, 37.80394, -5.10631),
    ("PDR", "Palma del Río", 492_800.0, 63.0, 37.71808, -5.29278),
    ("LDR", "Lora del Río", 515_900.0, 41.0, 37.66114, -5.53097),
    ("BRN", "Brenes", 550_100.0, 22.0, 37.5463, -5.86677),
    ("LRC", "La Rinconada", 559_900.0, 14.35, 37.48, -5.94009),
    (
        "SSJ",
        "Sevilla-Santa Justa",
        571_100.0,
        9.0,
        37.39247,
        -5.97481,
    ),
];

/// Los puntos intermedios del perfil de Madrid – Sevilla, `(PK, altitud)`: **inventados**, con el
/// criterio de GEO-13. Junto con las altitudes de las estaciones dan sus rampas; la tabla, en
/// `docs/trazado-madrid-sevilla.md`.
const MADRID_SEVILLA_PROFILE: [(Meters, Meters); 34] = [
    // MPA – ARJ
    (10_000.0, 575.0),
    (17_500.0, 556.0),
    (32_500.0, 496.0),
    // ARJ – VCA
    (63_700.0, 562.0),
    (73_700.0, 560.0),
    (86_200.0, 606.0),
    (98_700.0, 601.0),
    (113_700.0, 673.0),
    // VCA – ASJ
    (127_500.0, 683.0),
    (137_500.0, 645.0),
    // ASJ – MZN
    (160_600.0, 619.0),
    (170_600.0, 649.0),
    (188_100.0, 660.0),
    // MZN – VDP
    (209_800.0, 679.0),
    (217_300.0, 709.0),
    // VDP – LBZ
    (239_900.0, 646.0),
    (247_400.0, 605.0),
    (257_400.0, 605.0),
    (267_400.0, 560.0),
    (277_400.0, 488.0),
    (289_900.0, 430.0),
    (302_400.0, 348.0),
    // LBZ – ESP
    (324_700.0, 255.0),
    // ESP – AND
    (348_400.0, 216.0),
    // AND – VDR
    (370_300.0, 183.0),
    // MTR – COR
    (402_600.0, 195.0),
    (412_600.0, 176.0),
    (427_600.0, 170.0),
    // COR – PSD
    (452_000.0, 104.0),
    (459_500.0, 105.0),
    // PSD – PDR
    (480_000.0, 69.0),
    // PDR – LDR
    (505_300.0, 62.0),
    // LDR – BRN
    (525_900.0, 23.0),
    (535_900.0, 30.0),
];

/// La velocidad máxima de la línea Madrid – Valencia (ETC-02).
pub const ETCS_LINE_VMAX_KMH: f64 = 300.0;

/// La longitud mínima de un cantón de Madrid – Valencia: lo que frena un tren a 300 km/h con
/// 0,6 m/s², `83,3² / (2 · 0,6) = 5,8 km`, redondeado hacia arriba (GEO-10).
pub const ETCS_BRAKING_CANTON: Meters = 6_000.0;

/// Las 12 estaciones y puntos de la línea Madrid – Valencia, con códigos propios del simulador.
/// Los PK salen de Wikipedia (km desde Chamartín menos los 7,3 de Atocha; el de Torrejón, de la
/// página en español y el de Motilla, de fcmaf.es; el de Valencia, la longitud de la línea 040 de Adif): no están contrastados con Adif (GEO-09).
const MADRID_VALENCIA: [(&str, &str, Meters); 12] = [
    ("MPA", "Madrid-Puerta de Atocha", 0.0),
    ("TDV", "Torrejón de Velasco", 27_400.0),
    ("VSA", "Villarrubia de Santiago", 77_300.0),
    ("TRC", "Tarancón", 111_300.0),
    ("HCJ", "Horcajada", 157_500.0),
    ("CNC", "Cuenca-Fernando Zóbel", 187_800.0),
    ("MSL", "Monteagudo de las Salinas", 217_400.0),
    ("MDP", "Motilla del Palancar", 249_100.0),
    ("INI", "Iniesta", 259_700.0),
    ("CDT", "Caudete de las Fuentes", 303_200.0),
    ("REQ", "Requena-Utiel", 320_200.0),
    ("VLC", "Valencia-Joaquín Sorolla", 390_400.0),
];

/// El reparto de `n` cantones en grupos de pantalla lo más iguales posible: `min(5, n)` grupos,
/// y los `n mod g` primeros con uno más (GEO-03).
pub fn group_sizes(n: usize) -> Vec<usize> {
    let groups = MAX_GROUPS.min(n);
    (0..groups)
        .map(|i| n / groups + usize::from(i < n % groups))
        .collect()
}

/// Cuántos cantones tiene un tramo de `distance` metros: `max(1, round(distance / 2,5 km))`
/// (GEO-02).
pub fn canton_count(distance: Meters) -> usize {
    // Una distancia positiva entre dos estaciones: el redondeo cabe de sobra en usize.
    ((distance / STANDARD_CANTON).round() as usize).max(1)
}

/// Cómo se divide un tramo en cantones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CantonRule {
    /// Cantones de 2,5 km y el último con la diferencia (GEO-02).
    Standard,
    /// Cantones iguales, ninguno menor que esta longitud, para que un tren pueda frenar a la
    /// velocidad máxima dentro de uno (GEO-10).
    Braking(Meters),
}

impl CantonRule {
    /// Las longitudes de los cantones de un tramo de `distance` metros.
    fn lengths(self, distance: Meters) -> Vec<Meters> {
        match self {
            CantonRule::Standard => {
                let n = canton_count(distance);
                (0..n)
                    .map(|k| {
                        if k + 1 == n {
                            distance - (n - 1) as f64 * STANDARD_CANTON
                        } else {
                            STANDARD_CANTON
                        }
                    })
                    .collect()
            }
            CantonRule::Braking(minimum) => {
                // Una distancia positiva entre dos estaciones: el cociente cabe de sobra en usize.
                let n = ((distance / minimum).floor() as usize).max(1);
                vec![distance / n as f64; n]
            }
        }
    }

    /// La longitud mínima que garantiza la regla, si garantiza alguna.
    pub fn minimum(self) -> Meters {
        match self {
            CantonRule::Standard => STANDARD_CANTON / 2.0,
            CantonRule::Braking(minimum) => minimum,
        }
    }
}

impl Line {
    /// Construye la línea a partir de sus estaciones en orden de PK, con cantones estándar
    /// (GEO-01, GEO-02, GEO-03).
    pub fn new(name: &'static str, stations: Vec<Station>) -> Result<Line, LineError> {
        Line::build(name, stations, CantonRule::Standard)
    }

    /// Construye la línea con la regla de cantones dada (GEO-02, GEO-10).
    pub fn build(
        name: &'static str,
        stations: Vec<Station>,
        rule: CantonRule,
    ) -> Result<Line, LineError> {
        if stations.len() < 2 {
            return Err(LineError::TooFewStations);
        }
        if let Some(pair) = stations.windows(2).find(|pair| pair[1].pk <= pair[0].pk) {
            return Err(LineError::NotIncreasing(pair[1].code));
        }
        let (cantons, sections) = stations.windows(2).enumerate().fold(
            (Vec::new(), Vec::new()),
            |(mut cantons, mut sections), (section, pair)| {
                let first = cantons.len();
                let lengths = rule.lengths(pair[1].pk - pair[0].pk);
                let n = lengths.len();
                let starts = lengths.iter().scan(pair[0].pk, |start, length| {
                    let from = *start;
                    *start += length;
                    Some(from)
                });
                cantons.extend(starts.enumerate().map(|(k, start)| Canton {
                    id: CantonId(first + k),
                    section,
                    number: k + 1,
                    start,
                    // El último llega justo a la estación, sin error de redondeo (GEO-02).
                    end: if k + 1 == n {
                        pair[1].pk
                    } else {
                        start + lengths[k]
                    },
                }));
                let groups = group_sizes(n)
                    .into_iter()
                    .scan(first, |next, size| {
                        let range = *next..*next + size;
                        *next += size;
                        Some(range)
                    })
                    .collect();
                sections.push(Section {
                    from: section,
                    cantons: first..first + n,
                    groups,
                });
                (cantons, sections)
            },
        );
        Ok(Line {
            name,
            protection: Protection::Pzb,
            vmax_kmh: LINE_VMAX_KMH,
            kinds: &TrainKind::CONVENTIONAL_LINE,
            stations,
            cantons,
            sections,
            profile: Profile::default(),
        })
    }

    /// La línea Madrid – Sevilla de la especificación: 571,1 km, 18 estaciones, 228 cantones.
    pub fn madrid_sevilla() -> Result<Line, LineError> {
        Line::new(
            "Madrid – Sevilla",
            MADRID_SEVILLA
                .iter()
                .map(|&(code, name, pk, altitude, lat, lon)| Station {
                    code,
                    name,
                    pk,
                    altitude: Some(altitude),
                    place: Some(Place { lat, lon }),
                })
                .collect(),
        )
        .map(|line| {
            let mut points: Vec<(Meters, Meters)> = MADRID_SEVILLA
                .iter()
                .map(|&(_, _, pk, altitude, _, _)| (pk, altitude))
                .chain(MADRID_SEVILLA_PROFILE)
                .collect();
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            line.with_profile(Profile::through(&points))
        })
    }

    /// Da a la línea un perfil de pendientes (GEO-13); sin él, es llana.
    pub fn with_profile(self, profile: Profile) -> Line {
        Line { profile, ..self }
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Si se pueden componer mercancías para esa pendiente determinante: en una línea con perfil,
    /// solo desde [`PROFILE_MIN_GRADE`]; más cargados se quedarían parados en una rampa (TRN-14).
    pub fn admits_grade(&self, grade: Grade) -> bool {
        self.profile.is_flat() || grade >= PROFILE_MIN_GRADE
    }

    /// Cambia cómo se protege la línea, su velocidad máxima y los tipos de tren que la sirven
    /// (GEO-08).
    pub fn with_service(
        self,
        protection: Protection,
        vmax_kmh: f64,
        kinds: &'static [TrainKind],
    ) -> Line {
        Line {
            protection,
            vmax_kmh,
            kinds,
            ..self
        }
    }

    /// La línea Madrid – Valencia de alta velocidad: 390,4 km, 12 puntos, 59 cantones, con ETCS 2
    /// a 300 km/h y solo trenes de viajeros (GEO-08, GEO-09).
    pub fn madrid_valencia() -> Result<Line, LineError> {
        Line::build(
            "Madrid – Valencia",
            MADRID_VALENCIA
                .iter()
                .map(|&(code, name, pk)| Station {
                    code,
                    name,
                    pk,
                    altitude: None,
                    place: None,
                })
                .collect(),
            CantonRule::Braking(ETCS_BRAKING_CANTON),
        )
        .map(|line| {
            line.with_service(
                Protection::Etcs2,
                ETCS_LINE_VMAX_KMH,
                &TrainKind::HIGH_SPEED_LINE,
            )
        })
    }

    pub fn protection(&self) -> Protection {
        self.protection
    }

    /// La velocidad máxima de la línea, en km/h.
    pub fn vmax_kmh(&self) -> f64 {
        self.vmax_kmh
    }

    /// Los tipos de tren que circulan por la línea.
    pub fn kinds(&self) -> &'static [TrainKind] {
        self.kinds
    }

    /// La velocidad máxima efectiva de un tipo en esta línea: con PZB, `min(vtipo, vZugart,
    /// línea)` (PZB-09); con ETCS 2, `min(vtipo, línea)` (ETC-02).
    pub fn vmax(&self, spec: &TrainType) -> Mps {
        match self.protection {
            Protection::Pzb => mps(spec.vmax_kmh.min(spec.zugart.vmax_kmh()).min(self.vmax_kmh)),
            Protection::Etcs2 => mps(spec.vmax_kmh.min(self.vmax_kmh)),
        }
    }

    pub fn stations(&self) -> &[Station] {
        &self.stations
    }

    pub fn cantons(&self) -> &[Canton] {
        &self.cantons
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    pub fn canton(&self, id: CantonId) -> Option<&Canton> {
        self.cantons.get(id.0)
    }

    /// El PK del origen de la línea.
    pub fn start(&self) -> Meters {
        self.stations.first().map_or(0.0, |s| s.pk)
    }

    /// El PK del final de la línea.
    pub fn end(&self) -> Meters {
        self.stations.last().map_or(0.0, |s| s.pk)
    }

    pub fn length(&self) -> Meters {
        self.end() - self.start()
    }

    /// La estación de destino de una vía: la última en vía 1, la primera en vía 2.
    pub fn terminus(&self, track: Track) -> Option<&Station> {
        match track {
            Track::V1 => self.stations.last(),
            Track::V2 => self.stations.first(),
        }
    }

    /// El PK de origen de una vía, donde empiezan los trenes expedidos.
    pub fn origin(&self, track: Track) -> Meters {
        match track {
            Track::V1 => self.start(),
            Track::V2 => self.end(),
        }
    }

    /// El cantón donde está un punto del tren en `p`: `[inicio, fin)` en vía 1 e `(inicio, fin]`
    /// en vía 2. Fuera de la línea no hay cantón (GEO-05, BLQ-04).
    pub fn canton_at(&self, track: Track, p: Meters) -> Option<CantonId> {
        let index = match track {
            Track::V1 => self.cantons.partition_point(|c| c.end <= p),
            Track::V2 => self.cantons.partition_point(|c| c.end < p),
        };
        self.cantons
            .get(index)
            .filter(|c| match track {
                Track::V1 => c.start <= p,
                Track::V2 => c.start < p,
            })
            .map(|c| c.id)
    }

    /// El cantón siguiente en el sentido de la vía.
    pub fn next(&self, track: Track, c: CantonId) -> Option<CantonId> {
        match track {
            Track::V1 => Some(c.0 + 1),
            Track::V2 => c.0.checked_sub(1),
        }
        .filter(|&i| i < self.cantons.len())
        .map(CantonId)
    }

    /// El cantón anterior en el sentido de la vía.
    pub fn previous(&self, track: Track, c: CantonId) -> Option<CantonId> {
        match track {
            Track::V1 => c.0.checked_sub(1),
            Track::V2 => Some(c.0 + 1),
        }
        .filter(|&i| i < self.cantons.len())
        .map(CantonId)
    }

    /// Si el cantón tiene apartadero en esa vía: es el primero, saliendo de una estación en el
    /// sentido de la marcha, en cuyo final ya hay sitio para él (GEO-07).
    pub fn has_siding(&self, track: Track, c: CantonId) -> bool {
        self.canton(c).is_some_and(|canton| {
            self.room_for_siding(track, canton)
                && self
                    .previous(track, c)
                    .and_then(|p| self.canton(p))
                    .filter(|previous| previous.section == canton.section)
                    .is_none_or(|previous| !self.room_for_siding(track, previous))
        })
    }

    /// Si entre la estación de la que se sale y el final del cantón cabe un apartadero.
    fn room_for_siding(&self, track: Track, canton: &Canton) -> bool {
        self.section_stations(canton.section)
            .is_some_and(|(from, to)| {
                let travelled = match track {
                    Track::V1 => canton.end - from.pk,
                    Track::V2 => to.pk - canton.start,
                };
                travelled >= SIDING_SPAN.max(SIDING_ROOM * (to.pk - from.pk))
            })
    }

    /// El PK en el que acaba el cantón `c`, donde el apartadero desemboca en el siguiente;
    /// `None` si ese cantón no tiene apartadero en la vía (GEO-07).
    pub fn siding_exit(&self, track: Track, c: CantonId) -> Option<Meters> {
        let canton = self.canton(c).filter(|_| self.has_siding(track, c))?;
        Some(match track {
            Track::V1 => canton.end,
            Track::V2 => canton.start,
        })
    }

    /// El PK de la señal del apartadero, antes del margen de deslizamiento (GEO-07).
    pub fn siding_signal(&self, track: Track, c: CantonId) -> Option<Meters> {
        self.siding_exit(track, c)
            .map(|exit| exit - track.direction() * SIDING_OVERLAP)
    }

    /// El PK en el que empieza el desvío de entrada: hasta él se circula por la vía general
    /// (GEO-07).
    pub fn siding_entry(&self, track: Track, c: CantonId) -> Option<Meters> {
        self.siding_exit(track, c)
            .map(|exit| exit - track.direction() * SIDING_SPAN)
    }

    /// El PK de una junta.
    pub fn junction_position(&self, j: JunctionId) -> Option<Meters> {
        match self.cantons.get(j.0) {
            Some(c) => Some(c.start),
            None if j.0 == self.cantons.len() => Some(self.end()),
            None => None,
        }
    }

    /// Los cantones a los dos lados de una junta en el sentido de la vía: `(detrás, delante)`.
    /// En los extremos de la línea, uno de los dos no existe.
    pub fn junction_cantons(
        &self,
        track: Track,
        j: JunctionId,
    ) -> (Option<CantonId>, Option<CantonId>) {
        let below = j.0.checked_sub(1).map(CantonId);
        let above = Some(CantonId(j.0)).filter(|c| c.0 < self.cantons.len());
        match track {
            Track::V1 => (below, above),
            Track::V2 => (above, below),
        }
    }

    /// La junta por la que se entra en un cantón en el sentido de la vía.
    pub fn entry_junction(&self, track: Track, c: CantonId) -> JunctionId {
        match track {
            Track::V1 => JunctionId(c.0),
            Track::V2 => JunctionId(c.0 + 1),
        }
    }

    /// La junta por la que se sale de un cantón en el sentido de la vía.
    pub fn exit_junction(&self, track: Track, c: CantonId) -> JunctionId {
        match track {
            Track::V1 => JunctionId(c.0 + 1),
            Track::V2 => JunctionId(c.0),
        }
    }

    /// La señal que protege `b`: a la salida del cantón anterior en el sentido de la vía. El
    /// primer cantón de cada vía no tiene (SEN-01, SEN-03).
    pub fn signal(&self, track: Track, protects: CantonId) -> Option<Signal> {
        let owner = self.previous(track, protects)?;
        let position = self.junction_position(self.entry_junction(track, protects))?;
        Some(Signal {
            track,
            protects,
            owner,
            position,
        })
    }

    /// La señal de salida de un cantón, la que protege el siguiente; el último de cada vía no
    /// tiene (SEN-03).
    pub fn exit_signal(&self, track: Track, c: CantonId) -> Option<Signal> {
        self.next(track, c).and_then(|b| self.signal(track, b))
    }

    /// Las juntas que cruza un punto que pasa de `from` a `to` en el sentido de la vía, en el
    /// orden en que las cruza. Un punto sobre la junta ya está en el cantón de delante (GEO-05).
    pub fn crossed_junctions(&self, track: Track, from: Meters, to: Meters) -> Vec<JunctionId> {
        match track {
            Track::V1 => (self.first_junction(|p| p > from)..self.first_junction(|p| p > to))
                .map(JunctionId)
                .collect(),
            Track::V2 => (self.first_junction(|p| p >= to)..self.first_junction(|p| p >= from))
                .rev()
                .map(JunctionId)
                .collect(),
        }
    }

    /// El índice de la primera junta cuyo PK cumple `pred`, que es monótono en el PK; el número
    /// de juntas si ninguna lo cumple. Las juntas están en orden de PK: el principio de cada
    /// cantón y el final de la línea.
    fn first_junction(&self, pred: impl Fn(Meters) -> bool) -> usize {
        let index = self.cantons.partition_point(|c| !pred(c.start));
        if index < self.cantons.len() || pred(self.end()) {
            index
        } else {
            index + 1
        }
    }

    /// Los cantones que ocupa un tren entre su cola y su cabeza, en orden de marcha.
    pub fn cantons_between(&self, track: Track, tail: Meters, head: Meters) -> Vec<CantonId> {
        match (self.canton_at(track, tail), self.canton_at(track, head)) {
            (Some(a), Some(b)) => {
                let (low, high) = (a.0.min(b.0), a.0.max(b.0));
                let ids = (low..=high).map(CantonId);
                match track {
                    Track::V1 => ids.collect(),
                    Track::V2 => ids.rev().collect(),
                }
            }
            (Some(c), None) | (None, Some(c)) => vec![c],
            (None, None) => Vec::new(),
        }
    }

    /// Las estaciones de origen y destino de un tramo, si existe.
    pub fn section_stations(&self, section: usize) -> Option<(&Station, &Station)> {
        self.stations
            .get(section)
            .zip(self.stations.get(section + 1))
    }

    /// El código `ORI–DES` de un tramo, si existe.
    fn section_code(&self, section: usize) -> Option<String> {
        self.section_stations(section)
            .map(|(a, b)| format!("{}–{}", a.code, b.code))
    }

    /// El nombre de un cantón: `ORI–DES Cii` (GEO-06); fuera de la línea, su índice: `C230`.
    pub fn canton_name(&self, c: CantonId) -> String {
        self.canton(c)
            .and_then(|canton| {
                self.section_code(canton.section)
                    .map(|code| format!("{code} C{:02}", canton.number))
            })
            .unwrap_or_else(|| format!("C{}", c.0))
    }

    /// El nombre de un grupo de pantalla: `ORI–DES Gi`, desde 1 (GEO-06); fuera de la línea,
    /// solo `Gi`.
    pub fn group_name(&self, section: usize, group: usize) -> String {
        self.section_code(section).map_or_else(
            || format!("G{}", group + 1),
            |code| format!("{code} G{}", group + 1),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::profile::STEEPEST_PER_MILLE;
    use crate::fixtures::line;

    #[test]
    fn geo_07_each_track_has_a_siding_after_every_station() {
        let line = line();
        [Track::V1, Track::V2].into_iter().for_each(|track| {
            let sidings: Vec<usize> = line
                .cantons()
                .iter()
                .filter(|c| line.has_siding(track, c.id))
                .map(|c| c.section)
                .collect();
            assert_eq!(sidings, (0..17).collect::<Vec<_>>(), "{track:?}");
        });
        // Madrid – Aranjuez, 48,7 km, necesita 2,7 km: en vía 1 el primer cantón se queda en 2,5 y
        // es el segundo; en vía 2 basta el último, de 3,7. Aranjuez – Villacañas, 71,3 km,
        // necesita 3,9: el segundo en vía 1 y, con el último de solo 1,3 km, el tercero en vía 2.
        [
            (Track::V1, 0, false),
            (Track::V1, 1, true),
            (Track::V1, 2, false),
            (Track::V1, 19, false),
            (Track::V1, 20, true),
            (Track::V1, 48, true),
            (Track::V2, 0, false),
            (Track::V2, 18, true),
            (Track::V2, 45, true),
            (Track::V2, 46, false),
            (Track::V2, 47, false),
            (Track::V2, 227, true),
            (Track::V1, 228, false),
        ]
        .into_iter()
        .for_each(|(track, c, siding)| {
            assert_eq!(line.has_siding(track, CantonId(c)), siding, "{track:?} {c}");
        });
    }

    fn station(code: &'static str, pk: Meters) -> Station {
        Station {
            code,
            name: code,
            pk,
            altitude: None,
            place: None,
        }
    }

    #[test]
    fn geo_13_the_invented_profile_keeps_the_station_altitudes_and_the_limits() {
        let line = line();
        let ramps = line.profile().ramps();
        assert_eq!(ramps.len(), 51);
        assert!(ramps.windows(2).all(|r| r[0].end == r[1].start));
        assert!(ramps.iter().all(|r| r.end > r.start));
        line.stations().iter().for_each(|s| {
            let known = ramps
                .iter()
                .flat_map(|r| [(r.start, r.from), (r.end, r.to)])
                .find(|&(pk, _)| pk == s.pk)
                .map(|(_, altitude)| altitude);
            assert_eq!(known, s.altitude, "{}", s.name);
        });
        line.stations().windows(2).for_each(|ends| {
            let name = ends[0].code;
            let length = ends[1].pk - ends[0].pk;
            let inside: Vec<_> = line.profile().between(ends[0].pk, ends[1].pk).collect();
            assert!(
                inside
                    .iter()
                    .all(|r| r.per_mille().abs() <= STEEPEST_PER_MILLE),
                "{name}"
            );
            // Una sola rampa en los tramos cortos y varias en los demás.
            assert_eq!(inside.len() == 1, length <= 15_000.0, "{name}");
            let steep = inside
                .iter()
                .filter(|r| r.per_mille().abs() > 0.9 * STEEPEST_PER_MILLE)
                .count();
            assert!(steep * 4 <= inside.len(), "{name}: {steep}");
        });
        let valencia = Line::madrid_valencia().expect("línea válida");
        assert!(valencia.profile().is_flat());
    }

    #[test]
    fn geo_13_no_ramp_exceeds_the_characteristic_one_of_the_real_line() {
        // (desde, hasta, subiendo hacia Sevilla, subiendo hacia Madrid), en m y ‰: las fuentes,
        // en docs/trazado-madrid-sevilla.md.
        let real = [
            (0.0, 48_700.0, 9.0, 11.0),
            (48_700.0, 64_200.0, 6.0, 5.0),
            (64_200.0, 120_000.0, 10.0, 7.0),
            (120_000.0, 148_100.0, 6.0, 7.0),
            (148_100.0, 163_900.0, 6.0, 5.0),
            (163_900.0, 184_800.0, 6.0, 0.0),
            (184_800.0, 197_300.0, 6.0, 5.0),
            (197_300.0, 239_000.0, 7.0, 4.0),
            (239_000.0, 248_500.0, 13.0, 7.0),
            (248_500.0, 256_000.0, 13.0, 0.0),
            (256_000.0, 266_000.0, 0.0, 15.0),
            (266_000.0, 306_700.0, 0.0, 16.0),
            (314_700.0, 340_900.0, 5.0, 13.0),
            (340_900.0, 442_000.0, 11.0, 12.0),
            (442_000.0, 515_900.0, 8.0, 19.0),
            (515_900.0, 571_100.0, 5.0, 4.0),
        ];
        let line = line();
        real.into_iter()
            .for_each(|(low, high, to_sevilla, to_madrid)| {
                line.profile().between(low, high).for_each(|r| {
                    let slope = r.per_mille();
                    assert!(
                        (-to_madrid..=to_sevilla).contains(&slope),
                        "PK {} a {}: {slope}",
                        r.start,
                        r.end
                    );
                });
            });
    }

    #[test]
    fn geo_12_only_madrid_sevilla_has_altitudes() {
        let altitudes = |line: &Line| -> Vec<Option<Meters>> {
            line.stations().iter().map(|s| s.altitude).collect()
        };
        let sevilla = altitudes(&line());
        assert!(sevilla.iter().all(Option::is_some), "{sevilla:?}");
        assert_eq!(sevilla.first(), Some(&Some(627.0)));
        assert_eq!(sevilla.last(), Some(&Some(9.0)));
        let valencia = altitudes(&Line::madrid_valencia().expect("línea válida"));
        assert!(valencia.iter().all(Option::is_none), "{valencia:?}");
    }

    #[test]
    fn geo_14_only_madrid_sevilla_has_places_and_they_fit_its_pks() {
        let line = line();
        line.stations().windows(2).for_each(|ends| {
            let [(x0, y0), (x1, y1)] =
                [0, 1].map(|i| ends[i].place.expect("tiene coordenadas").plane());
            let straight = 1000.0 * (x1 - x0).hypot(y1 - y0);
            let track = ends[1].pk - ends[0].pk;
            // La vía nunca es más corta que la recta, ni da rodeos de más del 40 %.
            assert!(
                (1.0..1.4).contains(&(track / straight)),
                "{}: {track} m de vía y {straight} m en línea recta",
                ends[1].name
            );
        });
        let valencia = Line::madrid_valencia().expect("línea válida");
        assert!(valencia.stations().iter().all(|s| s.place.is_none()));
    }

    #[test]
    fn geo_01_the_line_has_17_sections_between_18_stations() {
        let line = line();
        assert_eq!(line.stations().len(), 18);
        assert_eq!(line.sections().len(), 17);
        assert_eq!(line.length(), 571_100.0);
        assert_eq!(line.terminus(Track::V1).map(|s| s.code), Some("SSJ"));
        assert_eq!(line.terminus(Track::V2).map(|s| s.code), Some("MPA"));
        assert_eq!(
            (line.origin(Track::V1), line.origin(Track::V2)),
            (0.0, 571_100.0)
        );
    }

    #[test]
    fn geo_01_rejects_a_line_without_two_increasing_stations() {
        [
            (vec![station("A", 0.0)], LineError::TooFewStations),
            (
                vec![
                    station("A", 0.0),
                    station("B", 5_000.0),
                    station("C", 5_000.0),
                ],
                LineError::NotIncreasing("C"),
            ),
        ]
        .into_iter()
        .for_each(|(stations, error)| {
            assert_eq!(Line::new("x", stations), Err(error.clone()), "{error}")
        });
    }

    #[test]
    fn geo_02_divides_each_section_into_cantons_of_two_and_a_half_kilometres() {
        let line = line();
        let first = &line.sections()[0];
        assert_eq!(first.cantons.len(), 19, "MPA → ARJ, 48,7 km");
        let last = &line.cantons()[first.cantons.end - 1];
        assert!(
            (last.length() - 3_700.0).abs() < 1e-6,
            "el último absorbe 3,7 km"
        );
        assert_eq!(line.cantons().len(), 228);
        line.cantons().iter().for_each(|c| {
            assert!(
                (1_250.0..=3_750.0).contains(&c.length()),
                "{} mide {}",
                line.canton_name(c.id),
                c.length()
            )
        });
    }

    #[test]
    fn geo_02_a_short_section_has_one_canton() {
        assert_eq!(canton_count(900.0), 1);
        assert_eq!(canton_count(3_700.0), 1);
        assert_eq!(canton_count(3_800.0), 2);
    }

    #[test]
    fn geo_03_groups_cantons_into_at_most_five_nearly_equal_groups() {
        [
            (36, vec![8, 7, 7, 7, 7]),
            (18, vec![4, 4, 4, 3, 3]),
            (4, vec![1, 1, 1, 1]),
            (1, vec![1]),
        ]
        .into_iter()
        .for_each(|(n, sizes)| assert_eq!(group_sizes(n), sizes, "{n} cantones"));
        let line = line();
        let vdp_lbz = &line.sections()[5];
        assert_eq!(
            vdp_lbz.groups.iter().map(|g| g.len()).collect::<Vec<_>>(),
            vec![8, 7, 7, 7, 7]
        );
        assert_eq!(vdp_lbz.groups[0].start, vdp_lbz.cantons.start);
        assert_eq!(vdp_lbz.groups[4].end, vdp_lbz.cantons.end);
    }

    #[test]
    fn geo_04_numbers_the_cantons_from_0_to_227_by_increasing_pk() {
        let line = line();
        assert!(
            line.cantons()
                .iter()
                .enumerate()
                .all(|(i, c)| c.id == CantonId(i))
        );
        assert!(line.cantons().windows(2).all(|w| w[0].end == w[1].start));
    }

    #[test]
    fn geo_05_a_boundary_belongs_to_the_canton_ahead_in_each_direction() {
        let line = line();
        [
            (Track::V1, 0.0, Some(0)),
            (Track::V1, 2_500.0, Some(1)),
            (Track::V1, 2_499.9, Some(0)),
            (Track::V1, 571_100.0, None),
            (Track::V1, -1.0, None),
            (Track::V2, 2_500.0, Some(0)),
            (Track::V2, 2_500.1, Some(1)),
            (Track::V2, 571_100.0, Some(227)),
            (Track::V2, 0.0, None),
        ]
        .into_iter()
        .for_each(|(track, p, canton)| {
            assert_eq!(
                line.canton_at(track, p),
                canton.map(CantonId),
                "{track:?} en {p}"
            )
        });
    }

    #[test]
    fn geo_06_names_cantons_and_groups_within_their_section() {
        let line = line();
        let mtr_cor = &line.sections()[10];
        assert_eq!(
            line.canton_name(CantonId(mtr_cor.cantons.start + 1)),
            "MTR–COR C02"
        );
        assert_eq!(line.canton_name(CantonId(0)), "MPA–ARJ C01");
        assert_eq!(line.canton_name(CantonId(999)), "C999");
        assert_eq!(line.group_name(10, 0), "MTR–COR G1");
        assert_eq!(line.group_name(99, 0), "G1");
    }

    #[test]
    fn sen_01_the_signal_belongs_to_the_previous_canton_and_protects_the_next() {
        let line = line();
        let v1 = line.signal(Track::V1, CantonId(5));
        assert_eq!(
            v1.map(|s| (s.owner, s.position)),
            Some((CantonId(4), 12_500.0))
        );
        let v2 = line.signal(Track::V2, CantonId(5));
        assert_eq!(
            v2.map(|s| (s.owner, s.position)),
            Some((CantonId(6), 15_000.0))
        );
        assert_eq!(line.exit_signal(Track::V1, CantonId(4)), v1);
        assert_eq!(line.exit_signal(Track::V2, CantonId(6)), v2);
    }

    #[test]
    fn sen_03_the_last_canton_of_each_track_has_no_exit_signal() {
        let line = line();
        assert_eq!(line.exit_signal(Track::V1, CantonId(227)), None);
        assert_eq!(line.exit_signal(Track::V2, CantonId(0)), None);
        assert_eq!(line.signal(Track::V1, CantonId(0)), None);
        assert_eq!(line.signal(Track::V2, CantonId(227)), None);
    }

    #[test]
    fn com_02_each_junction_has_the_cantons_behind_and_ahead_in_the_direction_of_travel() {
        let line = line();
        [
            (Track::V1, 0, (None, Some(0))),
            (Track::V1, 5, (Some(4), Some(5))),
            (Track::V1, 228, (Some(227), None)),
            (Track::V2, 228, (None, Some(227))),
            (Track::V2, 5, (Some(5), Some(4))),
            (Track::V2, 0, (Some(0), None)),
        ]
        .into_iter()
        .for_each(|(track, j, (behind, ahead))| {
            assert_eq!(
                line.junction_cantons(track, JunctionId(j)),
                (behind.map(CantonId), ahead.map(CantonId)),
                "{track:?} junta {j}"
            )
        });
        assert_eq!(line.junction_position(JunctionId(228)), Some(571_100.0));
        assert_eq!(
            line.exit_junction(Track::V1, CantonId(227)),
            JunctionId(228)
        );
        assert_eq!(line.exit_junction(Track::V2, CantonId(0)), JunctionId(0));
        assert_eq!(line.entry_junction(Track::V2, CantonId(0)), JunctionId(1));
        assert_eq!(line.junction_position(JunctionId(229)), None);
    }

    #[test]
    fn com_02_lists_the_junctions_a_point_crosses_in_order() {
        let line = line();
        [
            (Track::V1, 2_400.0, 5_000.0, vec![1, 2]),
            (Track::V1, 2_500.0, 2_600.0, vec![]),
            (Track::V1, 571_000.0, 571_200.0, vec![228]),
            (Track::V2, 5_100.0, 2_500.0, vec![2, 1]),
            (Track::V2, 2_500.0, 2_400.0, vec![]),
            (Track::V2, 100.0, -5.0, vec![0]),
        ]
        .into_iter()
        .for_each(|(track, from, to, junctions)| {
            assert_eq!(
                line.crossed_junctions(track, from, to),
                junctions.into_iter().map(JunctionId).collect::<Vec<_>>(),
                "{track:?} de {from} a {to}"
            )
        });
    }

    #[test]
    fn lists_the_cantons_between_tail_and_head_in_order_of_travel() {
        let line = line();
        [
            (Track::V1, 2_000.0, 3_000.0, vec![0, 1]),
            (Track::V2, 3_000.0, 2_000.0, vec![1, 0]),
            (Track::V1, -100.0, 200.0, vec![0]),
            (Track::V1, -300.0, -100.0, vec![]),
        ]
        .into_iter()
        .for_each(|(track, tail, head, cantons)| {
            assert_eq!(
                line.cantons_between(track, tail, head),
                cantons.into_iter().map(CantonId).collect::<Vec<_>>(),
                "{track:?} de {tail} a {head}"
            )
        });
    }

    #[test]
    fn neighbours_stop_at_the_ends_of_the_line() {
        let line = line();
        assert_eq!(line.next(Track::V1, CantonId(227)), None);
        assert_eq!(line.next(Track::V2, CantonId(0)), None);
        assert_eq!(line.previous(Track::V1, CantonId(0)), None);
        assert_eq!(line.previous(Track::V2, CantonId(227)), None);
        assert_eq!(line.next(Track::V2, CantonId(10)), Some(CantonId(9)));
        assert_eq!(
            Track::ALL.map(|t| (t.index(), t.number(), t.direction())),
            [(0, 1, 1.0), (1, 2, -1.0)]
        );
    }

    #[test]
    fn geo_07_a_siding_ends_with_its_canton_after_a_switch_its_length_and_an_overlap() {
        let line = Line::madrid_sevilla().expect("geometría válida");
        assert_eq!(
            (SIDING_SWITCH, SIDING_LENGTH, SIDING_OVERLAP, SIDING_SPAN),
            (54.0, 888.0, 200.0, 1_142.0)
        );
        // Desvío de entrada, señal y desvío de salida. En vía 1 se avanza hacia el PK mayor; en
        // vía 2, hacia el menor; sin apartadero, nada.
        [
            (Track::V1, 20, Some((52_558.0, 53_500.0, 53_700.0))),
            (Track::V2, 18, Some((46_142.0, 45_200.0, 45_000.0))),
            (Track::V1, 19, None),
        ]
        .into_iter()
        .for_each(|(track, canton, expected)| {
            let c = CantonId(canton);
            let places = line
                .siding_entry(track, c)
                .zip(line.siding_signal(track, c))
                .zip(line.siding_exit(track, c))
                .map(|((entry, signal), exit)| (entry, signal, exit));
            assert_eq!(places, expected, "{track:?} cantón {canton}");
        });
        // Los 34 caben enteros en su cantón.
        let lengths: Vec<f64> = Track::ALL
            .into_iter()
            .flat_map(|track| line.cantons().iter().map(move |c| (track, c)))
            .filter(|&(track, c)| line.has_siding(track, c.id))
            .map(|(_, c)| c.length())
            .collect();
        assert_eq!(lengths.len(), 34);
        assert!(lengths.iter().all(|&l| l >= SIDING_SPAN), "{lengths:?}");
    }
}
