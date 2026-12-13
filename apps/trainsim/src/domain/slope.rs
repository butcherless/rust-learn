//! La rampa de un tramo, que elige el operador como escenario (especificación, GEO-11, ETC-07).
//!
//! No es un perfil real de la línea: ninguna fuente consultada da altitudes ni dónde están las
//! rampas, solo que las características son de 25 y 30 ‰. Cada tramo tiene una pendiente
//! uniforme, `0` por omisión, que sube hacia las estaciones de PK mayor (positiva) o hacia las
//! de PK menor (negativa): para la vía 1 es una subida y para la vía 2, una bajada, o al revés.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::line::Track;

/// Una rampa que se puede elegir, en ‰: el signo es el sentido en que sube la vía.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(into = "i8", try_from = "i8")]
pub struct Slope(i8);

/// La mayor rampa que se puede elegir, en tanto por uno.
pub const STEEPEST: f64 = 0.030;

/// Los valores que se pueden elegir, en ‰, de mayor bajada a mayor subida.
pub const SLOPES_PER_MILLE: [i8; 13] = [-30, -25, -20, -15, -10, -5, 0, 5, 10, 15, 20, 25, 30];

/// Una rampa que no está entre las que se pueden elegir.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("la rampa de {0} ‰ no está entre las que se pueden elegir")]
pub struct UnknownSlope(pub i8);

impl Slope {
    pub const FLAT: Slope = Slope(0);

    /// Todas las rampas que se pueden elegir.
    pub fn all() -> impl Iterator<Item = Slope> {
        SLOPES_PER_MILLE.into_iter().map(Slope)
    }

    pub fn per_mille(self) -> i8 {
        self.0
    }

    pub fn is_flat(self) -> bool {
        self.0 == 0
    }

    /// La pendiente en el sentido de la marcha de `track`, en tanto por uno: positiva si el tren
    /// sube. La vía 1 va hacia los PK mayores y la vía 2, hacia los menores.
    pub fn along(self, track: Track) -> f64 {
        f64::from(self.0) / 1000.0 * track.direction()
    }
}

impl TryFrom<i8> for Slope {
    type Error = UnknownSlope;

    fn try_from(per_mille: i8) -> Result<Slope, UnknownSlope> {
        SLOPES_PER_MILLE
            .contains(&per_mille)
            .then_some(Slope(per_mille))
            .ok_or(UnknownSlope(per_mille))
    }
}

impl From<Slope> for i8 {
    fn from(slope: Slope) -> i8 {
        slope.0
    }
}

impl fmt::Display for Slope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ‰", self.0.unsigned_abs())
    }
}

/// Las rampas elegidas, por índice de tramo; los que no constan son llanos.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slopes(BTreeMap<usize, Slope>);

impl Slopes {
    pub fn get(&self, section: usize) -> Slope {
        self.0.get(&section).copied().unwrap_or(Slope::FLAT)
    }

    /// Las rampas con `slope` en `section`.
    pub fn with(mut self, section: usize, slope: Slope) -> Slopes {
        if slope.is_flat() {
            self.0.remove(&section);
        } else {
            self.0.insert(section, slope);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geo_11_only_the_listed_slopes_can_be_chosen() {
        assert_eq!(Slope::try_from(25), Ok(Slope(25)));
        assert_eq!(Slope::try_from(-30), Ok(Slope(-30)));
        assert_eq!(Slope::try_from(7), Err(UnknownSlope(7)));
        assert_eq!(Slope::try_from(35), Err(UnknownSlope(35)));
        assert_eq!(Slope::all().count(), 13);
        assert_eq!(serde_json::to_string(&Slope(-25)).unwrap(), "-25");
        assert!(serde_json::from_str::<Slope>("26").is_err());
    }

    #[test]
    fn geo_11_a_slope_climbs_on_one_track_and_descends_on_the_other() {
        let up = Slope::try_from(25).unwrap();
        assert_eq!(up.along(Track::V1), 0.025);
        assert_eq!(up.along(Track::V2), -0.025);
        assert_eq!(Slope::FLAT.along(Track::V2), 0.0);
        assert_eq!(up.to_string(), "25 ‰");
        assert_eq!(Slope(-10).to_string(), "10 ‰");
    }

    #[test]
    fn geo_11_a_flat_section_is_not_stored() {
        let slopes = Slopes::default().with(3, Slope(10));
        assert_eq!(slopes.get(3), Slope(10));
        assert_eq!(slopes.get(2), Slope::FLAT);
        assert_eq!(slopes.with(3, Slope::FLAT), Slopes::default());
    }
}
