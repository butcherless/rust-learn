//! El viaje de un tren (TRN-08): los cantones por los que va a pasar, en orden de marcha, y
//! cuáles ha visitado ya. Lo planifica el enclavamiento ([`Itinerary::plan`]) y lo avanza el
//! tren al entrar en cada cantón ([`Itinerary::reach`]). También da la distancia recorrida y la
//! que falta, y lo que tardaría en cubrirla con la vía libre ([`free_running_seconds`], TRN-09).

use std::sync::Arc;

use super::line::{CantonId, Line, Track};
use super::rolling_stock::{Consist, TrainType, acceleration};
use super::units::{Meters, Mps};

/// El paso con el que se calcula la aceleración de la ETA, en s.
const ETA_STEP: f64 = 1.0;
/// La ganancia de velocidad en un paso por debajo de la cual el tren ya no acelera, en m/s.
const NO_GAIN: Mps = 1e-6;

/// El estado de un cantón en el viaje de un tren.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CantonState {
    /// La cabeza ya ha entrado en él.
    Visited,
    Pending,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Itinerary {
    /// Compartida: la instrumentación copia el itinerario en cada iteración.
    cantons: Arc<[CantonId]>,
    /// Cuántos de los primeros están visitados.
    visited: usize,
    /// El PK de la cabeza al aparecer y el de la estación final.
    origin: Meters,
    destination: Meters,
    /// El signo del avance en su vía.
    direction: f64,
}

impl Itinerary {
    /// El viaje desde `from`, ya visitado, hasta el final de la vía en su sentido, con la cabeza
    /// en `origin`.
    pub fn plan(line: &Line, track: Track, from: CantonId, origin: Meters) -> Itinerary {
        let cantons: Arc<[CantonId]> =
            std::iter::successors(line.canton(from).map(|c| c.id), |&c| line.next(track, c))
                .collect();
        Itinerary {
            visited: cantons.len().min(1),
            cantons,
            origin,
            destination: line.terminus(track).map_or(origin, |s| s.pk),
            direction: track.direction(),
        }
    }

    /// Lo recorrido por la cabeza desde que apareció hasta `head`.
    pub fn travelled(&self, head: Meters) -> Meters {
        ((head - self.origin) * self.direction).max(0.0)
    }

    /// Lo que le falta a la cabeza desde `head` hasta la estación final.
    pub fn remaining(&self, head: Meters) -> Meters {
        ((self.destination - head) * self.direction).max(0.0)
    }

    /// La cabeza está en `canton`: quedan visitados él y los anteriores. Un cantón ya visitado o
    /// ajeno al viaje no cambia nada.
    pub fn reach(self, canton: CantonId) -> Itinerary {
        let reached = self
            .cantons
            .iter()
            .position(|&c| c == canton)
            .map_or(0, |i| i + 1);
        Itinerary {
            visited: self.visited.max(reached),
            ..self
        }
    }

    /// Los cantones ya visitados, en orden de marcha: el último es el de la cabeza.
    pub fn visited(&self) -> &[CantonId] {
        &self.cantons[..self.visited]
    }

    /// Los cantones por visitar, en orden de marcha.
    pub fn pending(&self) -> &[CantonId] {
        &self.cantons[self.visited..]
    }

    /// Todo el viaje con el estado de cada cantón.
    pub fn cantons(&self) -> impl Iterator<Item = (CantonId, CantonState)> {
        let visited = self.visited().iter().map(|&c| (c, CantonState::Visited));
        let pending = self.pending().iter().map(|&c| (c, CantonState::Pending));
        visited.chain(pending)
    }
}

/// Los segundos que tarda un tren a `v` en cubrir `distance` y detenerse al final con la vía
/// libre: acelera con su tracción hasta su velocidad máxima efectiva, la mantiene y frena con su
/// deceleración de servicio (TRN-09). `vmax` es la velocidad máxima efectiva de su tipo en la
/// línea. `None` si no puede moverse.
pub fn free_running_seconds(
    spec: &TrainType,
    consist: &Consist,
    v: Mps,
    distance: Meters,
    vmax: Mps,
) -> Option<f64> {
    if distance <= 0.0 {
        return Some(0.0);
    }
    let braking = |v: Mps| v * v / (2.0 * spec.service_brake);
    let v = v.clamp(0.0, vmax);
    // Ya está encima: solo le queda frenar hasta el final.
    if braking(v) >= distance {
        return Some(2.0 * distance / v);
    }
    let start = (0.0, v, 0.0);
    // (segundos, velocidad, recorrido) mientras acelera y no tiene que frenar.
    let (seconds, speed, covered) = std::iter::successors(Some(start), |&(t, v, d)| {
        let faster = (v + acceleration(spec, consist, v) * ETA_STEP).min(vmax);
        (d + braking(v) < distance && faster - v > NO_GAIN).then_some((
            t + ETA_STEP,
            faster,
            d + faster * ETA_STEP,
        ))
    })
    .last()
    .unwrap_or(start);
    // Lo que falta a velocidad constante (negativo si el último paso se ha pasado) y la frenada.
    (speed > 0.0).then(|| {
        seconds + (distance - covered - braking(speed)) / speed + speed / spec.service_brake
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::rolling_stock::{Grade, TrainKind, consist};
    use crate::fixtures::line;

    fn ids(range: impl Iterator<Item = usize>) -> Vec<CantonId> {
        range.map(CantonId).collect()
    }

    #[test]
    fn trn_08_the_trip_goes_from_the_first_canton_to_the_end_of_the_track() {
        let line = line();
        let last = line.cantons().len() - 1;
        [
            (Track::V1, 225, ids(225..=last)),
            (Track::V2, 2, ids((0..=2).rev())),
            (Track::V1, last + 1, Vec::new()),
        ]
        .into_iter()
        .for_each(|(track, from, expected)| {
            let trip = Itinerary::plan(&line, track, CantonId(from), 0.0);
            let planned: Vec<CantonId> = trip.cantons().map(|(c, _)| c).collect();
            assert_eq!(planned, expected, "{track:?} desde {from}");
            assert_eq!(trip.visited().len(), expected.len().min(1), "{from}");
        });
    }

    #[test]
    fn trn_08_cantons_are_visited_in_order_and_never_forgotten() {
        let trip = Itinerary::plan(&line(), Track::V2, CantonId(3), 8_000.0);
        let trip = trip.reach(CantonId(1));
        assert_eq!(trip.visited(), ids((1..=3).rev()));
        assert_eq!(trip.pending(), ids(0..1));
        // Uno ya visitado o de fuera del viaje no cambia nada.
        let same = trip.clone().reach(CantonId(3)).reach(CantonId(7));
        assert_eq!(same, trip);
        assert_eq!(
            trip.cantons().map(|(_, s)| s).collect::<Vec<_>>(),
            [
                CantonState::Visited,
                CantonState::Visited,
                CantonState::Visited,
                CantonState::Pending
            ]
        );
    }

    #[test]
    fn trn_09_distances_follow_the_head_in_the_direction_of_the_track() {
        let line = line();
        let end = line.end();
        [
            (Track::V1, 100.0, 5_100.0, 5_000.0, end - 5_100.0),
            (Track::V2, 8_000.0, 5_000.0, 3_000.0, 5_000.0),
        ]
        .into_iter()
        .for_each(|(track, origin, head, travelled, remaining)| {
            let trip = Itinerary::plan(&line, track, CantonId(3), origin);
            assert_eq!(trip.travelled(head), travelled, "{track:?}");
            assert_eq!(trip.remaining(head), remaining, "{track:?}");
        });
    }

    #[test]
    fn trn_09_the_free_running_time_includes_the_acceleration_and_the_braking() {
        let spec = TrainKind::Intercity.spec();
        let consist = consist(TrainKind::Intercity, Grade::default());
        let vmax = crate::fixtures::line().vmax(&spec);
        let b = spec.service_brake;
        let time = |v, distance| {
            free_running_seconds(&spec, &consist, v, distance, vmax).expect("puede moverse")
        };
        // A la velocidad máxima, distancia entre velocidad y la mitad de lo que dura la frenada.
        let far = time(vmax, 100.0 * vmax);
        assert!((far - (100.0 + vmax / (2.0 * b))).abs() < 1e-9, "{far}");
        assert_eq!(time(0.0, 0.0), 0.0);
        // Ya dentro de la distancia de frenado, frena de forma uniforme hasta el final.
        assert_eq!(time(vmax, 10.0 * vmax), 20.0);
        // Parado, tarda además lo que pide su tracción hasta 160 km/h (2 min 06 s).
        let standing = time(0.0, 100_000.0);
        assert!(
            standing > far - 100.0 + 100_000.0 / vmax + 30.0,
            "{standing}"
        );
        assert!(
            standing < 100_000.0 / vmax + vmax / (2.0 * b) + 126.0,
            "{standing}"
        );
        // Un trayecto en el que no llega a la máxima: más que ir siempre a ella y que
        // acelerar y frenar a `b`, que es más de lo que da la tracción.
        let short = time(0.0, 1_000.0);
        let ideal = 2.0 * (1_000.0 / b).sqrt();
        assert!(short > ideal && short < 1.2 * ideal, "{short} {ideal}");
    }
}
