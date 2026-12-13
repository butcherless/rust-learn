//! Los viajes que da `GET /trains` (IMP-14): por cada tren en la línea, su recorrido, sus
//! cantones visitados y por visitar (TRN-08) y su ETA (TRN-09), calculados con su última
//! instrumentación. Es capa de simulador: un CTC no sabe tanto.

use jiff::{SignedDuration, Timestamp};
use serde::Serialize;

use super::{StationRef, station_ref};
use crate::domain::interlocking::{CtcState, TrainRecord};
use crate::domain::itinerary::free_running_seconds;
use crate::domain::line::{CantonId, Line, Track};
use crate::domain::rolling_stock::TrainKind;
use crate::domain::train::Body;
use crate::domain::train_id::TrainNumber;
use crate::domain::units::{Meters, format_km, kmh};
use crate::domain::world::World;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Trip {
    pub number: TrainNumber,
    pub label: String,
    pub kind: TrainKind,
    pub track: Track,
    pub destination: Option<StationRef>,
    /// La hora UTC de la instrumentación con la que se calcula todo, y su edad en s.
    pub time: String,
    pub age: f64,
    pub status: String,
    pub kmh: f64,
    pub pk: String,
    pub travelled_m: Meters,
    pub remaining_m: Meters,
    /// El cantón de su cabeza.
    pub current: Option<CantonRef>,
    pub visited: Vec<CantonRef>,
    pub pending: Vec<CantonRef>,
    /// La hora UTC estimada de llegada y los segundos simulados que faltan desde `time`.
    pub eta: Option<String>,
    pub eta_s: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CantonRef {
    /// El índice que usan las órdenes.
    pub id: CantonId,
    pub name: String,
}

/// Una hora UTC con segundos: `2026-12-07T05:00:00Z`.
fn utc(at: Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn cantons(line: &Line, ids: &[CantonId]) -> Vec<CantonRef> {
    ids.iter()
        .map(|&id| CantonRef {
            id,
            name: line.canton_name(id),
        })
        .collect()
}

/// La hora estimada de llegada (TRN-09) de un tren cuya instrumentación es de `at`, y los
/// segundos que faltan desde entonces. `None` si no puede moverse.
pub(super) fn arrival(
    line: &Line,
    record: &TrainRecord,
    body: &Body,
    at: Timestamp,
) -> Option<(Timestamp, f64)> {
    let remaining = body.itinerary.remaining(body.head);
    let spec = record.kind.spec();
    let seconds =
        free_running_seconds(&spec, &record.consist, body.v, remaining, line.vmax(&spec))?;
    let eta = at
        .checked_add(SignedDuration::try_from_secs_f64(seconds).ok()?)
        .ok()?;
    Some((eta, seconds))
}

fn trip(line: &Line, record: &TrainRecord, body: &Body, at: Timestamp, now: Timestamp) -> Trip {
    let remaining = body.itinerary.remaining(body.head);
    let arrival = arrival(line, record, body, at);
    let visited = cantons(line, body.itinerary.visited());
    Trip {
        number: record.number,
        label: record.label(),
        kind: record.kind,
        track: record.track,
        destination: line.terminus(record.track).map(station_ref),
        time: utc(at),
        age: (now.duration_since(at).as_secs_f64().max(0.0) * 10.0).round() / 10.0,
        status: body.status.text(body.v == 0.0),
        kmh: kmh(body.v).round(),
        pk: format_km(body.head),
        travelled_m: body.itinerary.travelled(body.head).round(),
        remaining_m: remaining.round(),
        current: visited.last().cloned(),
        visited,
        pending: cantons(line, body.itinerary.pending()),
        eta: arrival.map(|(eta, _)| utc(eta)),
        eta_s: arrival.map(|(_, s)| s.round()),
    }
}

/// Los viajes de los trenes en la línea, por número; un tren del que aún no hay instrumentación
/// no sale.
pub fn trips(line: &Line, ctc: &CtcState, world: &World, now: Timestamp) -> Vec<Trip> {
    ctc.trains
        .iter()
        .filter_map(|t| {
            world
                .body(t.record.number)
                .map(|(body, at)| trip(line, &t.record, body, at, now))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::post::OperatorCommand;
    use crate::fixtures::{shared_line, start};
    use crate::simulation::{Options, Simulation};

    #[test]
    fn imp_14_a_trip_tells_where_the_train_is_and_what_is_left() {
        let line = shared_line();
        let sim = Simulation::new(line.clone(), start(), Options::default()).operator(
            OperatorCommand::Dispatch {
                track: Track::V2,
                kind: TrainKind::Intercity,
            },
        );
        let trips_of = |sim: &Simulation| trips(&line, &sim.ctc(), sim.world(), sim.now());
        let first = trips_of(&sim).remove(0);
        assert_eq!(
            (first.label.as_str(), first.travelled_m, first.age),
            ("IC 102", 0.0, 0.0)
        );
        assert_eq!(first.destination.map(|s| s.code), Some("MPA"));
        assert_eq!(first.time, "2026-12-07T05:00:00Z");
        assert_eq!(
            first.current,
            Some(CantonRef {
                id: CantonId(227),
                name: String::from("LRC–SSJ C04"),
            })
        );
        assert_eq!((first.visited.len(), first.pending.len()), (1, 227));
        let later = trips_of(&sim.run(300.0)).remove(0);
        assert!(later.travelled_m > 5_000.0, "{}", later.travelled_m);
        let total = |t: &Trip| t.travelled_m + t.remaining_m;
        assert!((total(&later) - first.remaining_m).abs() <= 1.0);
        assert_eq!(later.visited.len() + later.pending.len(), 228);
        assert!(later.visited.len() > 1);
        assert_eq!(later.current, later.visited.last().cloned());
        assert!(later.eta_s.is_some_and(|s| s > 0.0));
        assert!(later.eta.is_some_and(|eta| eta > later.time));
    }
}
