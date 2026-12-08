//! El viaje de un tren (TRN-08): los cantones por los que va a pasar, en orden de marcha, y
//! cuáles ha visitado ya. Lo planifica el enclavamiento ([`Itinerary::plan`]) y lo avanza el
//! tren al entrar en cada cantón ([`Itinerary::reach`]).

use std::sync::Arc;

use super::line::{CantonId, Line, Track};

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
}

impl Itinerary {
    /// El viaje desde `from`, ya visitado, hasta el final de la vía en su sentido.
    pub fn plan(line: &Line, track: Track, from: CantonId) -> Itinerary {
        let cantons: Arc<[CantonId]> =
            std::iter::successors(line.canton(from).map(|c| c.id), |&c| line.next(track, c))
                .collect();
        Itinerary {
            visited: cantons.len().min(1),
            cantons,
        }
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

#[cfg(test)]
mod tests {
    use super::*;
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
            let trip = Itinerary::plan(&line, track, CantonId(from));
            let planned: Vec<CantonId> = trip.cantons().map(|(c, _)| c).collect();
            assert_eq!(planned, expected, "{track:?} desde {from}");
            assert_eq!(trip.visited().len(), expected.len().min(1), "{from}");
        });
    }

    #[test]
    fn trn_08_cantons_are_visited_in_order_and_never_forgotten() {
        let trip = Itinerary::plan(&line(), Track::V2, CantonId(3));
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
}
