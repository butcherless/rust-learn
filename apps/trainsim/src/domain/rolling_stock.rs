//! El material rodante (especificación, «Tipos de tren», «PZB 90 por Zugart» y «Carga remolcada
//! máxima»): los ocho tipos, su Zugart, la composición de los mercancías (TRN-04), la carga
//! remolcada de la Vectron AC, la velocidad efectiva (PZB-09) y la tracción.
//!
//! - [`TrainKind::spec`] da los datos de cada tipo.
//! - [`trailing_load`] calcula la carga remolcada máxima en una pendiente (A y B; C y D no limitan
//!   la masa).
//! - [`consist`] compone un tren de un tipo para la pendiente vigente (TRN-04, IMP-10).
//! - [`effective_vmax`] es `min(vtipo, vZugart, 160)` (PZB-09).
//! - [`acceleration`] es la tracción de viajeros o de la Vectron menos la resistencia al avance, y
//!   [`time_to_vmax`] el arranque hasta la velocidad máxima.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::units::{G, Meters, Mps, format_km, kmh, mps};

/// La velocidad máxima de la línea, que solo tiene PZB (PZB-09).
pub const LINE_VMAX_KMH: f64 = 160.0;

/// La longitud máxima de un tren (límite D).
pub const MAX_TRAIN_LENGTH: Meters = 740.0;

/// La pendiente determinante que se puede elegir (especificación, «Carga remolcada máxima»): en
/// el JSON, su valor en ‰.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(into = "f64", try_from = "f64")]
pub enum Grade {
    Flat,
    TwoAndHalf,
    #[default]
    Five,
    Ten,
    TwelveAndHalf,
    Fifteen,
}

impl Grade {
    pub const ALL: [Grade; 6] = [
        Grade::Flat,
        Grade::TwoAndHalf,
        Grade::Five,
        Grade::Ten,
        Grade::TwelveAndHalf,
        Grade::Fifteen,
    ];

    pub fn per_mille(self) -> f64 {
        match self {
            Grade::Flat => 0.0,
            Grade::TwoAndHalf => 2.5,
            Grade::Five => 5.0,
            Grade::Ten => 10.0,
            Grade::TwelveAndHalf => 12.5,
            Grade::Fifteen => 15.0,
        }
    }
}

/// Una pendiente que no está entre las que se pueden elegir.
#[derive(Clone, Copy, Debug, Error, PartialEq)]
#[error("la pendiente de {0} ‰ no está entre las que se pueden elegir")]
pub struct UnknownGrade(pub f64);

impl TryFrom<f64> for Grade {
    type Error = UnknownGrade;

    fn try_from(per_mille: f64) -> Result<Grade, UnknownGrade> {
        Grade::ALL
            .into_iter()
            .find(|g| g.per_mille() == per_mille)
            .ok_or(UnknownGrade(per_mille))
    }
}

impl From<Grade> for f64 {
    fn from(grade: Grade) -> f64 {
        grade.per_mille()
    }
}

/// `2,5 ‰`.
impl fmt::Display for Grade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ‰", format!("{}", self.per_mille()).replace('.', ","))
    }
}

/// La Vectron AC de los mercancías.
pub const VECTRON_LENGTH: Meters = 18.98;
pub const VECTRON_MASS_T: f64 = 87.0;
pub const VECTRON_FORCE_N: f64 = 320_000.0;
pub const VECTRON_POWER_W: f64 = 5_600_000.0;
pub const VECTRON_AXLES: u32 = 4;

/// El factor de masas rotativas de la tracción de mercancías.
const ROTATING_MASS: f64 = 1.06;

/// La velocidad que debe poder mantener un mercancías al calcular la carga (límite B).
const SUSTAINED_KMH: f64 = 100.0;

/// La categoría PZB del tren según su porcentaje de frenado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zugart {
    O,
    M,
    U,
}

/// La vigilancia de 1000 Hz: de `from` a `to` km/h en `seconds` (PZB-01).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve1000 {
    pub from: f64,
    pub to: f64,
    pub seconds: f64,
}

/// La vigilancia de 500 Hz: de `from` a `to` km/h en 153 m (PZB-04).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve500 {
    pub from: f64,
    pub to: f64,
}

impl Zugart {
    /// La velocidad máxima vigilada, en km/h (PZB-09).
    pub fn vmax_kmh(self) -> f64 {
        match self {
            Zugart::O => 165.0,
            Zugart::M => 125.0,
            Zugart::U => 105.0,
        }
    }

    pub fn curve_1000(self) -> Curve1000 {
        match self {
            Zugart::O => Curve1000 {
                from: 165.0,
                to: 85.0,
                seconds: 23.0,
            },
            Zugart::M => Curve1000 {
                from: 125.0,
                to: 70.0,
                seconds: 29.0,
            },
            Zugart::U => Curve1000 {
                from: 105.0,
                to: 55.0,
                seconds: 38.0,
            },
        }
    }

    pub fn curve_500(self) -> Curve500 {
        match self {
            Zugart::O => Curve500 {
                from: 65.0,
                to: 45.0,
            },
            Zugart::M => Curve500 {
                from: 50.0,
                to: 35.0,
            },
            Zugart::U => Curve500 {
                from: 40.0,
                to: 25.0,
            },
        }
    }
}

/// La letra: `O`, `M` o `U`.
impl fmt::Display for Zugart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Zugart::O => "O",
            Zugart::M => "M",
            Zugart::U => "U",
        })
    }
}

/// El tipo de tren; en el JSON, su código en minúsculas: `intercity`, `tanks`…
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrainKind {
    Intercity,
    Alvia,
    Regional,
    Tanks,
    Containers,
    Coal,
    Coils,
    Cars,
    /// Avant S-114, de media distancia.
    Avant,
    /// AVE S-100, derivado del TGV.
    Ave100,
    /// AVE S-102 y Avlo S-112, de Talgo.
    Ave112,
    /// AVE S-103, un Velaro E de Siemens.
    Ave103,
    /// AVE S-106 y Avlo, un Talgo Avril.
    Ave106,
    /// iryo S-109, un Frecciarossa 1000.
    Iryo,
    /// Ouigo, un Avelia Euroduplex de Alstom.
    Ouigo,
    /// ICE 3, un Velaro D de Siemens (BR 407).
    Ice3,
    /// ICE 4 de 12 coches (BR 412).
    Ice4,
}

/// La familia de un tipo: la página la dibuja con otra silueta. En el JSON, `passenger` o `freight`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Passenger,
    Freight,
}

/// Cómo tracciona un tipo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Traction {
    /// Viajeros: `a(v) = (min(F₀, P / v) − R(v)) / m`.
    Passenger {
        force_kn: f64,
        power_kw: f64,
        /// La masa que hay que acelerar, con las masas rotativas.
        inertia_t: f64,
        /// `[A, B, C]` de la resistencia al avance `R = A + B·v/100 + C·(v/100)²`, en kN con v
        /// en km/h.
        resistance: [f64; 3],
    },
    /// Mercancías: una Vectron AC con la masa real del tren.
    Locomotive,
}

/// Un vagón de mercancías cargado.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wagon {
    /// Su nombre en plural, para la composición: «tolvas Falns».
    pub plural: &'static str,
    pub length: Meters,
    pub mass_t: f64,
    pub axles: u32,
}

/// La composición de un tipo: fija, o la Vectron y tantos vagones como admita la carga.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Body {
    Fixed {
        description: &'static str,
        length: Meters,
        mass_t: f64,
        axles: u32,
    },
    Wagons(Wagon),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrainType {
    pub kind: TrainKind,
    pub name: &'static str,
    /// El prefijo del identificador: `IC`, `CAR`… (TRN-01).
    pub prefix: &'static str,
    pub vmax_kmh: f64,
    pub zugart: Zugart,
    pub traction: Traction,
    /// La deceleración de servicio `b`, en m/s².
    pub service_brake: f64,
    /// La deceleración de urgencia `e`, en m/s².
    pub emergency_brake: f64,
    pub body: Body,
}

/// Lo mínimo que frena un tren en una bajada, en m/s²: el freno nunca llega a anularse.
pub const MIN_BRAKE: f64 = 0.1;

impl TrainType {
    /// El tipo con las deceleraciones que tiene en una pendiente `slope` en el sentido de la
    /// marcha (tanto por uno, positiva si sube): la gravedad ayuda a frenar al subir y lo
    /// dificulta al bajar (ETC-07).
    pub fn on_slope(self, slope: f64) -> TrainType {
        TrainType {
            service_brake: (self.service_brake + G * slope).max(MIN_BRAKE),
            emergency_brake: (self.emergency_brake + G * slope).max(MIN_BRAKE),
            ..self
        }
    }
}

impl TrainKind {
    pub const ALL: [TrainKind; 17] = [
        TrainKind::Intercity,
        TrainKind::Alvia,
        TrainKind::Regional,
        TrainKind::Tanks,
        TrainKind::Containers,
        TrainKind::Coal,
        TrainKind::Coils,
        TrainKind::Cars,
        TrainKind::Avant,
        TrainKind::Ave100,
        TrainKind::Ave112,
        TrainKind::Ave103,
        TrainKind::Ave106,
        TrainKind::Iryo,
        TrainKind::Ouigo,
        TrainKind::Ice3,
        TrainKind::Ice4,
    ];

    /// Los tipos de la línea Madrid – Sevilla: los de la primera versión.
    pub const CONVENTIONAL_LINE: [TrainKind; 8] = [
        TrainKind::Intercity,
        TrainKind::Alvia,
        TrainKind::Regional,
        TrainKind::Tanks,
        TrainKind::Containers,
        TrainKind::Coal,
        TrainKind::Coils,
        TrainKind::Cars,
    ];

    /// Los tipos de la línea Madrid – Valencia: solo viajeros, de 160 km/h en adelante (TRN-13).
    pub const HIGH_SPEED_LINE: [TrainKind; 12] = [
        TrainKind::Regional,
        TrainKind::Intercity,
        TrainKind::Alvia,
        TrainKind::Avant,
        TrainKind::Ave100,
        TrainKind::Ave112,
        TrainKind::Ave103,
        TrainKind::Ave106,
        TrainKind::Iryo,
        TrainKind::Ouigo,
        TrainKind::Ice3,
        TrainKind::Ice4,
    ];

    /// Viajeros o mercancías, según cómo tracciona.
    pub fn family(self) -> Family {
        match self.spec().traction {
            Traction::Passenger { .. } => Family::Passenger,
            Traction::Locomotive => Family::Freight,
        }
    }

    /// Los datos de la tabla «Tipos de tren».
    pub fn spec(self) -> TrainType {
        let freight = |kind, name, prefix, zugart, b, e, wagon| TrainType {
            kind,
            name,
            prefix,
            vmax_kmh: 100.0,
            zugart,
            traction: Traction::Locomotive,
            service_brake: b,
            emergency_brake: e,
            body: Body::Wagons(wagon),
        };
        // Los de alta velocidad: tracción de viajeros con los datos de TRN-13; las masas rotativas
        // son un 10 % de la masa, y la deceleración, la de los demás viajeros (0,6 y 1,0 m/s²).
        let high_speed = |kind,
                          name,
                          prefix,
                          vmax_kmh,
                          (force_kn, power_kw, mass_t, resistance),
                          (description, length, axles)| TrainType {
            kind,
            name,
            prefix,
            vmax_kmh,
            zugart: Zugart::O,
            traction: Traction::Passenger {
                force_kn,
                power_kw,
                inertia_t: 1.1 * mass_t,
                resistance,
            },
            service_brake: 0.6,
            emergency_brake: 1.0,
            body: Body::Fixed {
                description,
                length,
                mass_t,
                axles,
            },
        };
        match self {
            TrainKind::Intercity => TrainType {
                kind: self,
                name: "Intercity",
                prefix: "IC",
                vmax_kmh: 200.0,
                zugart: Zugart::O,
                traction: Traction::Passenger {
                    force_kn: 300.0,
                    power_kw: 6_400.0,
                    inertia_t: 664.0,
                    resistance: [5.61, 1.93, 14.63],
                },
                service_brake: 0.5,
                emergency_brake: 0.9,
                body: Body::Fixed {
                    description: "BR 101 (19,10 m) + 11 coches de 26,40 m",
                    length: 309.5,
                    mass_t: 604.0,
                    axles: 48,
                },
            },
            TrainKind::Alvia => TrainType {
                kind: self,
                name: "Alvia S-130",
                prefix: "AV",
                vmax_kmh: 250.0,
                zugart: Zugart::O,
                traction: Traction::Passenger {
                    force_kn: 220.0,
                    power_kw: 4_800.0,
                    inertia_t: 343.0,
                    resistance: [1.8, 3.19, 4.85],
                },
                service_brake: 0.5,
                emergency_brake: 1.0,
                body: Body::Fixed {
                    description: "2 cabezas tractoras de 20,75 m + 11 coches Talgo VII",
                    length: 184.2,
                    mass_t: 312.0,
                    axles: 20,
                },
            },
            TrainKind::Regional => TrainType {
                kind: self,
                name: "Regional FLIRT 160",
                prefix: "RE",
                vmax_kmh: 160.0,
                zugart: Zugart::O,
                traction: Traction::Passenger {
                    force_kn: 200.0,
                    power_kw: 2_600.0,
                    inertia_t: 165.0,
                    resistance: [2.4, 0.0, 4.9],
                },
                service_brake: 0.6,
                emergency_brake: 1.0,
                body: Body::Fixed {
                    description: "Stadler FLIRT 160, 4 coches",
                    length: 80.7,
                    // Estimada: su m* (165 t) entre 1,1, como en los otros viajeros; la ficha de Stadler
                    // no da la masa.
                    mass_t: 150.0,
                    axles: 10,
                },
            },
            TrainKind::Avant => high_speed(
                self,
                "Avant S-114",
                "AVT",
                250.0,
                (140.0, 4_000.0, 225.0, [2.3, 2.0, 4.5]),
                ("Alstom S-114, 4 coches", 107.9, 16),
            ),
            TrainKind::Ave100 => high_speed(
                self,
                "AVE S-100",
                "AVE",
                300.0,
                (220.0, 8_800.0, 421.5, [4.2, 3.8, 7.5]),
                ("Alstom S-100, 2 cabezas + 8 remolques", 200.15, 26),
            ),
            TrainKind::Ave112 => high_speed(
                self,
                "AVE S-112",
                "AVE",
                330.0,
                (200.0, 8_000.0, 322.0, [3.2, 2.9, 6.5]),
                ("Talgo S-112, 2 cabezas + 12 coches", 200.0, 21),
            ),
            TrainKind::Ave103 => high_speed(
                self,
                "AVE S-103",
                "AVE",
                350.0,
                (283.0, 8_800.0, 425.0, [4.3, 3.8, 7.0]),
                ("Siemens Velaro E S-103, 8 coches", 200.0, 32),
            ),
            TrainKind::Ave106 => high_speed(
                self,
                "AVE S-106",
                "AVE",
                300.0,
                // El esfuerzo de arranque no consta en ninguna fuente: se supone el que da 0,7 m/s².
                (230.0, 8_800.0, 325.0, [3.3, 2.9, 6.2]),
                ("Talgo Avril S-106, 2 cabezas + 12 coches", 201.8, 21),
            ),
            TrainKind::Iryo => high_speed(
                self,
                "iryo S-109",
                "IRY",
                300.0,
                (370.0, 9_800.0, 500.0, [5.0, 4.5, 6.0]),
                ("Frecciarossa 1000 S-109, 8 coches", 202.0, 32),
            ),
            TrainKind::Ouigo => high_speed(
                self,
                "Ouigo Euroduplex",
                "OUI",
                320.0,
                // El esfuerzo de arranque no consta en ninguna fuente: se supone el que da 0,6 m/s².
                (270.0, 9_280.0, 399.0, [4.0, 3.6, 8.0]),
                (
                    "Alstom Avelia Euroduplex, 2 cabezas + 8 remolques",
                    200.19,
                    26,
                ),
            ),
            TrainKind::Ice3 => high_speed(
                self,
                "ICE 3 (BR 407)",
                "ICE",
                320.0,
                (300.0, 8_000.0, 454.0, [4.5, 4.1, 7.0]),
                ("Siemens Velaro D, 8 coches", 200.0, 32),
            ),
            TrainKind::Ice4 => high_speed(
                self,
                "ICE 4 (BR 412)",
                "ICE",
                250.0,
                // El esfuerzo de arranque no consta en ninguna fuente: se supone el que da 0,53 m/s².
                (480.0, 9_900.0, 820.0, [8.2, 7.4, 11.5]),
                ("Siemens ICE 4, 12 coches", 346.0, 48),
            ),
            TrainKind::Tanks => freight(
                self,
                "Mercancías cisternas",
                "CIS",
                Zugart::U,
                0.3,
                0.5,
                Wagon {
                    plural: "cisternas Zacns 95 m³",
                    length: 16.88,
                    mass_t: 90.0,
                    axles: 4,
                },
            ),
            TrainKind::Containers => freight(
                self,
                "Mercancías contenedores",
                "CON",
                Zugart::M,
                0.3,
                0.5,
                Wagon {
                    plural: "vagones Sgns 60′",
                    length: 19.64,
                    mass_t: 60.0,
                    axles: 4,
                },
            ),
            TrainKind::Coal => freight(
                self,
                "Mercancías carbón",
                "CAR",
                Zugart::U,
                0.3,
                0.5,
                Wagon {
                    plural: "tolvas Falns",
                    length: 12.54,
                    mass_t: 90.0,
                    axles: 4,
                },
            ),
            TrainKind::Coils => freight(
                self,
                "Mercancías bobinas",
                "BOB",
                Zugart::U,
                0.3,
                0.5,
                Wagon {
                    plural: "vagones Shimmns",
                    length: 12.04,
                    mass_t: 88.0,
                    axles: 4,
                },
            ),
            TrainKind::Cars => freight(
                self,
                "Mercancías automóviles",
                "AUT",
                Zugart::M,
                0.3,
                0.5,
                Wagon {
                    plural: "portacoches Laaers",
                    length: 31.0,
                    mass_t: 45.0,
                    axles: 4,
                },
            ),
        }
    }
}

/// La resistencia al avance de un mercancías, en N/kN: `1,6 + 0,0002 · v²` con v en km/h.
fn running_resistance(v_kmh: f64) -> f64 {
    1.6 + 0.0002 * v_kmh * v_kmh
}

/// El esfuerzo de tracción de la Vectron, en N: `min(F₀, P / v)`.
fn vectron_force(v: Mps) -> f64 {
    VECTRON_FORCE_N.min(VECTRON_POWER_W / v)
}

/// La masa total, en t, que una Vectron puede arrancar (A) y mantener a 100 km/h (B) en una
/// pendiente de `grade` ‰.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrailingLoad {
    pub starting_t: f64,
    pub sustaining_t: f64,
}

impl TrailingLoad {
    /// La carga remolcada máxima: `min(A, B) − 87 t`.
    pub fn max_t(&self) -> f64 {
        self.starting_t.min(self.sustaining_t) - VECTRON_MASS_T
    }
}

pub fn trailing_load(grade: Grade) -> TrailingLoad {
    let i = grade.per_mille() / 1000.0;
    let starting_kg = VECTRON_FORCE_N / (G * (i + 0.004) + ROTATING_MASS * 0.02);
    let v = mps(SUSTAINED_KMH);
    let sustaining_kg = vectron_force(v) / (G * (i + running_resistance(SUSTAINED_KMH) / 1000.0));
    TrailingLoad {
        starting_t: starting_kg / 1000.0,
        sustaining_t: sustaining_kg / 1000.0,
    }
}

/// Lo que fija el número de vagones de un mercancías.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WagonLimit {
    /// La carga que puede mantener o arrancar la Vectron.
    Load,
    /// Los 740 m de longitud máxima.
    Length,
}

/// Cuántos vagones lleva un mercancías: `min(⌊carga / masa⌋, ⌊(740 − 18,98) / longitud⌋)`, al
/// menos 1 (TRN-04), y qué lo limita.
pub fn wagon_count(wagon: &Wagon, grade: Grade) -> (u32, WagonLimit) {
    let by_load = (trailing_load(grade).max_t() / wagon.mass_t)
        .floor()
        .max(0.0) as u32;
    let by_length = ((MAX_TRAIN_LENGTH - VECTRON_LENGTH) / wagon.length).floor() as u32;
    let (n, limit) = if by_load <= by_length {
        (by_load, WagonLimit::Load)
    } else {
        (by_length, WagonLimit::Length)
    };
    (n.max(1), limit)
}

/// Un tren compuesto: lo que se registra al expedirlo.
#[derive(Clone, Debug, PartialEq)]
pub struct Consist {
    pub description: String,
    pub wagons: u32,
    pub length: Meters,
    /// La masa total, en t.
    pub mass_t: f64,
    pub axles: u32,
}

impl Consist {
    /// La composición para el registro: «Vectron AC + 25 tolvas Falns, 332,5 m, 2337 t».
    pub fn summary(&self) -> String {
        let length = format!("{} m", format_km(self.length * 1000.0));
        format!("{}, {length}, {:.0} t", self.description, self.mass_t)
    }
}

/// Compone un tren del tipo `kind` con la pendiente determinante vigente (TRN-04).
pub fn consist(kind: TrainKind, grade: Grade) -> Consist {
    match kind.spec().body {
        Body::Fixed {
            description,
            length,
            mass_t,
            axles,
        } => Consist {
            description: description.to_string(),
            wagons: 0,
            length,
            mass_t,
            axles,
        },
        Body::Wagons(wagon) => {
            let (n, _) = wagon_count(&wagon, grade);
            Consist {
                description: format!("Vectron AC + {n} {}", wagon.plural),
                wagons: n,
                length: VECTRON_LENGTH + f64::from(n) * wagon.length,
                mass_t: VECTRON_MASS_T + f64::from(n) * wagon.mass_t,
                axles: VECTRON_AXLES + n * wagon.axles,
            }
        }
    }
}

/// La velocidad máxima efectiva: `min(vtipo, vZugart, 160)` (PZB-09).
pub fn effective_vmax(t: &TrainType) -> Mps {
    mps(t.vmax_kmh.min(t.zugart.vmax_kmh()).min(LINE_VMAX_KMH))
}

/// La aceleración a la velocidad `v`: la tracción menos la resistencia al avance, nunca
/// negativa; el perfil es llano.
pub fn acceleration(t: &TrainType, consist: &Consist, v: Mps) -> f64 {
    acceleration_on(t, consist, v, 0.0)
}

/// La aceleración a la velocidad `v` en una pendiente `slope` en el sentido de la marcha, en
/// tanto por uno y positiva si sube (ETC-07): la de la vía llana, nunca negativa, menos lo que
/// frena la gravedad. En una rampa larga puede ser negativa: el tren pierde velocidad.
pub fn acceleration_on(t: &TrainType, consist: &Consist, v: Mps, slope: f64) -> f64 {
    let (flat, gravity_share) = match t.traction {
        Traction::Passenger {
            force_kn,
            power_kw,
            inertia_t,
            resistance: [a, b, c],
        } => {
            let hundreds = kmh(v) / 100.0;
            let resistance_kn = a + b * hundreds + c * hundreds * hundreds;
            (
                (force_kn.min(power_kw / v) - resistance_kn) / inertia_t,
                consist.mass_t / inertia_t,
            )
        }
        Traction::Locomotive => {
            let mass_kg = consist.mass_t * 1000.0;
            (
                vectron_force(v) / (mass_kg * ROTATING_MASS)
                    - running_resistance(kmh(v)) * G / 1000.0,
                1.0 / ROTATING_MASS,
            )
        }
    };
    flat.max(0.0) - G * slope * gravity_share
}

/// El tiempo de 0 a la velocidad máxima `vmax` (la efectiva de su tipo en la línea), en s, o
/// `None` si no la alcanza en una hora.
pub fn time_to_vmax(t: &TrainType, consist: &Consist, vmax: Mps) -> Option<f64> {
    const STEP: f64 = 0.1;
    std::iter::successors(Some((0.0_f64, 0.0_f64)), |&(time, v)| {
        Some((
            time + STEP,
            (v + acceleration(t, consist, v) * STEP).min(vmax),
        ))
    })
    .take_while(|&(time, _)| time <= 3_600.0)
    .find(|&(_, v)| v >= vmax)
    .map(|(time, _)| time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::line::PROFILE_MIN_GRADE;
    use crate::domain::profile::STEEPEST_PER_MILLE;

    fn close(a: f64, b: f64, tolerance: f64) -> bool {
        (a - b).abs() <= tolerance
    }

    #[test]
    fn etc_07_a_slope_takes_traction_away_on_a_climb_and_gives_it_on_a_descent() {
        let t = TrainKind::Ave103.spec();
        let c = consist(TrainKind::Ave103, Grade::default());
        let v = mps(300.0);
        let flat = acceleration(&t, &c, v);
        assert_eq!(acceleration_on(&t, &c, v, 0.0), flat);
        // A 25 ‰ el S-103 no mantiene los 300 km/h: pierde velocidad.
        assert!(acceleration_on(&t, &c, v, 0.025) < 0.0);
        assert!(acceleration_on(&t, &c, v, -0.025) > flat + 0.15);
        // La rampa pesa lo mismo con la masa completa que con la de inercia.
        let drop = flat - acceleration_on(&t, &c, v, 0.01);
        assert!(close(drop, G * 0.01 * 425.0 / 467.5, 1e-9), "{drop}");
    }

    #[test]
    fn trn_14_a_freight_train_climbs_the_steepest_profile_unless_made_up_for_a_flat_line() {
        let climbs = |grade: Grade| {
            TrainKind::CONVENTIONAL_LINE.into_iter().all(|kind| {
                let c = consist(kind, grade);
                let slope = STEEPEST_PER_MILLE / 1000.0;
                acceleration_on(&kind.spec(), &c, mps(10.0), slope) > 0.0
            })
        };
        Grade::ALL.into_iter().for_each(|grade| {
            assert_eq!(climbs(grade), grade >= PROFILE_MIN_GRADE, "{grade}");
        });
    }

    #[test]
    fn etc_07_the_brakes_gain_with_a_climb_and_lose_with_a_descent_but_never_vanish() {
        let t = TrainKind::Ave103.spec();
        assert!(close(t.on_slope(0.03).service_brake, 0.6 + G * 0.03, 1e-9));
        assert!(close(t.on_slope(-0.03).service_brake, 0.6 - G * 0.03, 1e-9));
        assert!(close(
            t.on_slope(-0.03).emergency_brake,
            1.0 - G * 0.03,
            1e-9
        ));
        assert_eq!(t.on_slope(-0.2).service_brake, MIN_BRAKE);
        assert_eq!(t.on_slope(0.0), t);
    }

    #[test]
    fn grades_round_trip_through_their_value_in_per_mille() {
        Grade::ALL.into_iter().for_each(|g| {
            assert_eq!(Grade::try_from(g.per_mille()), Ok(g), "{g:?}");
        });
        assert_eq!(Grade::try_from(7.0), Err(UnknownGrade(7.0)));
        assert_eq!(
            UnknownGrade(7.0).to_string(),
            "la pendiente de 7 ‰ no está entre las que se pueden elegir"
        );
        assert_eq!(
            Grade::ALL.map(|g| g.to_string()),
            ["0 ‰", "2,5 ‰", "5 ‰", "10 ‰", "12,5 ‰", "15 ‰"]
        );
        assert_eq!(Grade::default(), Grade::Five);
    }

    #[test]
    fn the_maximum_trailing_load_of_a_vectron_on_5_per_mille() {
        let load = trailing_load(Grade::default());
        // La captura: arrancar 2836 t y mantener 100 km/h 2303 t de carga remolcada.
        assert!(
            close(load.starting_t - VECTRON_MASS_T, 2_836.0, 1.0),
            "{load:?}"
        );
        assert!(
            close(load.sustaining_t - VECTRON_MASS_T, 2_303.0, 1.0),
            "{load:?}"
        );
        assert!(close(load.max_t(), 2_303.0, 1.0));
    }

    #[test]
    fn trn_04_freight_consists_on_5_per_mille() {
        [
            (TrainKind::Tanks, 25, WagonLimit::Load, 441.0, 2_337.0),
            (
                TrainKind::Containers,
                36,
                WagonLimit::Length,
                726.0,
                2_247.0,
            ),
            (TrainKind::Coal, 25, WagonLimit::Load, 332.5, 2_337.0),
            (TrainKind::Coils, 26, WagonLimit::Load, 332.0, 2_375.0),
            (TrainKind::Cars, 23, WagonLimit::Length, 732.0, 1_122.0),
        ]
        .into_iter()
        .for_each(|(kind, wagons, limit, length, mass)| {
            let Body::Wagons(wagon) = kind.spec().body else {
                panic!("{kind:?} no es un mercancías");
            };
            assert_eq!(
                wagon_count(&wagon, Grade::default()),
                (wagons, limit),
                "{kind:?}"
            );
            let c = consist(kind, Grade::default());
            assert_eq!(c.wagons, wagons, "{kind:?}");
            assert!(close(c.length, length, 0.05), "{kind:?}: {}", c.length);
            assert_eq!(c.mass_t, mass, "{kind:?}");
            assert_eq!(c.axles, 4 + 4 * wagons, "{kind:?}");
        });
    }

    #[test]
    fn trn_04_a_steeper_grade_means_fewer_wagons_but_at_least_one() {
        let Body::Wagons(coal) = TrainKind::Coal.spec().body else {
            panic!("el carbón es un mercancías");
        };
        let counts: Vec<u32> = Grade::ALL.map(|g| wagon_count(&coal, g).0).to_vec();
        assert!(counts.windows(2).all(|w| w[0] >= w[1]), "{counts:?}");
        let heavy = Wagon {
            mass_t: 10_000.0,
            ..coal
        };
        assert_eq!(wagon_count(&heavy, Grade::Fifteen), (1, WagonLimit::Load));
    }

    #[test]
    fn passenger_consists_are_fixed() {
        let ic = consist(TrainKind::Intercity, Grade::default());
        assert_eq!(
            ic.summary(),
            "BR 101 (19,10 m) + 11 coches de 26,40 m, 309,5 m, 604 t"
        );
        assert_eq!(ic.axles, 48);
        let re = consist(TrainKind::Regional, Grade::Fifteen);
        assert_eq!(re.summary(), "Stadler FLIRT 160, 4 coches, 80,7 m, 150 t");
        assert_eq!(
            consist(TrainKind::Coal, Grade::default()).summary(),
            "Vectron AC + 25 tolvas Falns, 332,5 m, 2337 t"
        );
    }

    #[test]
    fn pzb_09_the_effective_maximum_speed_is_the_lowest_of_type_zugart_and_line() {
        [
            (TrainKind::Intercity, 160.0),
            (TrainKind::Alvia, 160.0),
            (TrainKind::Regional, 160.0),
            (TrainKind::Tanks, 100.0),
            (TrainKind::Containers, 100.0),
            (TrainKind::Coal, 100.0),
            (TrainKind::Coils, 100.0),
            (TrainKind::Cars, 100.0),
        ]
        .into_iter()
        .for_each(|(kind, v)| {
            assert!(
                close(kmh(effective_vmax(&kind.spec())), v, 1e-9),
                "{kind:?}"
            )
        });
    }

    #[test]
    fn each_zugart_has_its_curves() {
        assert_eq!(
            [Zugart::O, Zugart::M, Zugart::U].map(|z| (
                z.to_string(),
                z.vmax_kmh(),
                z.curve_1000().seconds,
                z.curve_500().to
            )),
            [
                (String::from("O"), 165.0, 23.0, 45.0),
                (String::from("M"), 125.0, 29.0, 35.0),
                (String::from("U"), 105.0, 38.0, 25.0)
            ]
        );
        assert_eq!(
            TrainKind::ALL.map(|k| k.spec().prefix),
            [
                "IC", "AV", "RE", "CIS", "CON", "CAR", "BOB", "AUT", "AVT", "AVE", "AVE", "AVE",
                "AVE", "IRY", "OUI", "ICE", "ICE"
            ]
        );
        assert_eq!(
            TrainKind::ALL.map(TrainKind::family),
            [
                Family::Passenger,
                Family::Passenger,
                Family::Passenger,
                Family::Freight,
                Family::Freight,
                Family::Freight,
                Family::Freight,
                Family::Freight,
                Family::Passenger,
                Family::Passenger,
                Family::Passenger,
                Family::Passenger,
                Family::Passenger,
                Family::Passenger,
                Family::Passenger,
                Family::Passenger,
                Family::Passenger,
            ]
        );
    }

    #[test]
    fn passenger_traction_falls_with_speed_as_power_and_drag_take_over() {
        // Arrancando, a 80 km/h y a 160 km/h, en m/s².
        [
            (TrainKind::Intercity, [0.44, 0.41, 0.15]),
            (TrainKind::Alvia, [0.64, 0.61, 0.26]),
            (TrainKind::Regional, [1.20, 0.68, 0.26]),
        ]
        .into_iter()
        .for_each(|(kind, expected)| {
            let c = consist(kind, Grade::default());
            let found = [0.0, 80.0, 160.0].map(|v| acceleration(&kind.spec(), &c, mps(v)));
            assert!(
                found.iter().zip(expected).all(|(a, e)| close(*a, e, 0.01)),
                "{kind:?}: {found:?}"
            );
        });
    }

    #[test]
    fn the_family_serializes_as_its_lowercase_code() {
        // El contrato del JSON: la página elige la silueta por este texto.
        [
            (Family::Passenger, r#""passenger""#),
            (Family::Freight, r#""freight""#),
        ]
        .into_iter()
        .for_each(|(family, json)| {
            assert_eq!(serde_json::to_string(&family).expect("serializa"), json);
        });
    }

    #[test]
    fn brakes_are_within_the_typical_values_of_real_trains() {
        TrainKind::ALL.into_iter().for_each(|kind| {
            let spec = kind.spec();
            let (service, emergency) = match kind.family() {
                Family::Freight => (0.25..=0.30, 0.40..=0.50),
                Family::Passenger => (0.40..=0.60, 0.60..=1.00),
            };
            assert!(service.contains(&spec.service_brake), "{kind:?}");
            assert!(emergency.contains(&spec.emergency_brake), "{kind:?}");
        });
    }

    #[test]
    fn freight_traction_falls_with_speed_and_is_never_negative() {
        let coal = TrainKind::Coal.spec();
        let c = consist(TrainKind::Coal, Grade::default());
        let start = acceleration(&coal, &c, 0.0);
        assert!(close(start, 0.11, 0.01), "{start}");
        assert!(acceleration(&coal, &c, mps(100.0)) < start);
        let heavy = Consist {
            mass_t: 100_000.0,
            ..c
        };
        assert_eq!(acceleration(&coal, &heavy, mps(100.0)), 0.0);
    }

    #[test]
    fn time_from_zero_to_the_maximum_speed() {
        // Intercity 2 min 25 s, Alvia 1 min 34 s, FLIRT 1 min 17 s, carbón 5 min 07 s.
        [
            (TrainKind::Intercity, 145.0),
            (TrainKind::Alvia, 94.0),
            (TrainKind::Regional, 77.0),
            (TrainKind::Coal, 307.0),
        ]
        .into_iter()
        .for_each(|(kind, seconds)| {
            let spec = kind.spec();
            let t = time_to_vmax(
                &spec,
                &consist(kind, Grade::default()),
                effective_vmax(&spec),
            );
            assert!(t.is_some_and(|t| close(t, seconds, 2.0)), "{kind:?}: {t:?}")
        });
        let coal = TrainKind::Coal.spec();
        let heavy = Consist {
            mass_t: 100_000.0,
            ..consist(TrainKind::Coal, Grade::default())
        };
        assert_eq!(time_to_vmax(&coal, &heavy, effective_vmax(&coal)), None);
    }
}
