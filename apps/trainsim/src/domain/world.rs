//! El mundo físico (COM-07, COM-11): los cuerpos de los trenes según su última instrumentación.
//! Es lo que ve el maquinista en marcha a la vista ([`World::tail_ahead`]) y quien detecta las
//! colisiones ([`World::update`]). El enclavamiento y el puesto nunca lo consultan.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use jiff::Timestamp;

use super::line::Track;
use super::log::LogEntry;
use super::train::Body;
use super::train_id::{TrainNumber, label, remember_departed};
use super::units::{Meters, format_km};

/// El texto con el que empieza la alarma de colisión, para buscarla en el registro.
pub const COLLISION: &str = "Colisión";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct World {
    bodies: BTreeMap<TrainNumber, (Body, Timestamp)>,
    collided: BTreeSet<(TrainNumber, TrainNumber)>,
    /// Los últimos trenes terminados: su instrumentación tardía ya no cuenta (IMP-16).
    departed: VecDeque<TrainNumber>,
}

/// La cabeza y la cola de un cuerpo llevadas a `now` con su velocidad.
fn extrapolate(body: &Body, at: Timestamp, now: Timestamp) -> (Meters, Meters) {
    let age = now.duration_since(at).as_secs_f64().max(0.0);
    let shift = body.track.direction() * body.v * age;
    (body.head + shift, body.tail + shift)
}

fn span(head: Meters, tail: Meters) -> (Meters, Meters) {
    (head.min(tail), head.max(tail))
}

impl World {
    pub fn new() -> World {
        World::default()
    }

    pub fn bodies(&self) -> impl Iterator<Item = &Body> {
        self.bodies.values().map(|(body, _)| body)
    }

    pub fn body(&self, number: TrainNumber) -> Option<(&Body, Timestamp)> {
        self.bodies.get(&number).map(|(body, at)| (body, *at))
    }

    /// Recibe la instrumentación de un tren; descarta la de un tren que ya ha terminado y la que
    /// es más antigua que la que tiene, y
    /// anota una colisión si su cuerpo se solapa con otro de la misma vía (TRN-06, COM-11).
    pub fn update(mut self, body: Body, at: Timestamp) -> (World, Vec<LogEntry>) {
        if self.departed.contains(&body.number)
            || self
                .bodies
                .get(&body.number)
                .is_some_and(|(_, known)| *known > at)
        {
            return (self, Vec::new());
        }
        let (low, high) = span(body.head, body.tail);
        let hits: Vec<(TrainNumber, String, Meters)> = self
            .bodies
            .values()
            // Un tren apartado está fuera de la vía general (TRN-10).
            .filter(|(other, _)| {
                other.number != body.number
                    && other.track == body.track
                    && !other.aside
                    && !body.aside
            })
            .filter_map(|(other, other_at)| {
                let (head, tail) = extrapolate(other, *other_at, at);
                let (o_low, o_high) = span(head, tail);
                (o_low < high && low < o_high).then(|| {
                    (
                        other.number,
                        label(other.kind, other.number),
                        low.max(o_low),
                    )
                })
            })
            .collect();
        let log = hits
            .into_iter()
            .filter_map(|(other, other_label, pk)| {
                let pair = (body.number.min(other), body.number.max(other));
                self.collided.insert(pair).then(|| {
                    LogEntry::error(
                        at,
                        format!(
                            "{COLLISION} entre {} y {other_label} en vía {}, PK {}",
                            label(body.kind, body.number),
                            body.track.number(),
                            format_km(pk)
                        ),
                    )
                })
            })
            .collect();
        self.bodies.insert(body.number, (body, at));
        (self, log)
    }

    /// El tren ha terminado su ciclo de vida.
    pub fn remove(mut self, number: TrainNumber) -> World {
        self.bodies.remove(&number);
        self.collided.retain(|&(a, b)| a != number && b != number);
        remember_departed(&mut self.departed, number);
        self
    }

    /// La cola más cercana por delante de `head` en la vía, de otro tren, llevada a `now`; si se
    /// solapan, la propia cabeza (COM-07).
    pub fn tail_ahead(
        &self,
        track: Track,
        head: Meters,
        exclude: TrainNumber,
        now: Timestamp,
    ) -> Option<Meters> {
        let dir = track.direction();
        self.bodies
            .values()
            .filter(|(other, _)| other.number != exclude && other.track == track && !other.aside)
            .map(|(other, at)| extrapolate(other, *at, now))
            .filter(|(other_head, _)| (other_head - head) * dir > 0.0)
            .map(|(_, tail)| {
                if (tail - head) * dir < 0.0 {
                    head
                } else {
                    tail
                }
            })
            .min_by(|a, b| ((a - head) * dir).total_cmp(&((b - head) * dir)))
    }

    /// Los metros libres entre la cola de `ahead` y la cabeza de `behind`, que van por la misma
    /// vía, llevadas ambas a `now`; 0 si se solapan. `None` si falta alguno de los dos.
    pub fn gap(&self, ahead: TrainNumber, behind: TrainNumber, now: Timestamp) -> Option<Meters> {
        let (front, front_at) = self.body(ahead)?;
        let (back, back_at) = self.body(behind)?;
        let (_, tail) = extrapolate(front, front_at, now);
        let (head, _) = extrapolate(back, back_at, now);
        Some(((tail - head) * front.track.direction()).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::itinerary::Itinerary;
    use crate::domain::line::CantonId;
    use crate::domain::rolling_stock::TrainKind;
    use crate::domain::train::DrivingStatus;
    use crate::domain::train_id::DEPARTED_KEPT;
    use crate::fixtures::line;
    use jiff::SignedDuration;

    fn body(number: u32, track: Track, head: Meters, v: f64) -> Body {
        Body {
            number: TrainNumber(number),
            kind: TrainKind::Regional,
            track,
            head,
            tail: head - track.direction() * 80.7,
            v,
            status: DrivingStatus::Ks1,
            pzb: String::from("O"),
            itinerary: Itinerary::plan(&line(), track, CantonId(0), head),
            aside: false,
            siding_track: None,
        }
    }

    fn t(seconds: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH
            .checked_add(SignedDuration::from_secs(seconds))
            .expect("hora válida")
    }

    #[test]
    fn com_07_the_driver_sees_the_nearest_tail_ahead_on_his_track() {
        let (world, _) = World::new().update(body(101, Track::V1, 5_000.0, 0.0), t(0));
        let (world, _) = world.update(body(103, Track::V1, 3_000.0, 10.0), t(0));
        let (world, _) = world.update(body(102, Track::V2, 4_000.0, 0.0), t(0));
        let tail = world.tail_ahead(Track::V1, 1_000.0, TrainNumber(105), t(0));
        assert_eq!(tail, Some(3_000.0 - 80.7));
        let later = world.tail_ahead(Track::V1, 1_000.0, TrainNumber(105), t(10));
        assert_eq!(
            later,
            Some(3_100.0 - 80.7),
            "llevada a la hora con su velocidad"
        );
        assert_eq!(
            world.tail_ahead(Track::V1, 6_000.0, TrainNumber(105), t(0)),
            None
        );
        assert_eq!(
            world.tail_ahead(Track::V1, 4_950.0, TrainNumber(103), t(0)),
            Some(4_950.0),
            "solapado: la cola está detrás de la cabeza"
        );
        assert_eq!(world.bodies().count(), 3);
        let world = world.remove(TrainNumber(101));
        assert_eq!(world.bodies().count(), 2);
        let (world, _) = world.update(body(101, Track::V1, 5_100.0, 0.0), t(1));
        assert_eq!(
            world.bodies().count(),
            2,
            "la instrumentación tardía no lo resucita"
        );
    }

    #[test]
    fn the_gap_is_the_free_distance_from_the_tail_ahead_to_the_head_behind() {
        let (world, _) = World::new().update(body(101, Track::V1, 5_000.0, 0.0), t(0));
        let (world, _) = world.update(body(103, Track::V1, 3_000.0, 10.0), t(0));
        let (world, _) = world.update(body(102, Track::V2, 4_000.0, 0.0), t(0));
        let (world, _) = world.update(body(104, Track::V2, 6_000.0, 10.0), t(0));
        [
            // (delante, detrás, hora, metros libres)
            (101, 103, 0, Some(5_000.0 - 80.7 - 3_000.0)),
            (101, 103, 10, Some(5_000.0 - 80.7 - 3_100.0)),
            (102, 104, 0, Some(6_000.0 - 4_000.0 - 80.7)),
            (102, 104, 10, Some(6_000.0 - 100.0 - 4_000.0 - 80.7)),
            (101, 103, 1_000, Some(0.0)),
            (101, 109, 0, None),
        ]
        .into_iter()
        .for_each(|(ahead, behind, at, expected)| {
            let gap = world.gap(TrainNumber(ahead), TrainNumber(behind), t(at));
            let case = format!("{ahead} delante de {behind} a los {at} s");
            match (gap, expected) {
                (Some(gap), Some(expected)) => {
                    assert!((gap - expected).abs() < 1e-9, "{case}: {gap}");
                }
                (gap, expected) => assert_eq!(gap, expected, "{case}"),
            }
        });
    }

    #[test]
    fn trn_06_overlapping_bodies_raise_one_collision_alarm() {
        let (world, _) = World::new().update(body(101, Track::V1, 5_000.0, 0.0), t(0));
        let (world, log) = world.update(body(103, Track::V1, 4_950.0, 5.0), t(1));
        assert_eq!(log.len(), 1);
        assert_eq!(
            log[0].text,
            "Colisión entre RE 103 y RE 101 en vía 1, PK 4,9"
        );
        let (world, log) = world.update(body(103, Track::V1, 4_960.0, 5.0), t(2));
        assert!(log.is_empty(), "una sola alarma por pareja");
        let (world, log) = world.update(body(103, Track::V1, 1_000.0, 5.0), t(1));
        assert!(log.is_empty(), "la instrumentación atrasada se descarta");
        assert_eq!(
            world.body(TrainNumber(103)).map(|(b, _)| b.head),
            Some(4_960.0)
        );
        let (_, log) = world.update(body(102, Track::V2, 4_950.0, 5.0), t(2));
        assert!(log.is_empty(), "otra vía");
    }

    #[test]
    fn trn_10_a_train_aside_is_neither_an_obstacle_nor_a_collision() {
        let aside = Body {
            aside: true,
            ..body(101, Track::V1, 1_000.0, 0.0)
        };
        let (world, _) = World::new().update(aside, t(0));
        let (world, log) = world.update(body(103, Track::V1, 1_000.0, 20.0), t(0));
        assert!(log.is_empty(), "{log:?}");
        assert_eq!(
            world.tail_ahead(Track::V1, 100.0, TrainNumber(105), t(0)),
            Some(1_000.0 - 80.7)
        );
        let alone = world.remove(TrainNumber(103));
        assert_eq!(
            alone.tail_ahead(Track::V1, 100.0, TrainNumber(105), t(0)),
            None
        );
    }

    #[test]
    fn imp_16_the_world_forgets_old_departures() {
        let kept = u32::try_from(DEPARTED_KEPT).expect("cabe");
        let mut world = World::new();
        world.collided.insert((TrainNumber(1), TrainNumber(500)));
        world.collided.insert((TrainNumber(500), TrainNumber(501)));
        let world = (1..=kept + 10).fold(world, |world, n| world.remove(TrainNumber(n)));
        assert_eq!(world.departed.len(), DEPARTED_KEPT);
        assert_eq!(world.departed.front(), Some(&TrainNumber(11)));
        assert_eq!(
            world.collided.iter().collect::<Vec<_>>(),
            [&(TrainNumber(500), TrainNumber(501))]
        );
    }
}
