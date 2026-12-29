//! El perfil de pendientes de una línea (especificación, GEO-13, TRN-14): una sucesión de rampas
//! uniformes entre puntos con altitud conocida. Es un dato fijo de la línea, a diferencia de la
//! rampa de escenario de [`super::slope`], que pone el operador.

use super::line::Track;
use super::units::Meters;

/// La mayor pendiente de un perfil, en ‰ (GEO-13): un mercancías compuesto para una pendiente
/// determinante de 2,5 ‰ sube hasta unos 8 ‰.
pub const STEEPEST_PER_MILLE: f64 = 7.5;

/// Una rampa uniforme entre dos puntos kilométricos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ramp {
    pub start: Meters,
    pub end: Meters,
    /// La altitud en `start`.
    pub from: Meters,
    /// La altitud en `end`.
    pub to: Meters,
}

impl Ramp {
    /// La pendiente en ‰, positiva si sube hacia los PK mayores.
    pub fn per_mille(&self) -> f64 {
        (self.to - self.from) / (self.end - self.start) * 1000.0
    }

    /// La pendiente en el sentido de la marcha de `track`, en tanto por uno.
    fn along(&self, track: Track) -> f64 {
        self.per_mille() / 1000.0 * track.direction()
    }
}

/// Las rampas de una línea en orden de PK, sin huecos; sin ninguna, la línea es llana.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile(Vec<Ramp>);

impl Profile {
    /// Une con rampas uniformes los puntos `(PK, altitud)`, en orden de PK.
    pub fn through(points: &[(Meters, Meters)]) -> Profile {
        Profile(
            points
                .windows(2)
                .map(|pair| Ramp {
                    start: pair[0].0,
                    end: pair[1].0,
                    from: pair[0].1,
                    to: pair[1].1,
                })
                .collect(),
        )
    }

    pub fn ramps(&self) -> &[Ramp] {
        &self.0
    }

    pub fn is_flat(&self) -> bool {
        self.0.is_empty()
    }

    /// Las rampas que tocan el intervalo abierto entre `low` y `high`.
    pub fn between(&self, low: Meters, high: Meters) -> impl Iterator<Item = &Ramp> {
        self.0.iter().filter(move |r| r.start < high && r.end > low)
    }

    /// La pendiente en `p` en el sentido de la marcha, en tanto por uno: 0 fuera del perfil.
    pub fn slope_at(&self, track: Track, p: Meters) -> f64 {
        self.0
            .iter()
            .find(|r| (r.start..=r.end).contains(&p))
            .map_or(0.0, |r| r.along(track))
    }

    /// La peor pendiente para frenar, la menor en el sentido de la marcha, entre `low` y `high`.
    pub fn worst_between(&self, track: Track, low: Meters, high: Meters) -> f64 {
        self.between(low, high)
            .map(|r| r.along(track))
            .reduce(f64::min)
            .unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geo_13_the_profile_gives_the_slope_in_the_direction_of_travel() {
        let profile = Profile::through(&[(0.0, 100.0), (1_000.0, 105.0), (3_000.0, 101.0)]);
        [
            (Track::V1, 500.0, 0.005),
            (Track::V2, 500.0, -0.005),
            (Track::V1, 2_000.0, -0.002),
            (Track::V2, 2_000.0, 0.002),
            (Track::V1, 4_000.0, 0.0),
        ]
        .into_iter()
        .for_each(|(track, p, slope)| {
            let found = profile.slope_at(track, p);
            assert!((found - slope).abs() < 1e-12, "{track:?} {p}: {found}");
        });
        assert_eq!(profile.worst_between(Track::V1, 0.0, 1_000.0), 0.005);
        assert_eq!(profile.worst_between(Track::V1, 0.0, 1_001.0), -0.002);
        assert!(Profile::default().is_flat());
        assert_eq!(
            Profile::default().worst_between(Track::V1, 0.0, 9_000.0),
            0.0
        );
    }
}
