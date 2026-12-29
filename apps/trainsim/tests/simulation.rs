//! Escenarios y propiedades de seguridad en el ejecutor determinista (IMP-06).

use std::sync::Arc;

use jiff::Timestamp;
use trainsim::domain::interlocking::SidingStage;
use trainsim::domain::line::{CantonId, CantonRule, ETCS_BRAKING_CANTON, Line, Protection, Track};
use trainsim::domain::post::{OperatorCommand, TrafficInterval};
use trainsim::domain::profile::{Profile, STEEPEST_PER_MILLE};
use trainsim::domain::radio::Order;
use trainsim::domain::rolling_stock::TrainKind;
use trainsim::domain::slope::Slope;
use trainsim::domain::train::DrivingStatus;
use trainsim::domain::train_id::TrainNumber;
use trainsim::domain::units::kmh;
use trainsim::domain::world::COLLISION;
use trainsim::simulation::{Options, STEP, Simulation};
use trainsim::view::trips;

fn start() -> Timestamp {
    "2026-12-07T05:00:00Z".parse().expect("hora válida")
}

fn full_line() -> Arc<Line> {
    Arc::new(Line::madrid_sevilla().expect("la línea de la especificación es válida"))
}

/// Madrid – Alcázar de San Juan: 148,1 km y 59 cantones, para que las propiedades corran
/// rápido.
fn short_line() -> Arc<Line> {
    let stations = full_line().stations()[..4].to_vec();
    Arc::new(Line::new("Madrid – Alcázar", stations).expect("línea válida"))
}

fn sim(line: Arc<Line>, options: Options) -> Simulation {
    Simulation::new(line, start(), options)
}

fn texts(sim: &Simulation) -> Vec<String> {
    sim.history().iter().map(|e| e.text.clone()).collect()
}

fn logged(sim: &Simulation, text: &str) -> bool {
    sim.history().iter().any(|e| e.text.contains(text))
}

#[test]
fn trn_08_the_trip_follows_a_train_from_its_dispatch_to_its_arrival() {
    let line = short_line();
    let total = line.cantons().len();
    let number = TrainNumber(101);
    let sim = sim(line, Options::default()).operator(OperatorCommand::Dispatch {
        track: Track::V1,
        kind: TrainKind::Regional,
    });
    let visited = |sim: &Simulation| sim.train(number).map(|t| t.itinerary.visited().len());
    assert_eq!(visited(&sim), Some(1));
    let sim = sim.run(600.0);
    let train = sim.train(number).expect("sigue en la línea");
    let done = train.itinerary.visited();
    assert!(done.len() > 1 && done.len() < total, "{}", done.len());
    assert_eq!(done.len() + train.itinerary.pending().len(), total);
    // El último visitado es el cantón de su cabeza según el describidor.
    assert_eq!(done.last().copied(), sim.ctc().trains[0].head_canton);
    let sim = sim.run_until_empty(2.0 * 3_600.0);
    assert!(visited(&sim).is_none() && logged(&sim, "ha llegado"));
}

#[test]
fn com_05_on_a_clear_line_a_departing_train_never_slows_down() {
    let number = TrainNumber(101);
    TrainKind::CONVENTIONAL_LINE.into_iter().for_each(|kind| {
        let start = dispatch(sim(short_line(), Options::default()), kind);
        // La velocidad cada segundo en los primeros 3 minutos, que pasan de la primera señal.
        let speeds: Vec<f64> = std::iter::successors(Some(start), |s| Some(s.clone().run(1.0)))
            .take(180)
            .map(|s| s.train(number).expect("sigue en la línea").v)
            .collect();
        let slowed = speeds.windows(2).position(|w| w[1] < w[0]);
        assert_eq!(slowed, None, "{kind:?}: frena a los {slowed:?} s");
    });
}

#[test]
fn trn_09_on_a_clear_line_the_eta_matches_the_arrival() {
    TrainKind::CONVENTIONAL_LINE.into_iter().for_each(|kind| {
        let line = short_line();
        let sim = sim(Arc::clone(&line), Options::default()).operator(OperatorCommand::Dispatch {
            track: Track::V1,
            kind,
        });
        let trip = trips(&line, &sim.ctc(), sim.world(), sim.now()).remove(0);
        let eta = trip.eta_s.expect("puede moverse");
        let departure = sim.now();
        let sim = sim.run_until_empty(4.0 * 3_600.0);
        let taken = sim.now().duration_since(departure).as_secs_f64();
        assert!(
            (taken - eta).abs() < 0.02 * taken,
            "{kind:?}: ETA {eta} s, tarda {taken} s"
        );
    });
}

#[test]
fn pzb_01_every_type_stops_at_a_red_signal_without_a_zwangsbremsung() {
    let line = short_line();
    let blocked = CantonId(6);
    TrainKind::CONVENTIONAL_LINE.into_iter().for_each(|kind| {
        let start =
            sim(Arc::clone(&line), Options::default()).operator(OperatorCommand::ToggleBlock {
                track: Track::V1,
                canton: blocked,
            });
        // Media hora: de sobra para que el mercancías más pesado llegue y se detenga.
        let sim = dispatch(start, kind).run(1_800.0);
        let train = sim.train(TrainNumber(101)).expect("sigue en la línea");
        assert_eq!(train.v, 0.0, "{kind:?}");
        assert!(train.head < line.cantons()[blocked.0].start, "{kind:?}");
        assert!(
            !logged(&sim, "Zwangsbremsung"),
            "{kind:?}: {:?}",
            texts(&sim)
        );
        assert_eq!(sim.overruns(), 0, "{kind:?}");
    });
}

#[test]
fn trn_10_every_type_goes_in_and_out_of_a_siding_without_a_zwangsbremsung() {
    let number = TrainNumber(101);
    TrainKind::CONVENTIONAL_LINE.into_iter().for_each(|kind| {
        // El apartadero está junto al cantón 19, que termina en el PK 51,2.
        let start = sim(short_line(), Options::default())
            .operator(OperatorCommand::Insert {
                track: Track::V1,
                canton: CantonId(16),
                kind,
            })
            .operator(OperatorCommand::TakeSiding { number });
        // Un cuarto de hora: de sobra para que el mercancías más pesado entre y, luego, salga.
        let parked = start.run(900.0);
        assert!(
            parked.train(number).is_some_and(|t| t.body().aside),
            "{kind:?}: {:?}",
            texts(&parked)
        );
        let out = parked
            .operator(OperatorCommand::LeaveSiding { number })
            .run(900.0);
        assert!(
            out.train(number).is_some_and(|t| t.tail() > 51_200.0),
            "{kind:?}: {:?}",
            texts(&out)
        );
        assert!(
            !logged(&out, "Zwangsbremsung"),
            "{kind:?}: {:?}",
            texts(&out)
        );
    });
}

#[test]
fn com_02_the_occupied_cantons_are_those_between_the_head_and_the_tail() {
    let line = short_line();
    // El mercancías más largo por una vía y el tren más corto por la otra.
    let start = dispatch(
        sim(Arc::clone(&line), Options::default()),
        TrainKind::Containers,
    )
    .operator(OperatorCommand::Dispatch {
        track: Track::V2,
        kind: TrainKind::Regional,
    });
    (0..3_000).fold(start, |sim, second| {
        let ctc = sim.ctc();
        Track::ALL.into_iter().for_each(|track| {
            let under: Vec<usize> = line
                .cantons()
                .iter()
                .filter(|c| {
                    sim.trains()
                        .filter(|t| t.track == track)
                        .any(|t| c.start < t.head.max(t.tail()) && c.end > t.head.min(t.tail()))
                })
                .map(|c| c.id.0)
                .collect();
            let occupied: Vec<usize> = (0..line.cantons().len())
                .filter(|&c| ctc.tracks[track.index()].occupied[c])
                .collect();
            assert_eq!(occupied, under, "{track:?} a los {second} s");
        });
        sim.run(1.0)
    });
}

const SLOW: TrainNumber = TrainNumber(101);
const FAST: TrainNumber = TrainNumber(103);

fn dispatch(sim: Simulation, kind: TrainKind) -> Simulation {
    sim.operator(OperatorCommand::Dispatch {
        track: Track::V1,
        kind,
    })
}

/// Avanza de segundo en segundo hasta que se cumpla `done`, como mucho una hora y media.
fn run_until(sim: Simulation, what: &str, done: impl Fn(&Simulation) -> bool) -> Simulation {
    let sim = (0..5_400).fold(sim, |sim, _| if done(&sim) { sim } else { sim.run(1.0) });
    assert!(done(&sim), "no llega a: {what}");
    sim
}

fn siding(sim: &Simulation, number: TrainNumber) -> Option<SidingStage> {
    sim.ctc()
        .trains
        .into_iter()
        .find(|t| t.record.number == number)
        .and_then(|t| t.siding)
        .map(|s| s.stage)
}

fn head(sim: &Simulation, number: TrainNumber) -> f64 {
    sim.train(number).map_or(f64::INFINITY, |t| t.head)
}

/// Un carbonero que se aparta en Aranjuez con un Intercity detrás.
fn slow_train_aside() -> Simulation {
    let sim = dispatch(sim(short_line(), Options::default()), TrainKind::Coal)
        .operator(OperatorCommand::TakeSiding { number: SLOW })
        .run(300.0);
    run_until(
        dispatch(sim, TrainKind::Intercity),
        "carbonero apartado",
        |s| siding(s, SLOW) == Some(SidingStage::Occupied),
    )
}

/// Al final: nada ha chocado ni rebasado un Hp 0, el rápido ha llegado antes y la línea queda
/// libre.
fn assert_overtaken(sim: Simulation) {
    let sim = sim.run_until_empty(3.0 * 3_600.0);
    assert_eq!(sim.overruns(), 0);
    assert_eq!(sim.errors().count(), 0, "{:?}", texts(&sim));
    assert!(all_free(&sim));
    let arrival = |label: &str| {
        texts(&sim)
            .iter()
            .position(|t| t.starts_with(label) && t.contains("ha llegado"))
            .expect("ha llegado")
    };
    assert!(arrival("IC 103") < arrival("CAR 101"));
}

#[test]
fn trn_11_a_fast_train_overtakes_a_slow_one_set_aside() {
    let sim = slow_train_aside();
    let berth = head(&sim, SLOW);
    // El Intercity pasa de largo con el carbonero parado.
    let sim = run_until(sim, "adelantamiento", |s| head(s, FAST) > berth + 8_000.0);
    assert_eq!(head(&sim, SLOW), berth);
    let sim = sim.operator(OperatorCommand::LeaveSiding { number: SLOW });
    // El apartadero queda libre al dejar su cantón: desde donde estaba parado, el margen de
    // deslizamiento y lo que dejó hasta la señal.
    let sim = run_until(sim, "apartadero libre", |s| siding(s, SLOW).is_none());
    assert!(head(&sim, SLOW) > berth + 200.0);
    assert_overtaken(sim);
}

#[test]
fn trn_11_resuming_before_the_overtake_waits_for_the_other_train() {
    // El rápido ya está encima: a menos de dos cantones.
    let sim = slow_train_aside();
    let berth = head(&sim, SLOW);
    let sim = run_until(sim, "Intercity cerca", |s| head(s, FAST) > berth - 4_000.0);
    let sim = sim
        .operator(OperatorCommand::LeaveSiding { number: SLOW })
        .run(5.0);
    assert_eq!(siding(&sim, SLOW), Some(SidingStage::Leaving));
    assert_eq!(head(&sim, SLOW), berth);
    assert_overtaken(sim);
}

#[test]
fn trn_10_safety_properties_hold_while_trains_are_set_aside_and_resumed() {
    [1, 2, 3].into_iter().for_each(|seed| {
        let start = sim(
            short_line(),
            Options {
                seed,
                traffic: true,
                loss: 0.3,
                ..Options::default()
            },
        )
        .operator(OperatorCommand::SetTraffic {
            enabled: true,
            interval: TrafficInterval::Ten,
        });
        // Cada 4 minutos reanuda los que ya están dentro de un apartadero y aparta otro tren.
        let sim = (0..30).fold(start, |sim, round| {
            let trains = sim.ctc().trains;
            let resumed = trains
                .iter()
                .filter(|t| t.siding.is_some_and(|s| s.stage == SidingStage::Occupied))
                .map(|t| OperatorCommand::LeaveSiding {
                    number: t.record.number,
                });
            let set_aside = trains
                .get(round % trains.len().max(1))
                .filter(|t| t.siding.is_none())
                .map(|t| OperatorCommand::TakeSiding {
                    number: t.record.number,
                });
            let orders: Vec<OperatorCommand> = resumed.chain(set_aside).collect();
            orders
                .into_iter()
                .fold(sim, Simulation::operator)
                .run(240.0)
        });
        assert!(logged(&sim, "la vía general queda libre"), "semilla {seed}");
        assert!(logged(&sim, "Vía general libre"), "semilla {seed}");
        assert_eq!(sim.overruns(), 0, "semilla {seed}");
        assert_eq!(sim.errors().count(), 0, "semilla {seed}: {:?}", texts(&sim));
    });
}

fn all_free(sim: &Simulation) -> bool {
    let ctc = sim.ctc();
    ctc.tracks
        .iter()
        .all(|t| t.occupied.iter().all(|&o| !o) && t.owners.iter().all(Vec::is_empty))
        && ctc.trains.is_empty()
}

#[test]
fn imp_06_safety_properties_hold_with_automatic_traffic_and_lost_telemetry() {
    safety_properties_with_lost_telemetry(short_line(), &[1, 2, 3]);
}

fn safety_properties_with_lost_telemetry(line: Arc<Line>, seeds: &[u64]) {
    seeds.iter().for_each(|&seed| {
        let sim = sim(
            Arc::clone(&line),
            Options {
                seed,
                traffic: true,
                loss: 0.3,
                ..Options::default()
            },
        )
        .operator(OperatorCommand::SetTraffic {
            enabled: true,
            interval: TrafficInterval::Ten,
        })
        .run(2.0 * 3_600.0)
        .operator(OperatorCommand::SetTraffic {
            enabled: false,
            interval: TrafficInterval::Ten,
        });
        let dispatched = sim
            .history()
            .iter()
            .filter(|e| e.text.contains(" expedido en "))
            .count();
        let sim = sim.run_until_empty(4.0 * 3_600.0);
        let errors: Vec<&str> = sim.errors().map(|e| e.text.as_str()).collect();
        assert!(errors.is_empty(), "semilla {seed}: {errors:?}");
        assert!(!logged(&sim, COLLISION), "semilla {seed}");
        assert_eq!(sim.overruns(), 0, "semilla {seed}");
        assert!(dispatched >= 10, "semilla {seed}: {dispatched} expedidos");
        assert!(all_free(&sim), "semilla {seed}: queda ocupación");
        assert_eq!(sim.post().pending(), 0, "semilla {seed}");
        let arrived = sim
            .history()
            .iter()
            .filter(|e| e.text.contains(" ha llegado a "))
            .count();
        assert_eq!(arrived, dispatched, "semilla {seed}: todos llegan");
    });
}

#[test]
fn imp_06_the_same_seed_gives_the_same_session() {
    let run = || {
        sim(
            short_line(),
            Options {
                seed: 9,
                traffic: true,
                loss: 0.2,
                ..Options::default()
            },
        )
        .run(1_800.0)
    };
    assert_eq!(texts(&run()), texts(&run()));
}

#[test]
fn a_fast_train_behind_a_slow_one_is_held_by_the_signals() {
    let sim = sim(short_line(), Options::default())
        .operator(OperatorCommand::Dispatch {
            track: Track::V1,
            kind: TrainKind::Coal,
        })
        .run(240.0)
        .operator(OperatorCommand::Dispatch {
            track: Track::V1,
            kind: TrainKind::Alvia,
        })
        .run(3_000.0);
    let alvia = sim
        .train(TrainNumber(103))
        .expect("el Alvia sigue en la línea");
    let coal = sim
        .train(TrainNumber(101))
        .expect("el carbón sigue en la línea");
    assert!(alvia.head < coal.tail(), "{} < {}", alvia.head, coal.tail());
    assert!(
        coal.tail() - alvia.head > 2_000.0,
        "separados al menos por un cantón: {}",
        coal.tail() - alvia.head
    );
    assert!(sim.errors().next().is_none(), "{:?}", texts(&sim));
}

#[test]
fn com_08_a_radio_stop_order_arrives_after_the_latency_and_is_acknowledged() {
    let sim = sim(full_line(), Options::default())
        .operator(OperatorCommand::Dispatch {
            track: Track::V2,
            kind: TrainKind::Intercity,
        })
        .run(120.0)
        .operator(OperatorCommand::Radio {
            number: TrainNumber(102),
            order: Order::Stop,
        })
        .run(2.8);
    assert!(
        sim.train(TrainNumber(102))
            .is_some_and(|t| t.v > 0.0 && t.status != DrivingStatus::StopOrder)
    );
    let sim = sim.run(120.0);
    let train = sim.train(TrainNumber(102)).expect("sigue en la línea");
    assert_eq!(train.v, 0.0);
    assert_eq!(train.status, DrivingStatus::StopOrder);
    assert!(logged(&sim, "Radio a IC 102: orden de parada"));
    assert!(logged(&sim, "IC 102 repite: orden de parada"));
    let sim = sim
        .operator(OperatorCommand::Radio {
            number: TrainNumber(102),
            order: Order::Proceed,
        })
        .run(30.0);
    assert!(sim.train(TrainNumber(102)).is_some_and(|t| t.v > 0.0));
    let sim = sim
        .operator(OperatorCommand::Radio {
            number: TrainNumber(999),
            order: Order::Stop,
        })
        .run(1.0);
    assert!(logged(
        &sim,
        "orden de parada rechazada: 999 no está registrado en la radio"
    ));
}

#[test]
fn com_10_withdrawing_a_train_resets_its_counters() {
    let sim = sim(full_line(), Options::default())
        .operator(OperatorCommand::Insert {
            track: Track::V1,
            canton: CantonId(100),
            kind: TrainKind::Containers,
        })
        .run(60.0)
        .operator(OperatorCommand::Radio {
            number: TrainNumber(101),
            order: Order::Withdraw,
        })
        .run(10.0);
    assert!(sim.train(TrainNumber(101)).is_none());
    assert!(logged(&sim, "CON 101 confirma que ha dejado la línea"));
    assert!(logged(
        &sim,
        "Contadores restablecidos tras retirar CON 101"
    ));
    assert!(all_free(&sim), "{:?}", texts(&sim));
    assert!(sim.world().bodies().next().is_none());
}

#[test]
fn pzb_08_zs1_lets_a_train_through_a_blocked_canton_at_sight_speed() {
    // El ejemplo de la captura: bloqueo en vía 2 entre Villa del Río y Montoro, con Zs 1 en la
    // señal que lo protege, y un regional que lo atraviesa a la vista.
    let line = full_line();
    let vdr_mtr = line.sections()[9].cantons.clone();
    let blocked = CantonId(vdr_mtr.start + 1);
    let sim = sim(Arc::clone(&line), Options::default())
        .operator(OperatorCommand::ToggleBlock {
            track: Track::V2,
            canton: blocked,
        })
        .operator(OperatorCommand::ToggleZs1 {
            track: Track::V2,
            protects: blocked,
        })
        .operator(OperatorCommand::Insert {
            track: Track::V2,
            canton: CantonId(blocked.0 + 3),
            kind: TrainKind::Regional,
        });
    let (sim, max_inside) = (0..2_400).fold((sim, 0.0_f64), |(sim, max), _| {
        let sim = sim.run(STEP.as_secs_f64());
        let inside = sim
            .train(TrainNumber(102))
            .filter(|t| line.canton_at(Track::V2, t.head) == Some(blocked))
            .map_or(max, |t| max.max(kmh(t.v)));
        (sim, inside)
    });
    let train = sim.train(TrainNumber(102)).expect("sigue en la línea");
    assert!(
        train.head < line.cantons()[blocked.0].start,
        "ha atravesado el bloqueo"
    );
    assert!(max_inside > 30.0 && max_inside <= 40.5, "{max_inside}");
    assert!(logged(
        &sim,
        "RE 102 rebasa con Zs 1 la señal de VDR–MTR C02: marcha a la vista"
    ));
    assert!(logged(
        &sim,
        "Zs 1 consumida en la señal de salida de VDR–MTR C03, vía 2"
    ));
    assert!(logged(
        &sim,
        "RE 102: fin de la marcha a la vista tras VDR–MTR C02"
    ));
    assert_eq!(sim.overruns(), 0);
    assert!(sim.errors().next().is_none(), "{:?}", texts(&sim));
}

#[test]
fn pzb_05_blocking_just_ahead_of_a_train_makes_it_overrun_and_ask_for_a_written_order() {
    let line = full_line();
    let sim = sim(Arc::clone(&line), Options::default())
        .operator(OperatorCommand::Dispatch {
            track: Track::V1,
            kind: TrainKind::Regional,
        })
        .run(400.0);
    let train = sim.train(TrainNumber(101)).expect("en marcha");
    let ahead = line
        .canton_at(Track::V1, train.head)
        .and_then(|c| line.next(Track::V1, c))
        .expect("hay cantón delante");
    let signal = line.cantons()[ahead.0].start;
    assert!(kmh(train.v) > 150.0);
    // Espera a estar a 300 m de la señal y bloquea el cantón que protege.
    let step = STEP.as_secs_f64();
    let wait = ((signal - train.head - 300.0) / train.v / step).floor() * step;
    let sim = sim.run(wait);
    let sim = sim
        .operator(OperatorCommand::ToggleBlock {
            track: Track::V1,
            canton: ahead,
        })
        .run(120.0);
    assert_eq!(sim.overruns(), 1);
    let train = sim.train(TrainNumber(101)).expect("sigue en la línea");
    assert_eq!(train.status, DrivingStatus::AwaitingOrder);
    assert!(logged(&sim, "RE 101 pide una orden escrita"));
    let sim = sim
        .operator(OperatorCommand::ToggleBlock {
            track: Track::V1,
            canton: ahead,
        })
        .operator(OperatorCommand::Radio {
            number: TrainNumber(101),
            order: Order::WrittenOrder,
        })
        .run(300.0);
    let train = sim.train(TrainNumber(101)).expect("sigue en la línea");
    assert!(train.v > 0.0);
    assert!(logged(&sim, "RE 101 repite: orden escrita"));
    assert!(logged(&sim, "RE 101: fin de la marcha a la vista"));
}

#[test]
fn trn_02_a_held_dispatch_is_logged_and_the_line_runs_end_to_end() {
    let sim = sim(full_line(), Options::default())
        .operator(OperatorCommand::Dispatch {
            track: Track::V2,
            kind: TrainKind::Alvia,
        })
        .operator(OperatorCommand::Dispatch {
            track: Track::V2,
            kind: TrainKind::Alvia,
        });
    assert!(logged(
        &sim,
        "Expedición de Alvia S-130 por vía 2 retenida: LRC–SSJ C04 no está libre"
    ));
    let sim = sim.run_until_empty(5.0 * 3_600.0);
    assert!(
        logged(&sim, "AV 102 ha llegado a Madrid-Puerta de Atocha"),
        "{:?}",
        texts(&sim)
    );
    assert!(all_free(&sim));
    let minutes = sim.now().duration_since(start()).as_secs_f64() / 60.0;
    assert!(
        (210.0..240.0).contains(&minutes),
        "571 km en {minutes:.0} min"
    );
}

/// Madrid – Villarrubia de Santiago: 77,3 km y 12 cantones de 6,4 km de la línea de alta
/// velocidad, para que las propiedades del ETCS 2 corran rápido.
fn hs_line() -> Arc<Line> {
    let full = Line::madrid_valencia().expect("la línea de alta velocidad es válida");
    let stations = full.stations()[..3].to_vec();
    Arc::new(
        Line::build(
            "Madrid – Villarrubia",
            stations,
            CantonRule::Braking(ETCS_BRAKING_CANTON),
        )
        .expect("línea válida")
        .with_service(
            Protection::Etcs2,
            full.vmax_kmh(),
            &TrainKind::HIGH_SPEED_LINE,
        ),
    )
}

#[test]
fn geo_10_every_canton_of_the_high_speed_line_is_long_enough_to_brake_from_300() {
    let line = Line::madrid_valencia().expect("la línea de alta velocidad es válida");
    let braking = |kmh: f64, b: f64| (kmh / 3.6).powi(2) / (2.0 * b);
    assert!(braking(300.0, 0.6) < ETCS_BRAKING_CANTON);
    assert_eq!(line.cantons().len(), 59);
    assert!(
        line.cantons()
            .iter()
            .all(|c| c.length() >= ETCS_BRAKING_CANTON),
        "{:?}",
        line.cantons()
            .iter()
            .find(|c| c.length() < ETCS_BRAKING_CANTON)
    );
    assert!(TrainKind::HIGH_SPEED_LINE.into_iter().all(|kind| {
        let spec = kind.spec();
        braking(kmh(line.vmax(&spec)), spec.service_brake) < ETCS_BRAKING_CANTON
    }));
}

#[test]
fn etc_02_every_type_reaches_its_speed_on_a_clear_high_speed_line_and_never_exceeds_300() {
    let number = TrainNumber(101);
    let line = hs_line();
    TrainKind::HIGH_SPEED_LINE.into_iter().for_each(|kind| {
        let expected = kmh(line.vmax(&kind.spec()));
        let start = dispatch(sim(Arc::clone(&line), Options::default()), kind);
        let top = std::iter::successors(Some(start), |s| Some(s.clone().run(5.0)))
            .take(150)
            .filter_map(|s| s.train(number).map(|t| kmh(t.v)))
            .fold(0.0_f64, f64::max);
        assert!(top <= 300.0 + 1e-6, "{kind:?}: {top}");
        // Los de menos potencia no llegan a la máxima en 12 minutos y 77 km, pero casi.
        assert!(
            top > 0.9 * expected.min(300.0),
            "{kind:?}: {top} de {expected}"
        );
    });
}

#[test]
fn etc_03_every_type_stops_before_a_blocked_canton_without_an_emergency_brake() {
    let line = hs_line();
    let blocked = CantonId(7);
    TrainKind::HIGH_SPEED_LINE.into_iter().for_each(|kind| {
        let start =
            sim(Arc::clone(&line), Options::default()).operator(OperatorCommand::ToggleBlock {
                track: Track::V1,
                canton: blocked,
            });
        let sim = dispatch(start, kind).run(1_800.0);
        let train = sim.train(TrainNumber(101)).expect("sigue en la línea");
        assert_eq!(train.v, 0.0, "{kind:?}");
        assert!(train.head < line.cantons()[blocked.0].start, "{kind:?}");
        assert!(
            !logged(&sim, "emergencia") && !logged(&sim, "Zwangsbremsung"),
            "{kind:?}: {:?}",
            texts(&sim)
        );
        assert_eq!(sim.overruns(), 0, "{kind:?}");
    });
}

#[test]
fn etc_03_a_train_at_300_starts_braking_for_a_stop_far_beyond_the_sight_of_a_signal() {
    let number = TrainNumber(101);
    let line = hs_line();
    let start = sim(Arc::clone(&line), Options::default()).operator(OperatorCommand::ToggleBlock {
        track: Track::V1,
        canton: CantonId(10),
    });
    // Lo más rápido llega a 300 km/h; el cantón bloqueado está a más de 60 km.
    let sim = dispatch(start, TrainKind::Iryo);
    let slowed_at = std::iter::successors(Some(sim), |s| Some(s.clone().run(1.0)))
        .take(1_800)
        .map(|s| s.train(number).map(|t| (kmh(t.v), t.head)))
        .collect::<Vec<_>>();
    let peak = slowed_at
        .iter()
        .flatten()
        .map(|&(v, _)| v)
        .fold(0.0_f64, f64::max);
    let braking_from = slowed_at
        .iter()
        .flatten()
        .position(|&(v, _)| v < peak - 5.0 && v > 0.0);
    let head = braking_from.and_then(|i| slowed_at[i].map(|(_, head)| head));
    // Con la PZB solo vería la señal a 1 km; con el ETCS 2 empieza a frenar a unos 5 km.
    let stop = line.cantons()[10].start;
    assert!(
        head.is_some_and(|h| stop - h > 3_000.0),
        "frena a {head:?}, el bloqueo está en {stop}"
    );
}

#[test]
fn etc_05_a_train_that_runs_past_its_authority_brakes_at_emergency_and_waits_for_an_order() {
    let number = TrainNumber(101);
    let line = hs_line();
    let sim = dispatch(sim(Arc::clone(&line), Options::default()), TrainKind::Iryo).run(600.0);
    let train = sim.train(number).expect("en marcha");
    assert!(kmh(train.v) > 280.0, "{}", kmh(train.v));
    let ahead = line
        .canton_at(Track::V1, train.head)
        .and_then(|c| line.next(Track::V1, c))
        .expect("hay cantón delante");
    let signal = line.cantons()[ahead.0].start;
    // Espera a estar a 500 m de la señal y bloquea el cantón que protege: a 300 km/h no frena.
    let step = STEP.as_secs_f64();
    let wait = ((signal - train.head - 500.0) / train.v / step).floor() * step;
    let sim = sim
        .run(wait)
        .operator(OperatorCommand::ToggleBlock {
            track: Track::V1,
            canton: ahead,
        })
        .run(300.0);
    let train = sim.train(number).expect("sigue en la línea");
    assert_eq!(train.v, 0.0, "{:?}", texts(&sim));
    assert!(
        logged(&sim, "IRY 101 llama: Frenado de emergencia"),
        "{:?}",
        texts(&sim)
    );
    assert!(
        logged(&sim, "IRY 101 pide una orden escrita"),
        "{:?}",
        texts(&sim)
    );
    assert!(
        logged(&sim, "rebasa el final de su autorización"),
        "{:?}",
        texts(&sim)
    );
    assert_eq!(
        train.status.text(true),
        "Frenado de emergencia ETCS, final de autorización rebasado · espera orden"
    );
    let sim = sim
        .operator(OperatorCommand::ToggleBlock {
            track: Track::V1,
            canton: ahead,
        })
        .operator(OperatorCommand::Radio {
            number,
            order: Order::WrittenOrder,
        })
        .run(300.0);
    let train = sim.train(number).expect("sigue en la línea");
    assert!(train.v > 0.0);
    assert!(logged(&sim, "IRY 101 repite: orden escrita"));
}

#[test]
fn etc_06_safety_properties_hold_with_automatic_traffic_on_the_high_speed_line() {
    safety_properties_on_the_high_speed_line(&[]);
}

#[test]
fn etc_07_safety_properties_hold_with_automatic_traffic_on_slopes() {
    safety_properties_on_the_high_speed_line(&[(0, 25), (1, -30)]);
}

fn safety_properties_on_the_high_speed_line(slopes: &[(usize, i8)]) {
    [1, 2, 3].into_iter().for_each(|seed| {
        let sim = slopes
            .iter()
            .fold(
                sim(
                    hs_line(),
                    Options {
                        seed,
                        traffic: true,
                        loss: 0.3,
                        ..Options::default()
                    },
                ),
                |sim, &(section, per_mille)| sim.operator(slope(section, per_mille)),
            )
            .operator(OperatorCommand::SetTraffic {
                enabled: true,
                interval: TrafficInterval::Ten,
            })
            .run(2.0 * 3_600.0)
            .operator(OperatorCommand::SetTraffic {
                enabled: false,
                interval: TrafficInterval::Ten,
            });
        let dispatched = sim
            .history()
            .iter()
            .filter(|e| e.text.contains(" expedido en "))
            .count();
        let sim = sim.run_until_empty(4.0 * 3_600.0);
        let errors: Vec<&str> = sim.errors().map(|e| e.text.as_str()).collect();
        assert!(errors.is_empty(), "semilla {seed}: {errors:?}");
        assert!(!logged(&sim, COLLISION), "semilla {seed}");
        assert!(
            !logged(&sim, "no circula por la línea"),
            "semilla {seed}: un tipo que no es de la línea"
        );
        assert_eq!(sim.overruns(), 0, "semilla {seed}");
        assert!(dispatched >= 10, "semilla {seed}: {dispatched} expedidos");
        assert!(all_free(&sim), "semilla {seed}: queda ocupación");
        let arrived = sim
            .history()
            .iter()
            .filter(|e| e.text.contains(" ha llegado a "))
            .count();
        assert_eq!(arrived, dispatched, "semilla {seed}: todos llegan");
    });
}

#[test]
fn trn_13_a_type_that_does_not_run_on_the_line_is_refused() {
    let sim = dispatch(sim(hs_line(), Options::default()), TrainKind::Coal).run(10.0);
    assert!(sim.train(TrainNumber(101)).is_none());
    assert!(logged(
        &sim,
        "Mercancías carbón no circula por la línea Madrid – Villarrubia"
    ));
}

/// La rampa en ‰ de un tramo de la línea de alta velocidad de los tests.
fn slope(section: usize, per_mille: i8) -> OperatorCommand {
    OperatorCommand::SetSlope {
        section,
        slope: Slope::try_from(per_mille).expect("una rampa que se puede elegir"),
    }
}

/// La velocidad máxima, en km/h, que alcanza el primer tren de la vía 1 en `seconds`.
fn peak_speed(sim: Simulation, seconds: usize) -> f64 {
    peak_speed_of(sim, TrainNumber::first(Track::V1), seconds)
}

fn peak_speed_of(sim: Simulation, number: TrainNumber, seconds: usize) -> f64 {
    std::iter::successors(Some(sim), |s| Some(s.clone().run(10.0)))
        .take(seconds / 10)
        .filter_map(|s| s.train(number).map(|t| kmh(t.v)))
        .fold(0.0_f64, f64::max)
}

#[test]
fn etc_07_a_climb_slows_a_train_and_a_descent_does_not_let_it_pass_the_line_speed() {
    let flat = peak_speed(
        dispatch(sim(hs_line(), Options::default()), TrainKind::Ave103),
        1_200,
    );
    let climbing = peak_speed(
        dispatch(
            sim(hs_line(), Options::default())
                .operator(slope(0, 25))
                .operator(slope(1, 25)),
            TrainKind::Ave103,
        ),
        1_200,
    );
    let descending = peak_speed(
        dispatch(
            sim(hs_line(), Options::default())
                .operator(slope(0, -25))
                .operator(slope(1, -25)),
            TrainKind::Ave103,
        ),
        1_200,
    );
    assert!(flat > 299.0, "llano: {flat}");
    assert!(climbing < flat - 30.0, "subida: {climbing} contra {flat}");
    assert!(descending <= 300.0 + 1e-9, "bajada: {descending}");
}

#[test]
fn etc_07_the_other_track_has_the_opposite_slope() {
    let on = |track: Track| {
        let start = sim(hs_line(), Options::default())
            .operator(slope(0, 25))
            .operator(slope(1, 25))
            .operator(OperatorCommand::Dispatch {
                track,
                kind: TrainKind::Ave103,
            });
        peak_speed_of(start, TrainNumber::first(track), 1_200)
    };
    let (up, down) = (on(Track::V1), on(Track::V2));
    assert!(
        up < down - 30.0,
        "sube la vía 1: {up}; baja la vía 2: {down}"
    );
}

#[test]
fn etc_07_every_type_stops_before_a_blocked_canton_at_the_foot_of_a_steep_descent() {
    let line = hs_line();
    // Del tramo llano al de 30 ‰ de bajada: la curva de frenado tiene que contar con la bajada
    // antes de entrar en ella.
    let blocked = CantonId(line.cantons().len() - 1);
    TrainKind::HIGH_SPEED_LINE.into_iter().for_each(|kind| {
        let start = sim(Arc::clone(&line), Options::default())
            .operator(slope(1, -30))
            .operator(OperatorCommand::ToggleBlock {
                track: Track::V1,
                canton: blocked,
            });
        let sim = dispatch(start, kind).run(2_400.0);
        let train = sim.train(TrainNumber(101)).expect("sigue en la línea");
        assert_eq!(train.v, 0.0, "{kind:?}");
        assert!(train.head < line.cantons()[blocked.0].start, "{kind:?}");
        assert!(
            !logged(&sim, "emergencia") && !logged(&sim, "Zwangsbremsung"),
            "{kind:?}: {:?}",
            texts(&sim)
        );
        assert_eq!(sim.overruns(), 0, "{kind:?}");
    });
}

#[test]
fn etc_07_a_slope_is_refused_on_a_line_with_pzb() {
    let sim = sim(short_line(), Options::default()).operator(slope(0, 25));
    assert!(logged(&sim, "no admite rampas"), "{:?}", texts(&sim));
    assert_eq!(sim.ctc().slopes.get(0), Slope::FLAT);
}

#[test]
fn etc_07_a_slope_is_logged_and_published_for_the_panel() {
    let sim = sim(hs_line(), Options::default()).operator(slope(1, -15));
    assert!(logged(
        &sim,
        "Tramo TDV–VSA: rampa de 15 ‰, sube hacia Torrejón de Velasco"
    ));
    assert_eq!(sim.ctc().slopes.get(1).per_mille(), -15);
    let sim = sim.operator(slope(1, 0)).operator(slope(7, 5));
    assert!(logged(&sim, "Tramo TDV–VSA: vía llana"));
    assert!(logged(&sim, "Rampa rechazada: el tramo 7 no existe"));
    assert_eq!(sim.ctc().slopes.get(1), Slope::FLAT);
}

/// Madrid – Alcázar con una sierra de rampas a la pendiente máxima de un perfil: baja, sube y
/// vuelve a bajar cada 15 km.
fn steep_line() -> Arc<Line> {
    let line = Arc::unwrap_or_clone(short_line());
    let height = 15.0 * STEEPEST_PER_MILLE;
    let points: Vec<(f64, f64)> = (0..=10)
        .map(|k| {
            (
                f64::from(k) * 15_000.0,
                if k % 2 == 0 { height } else { 0.0 },
            )
        })
        .collect();
    Arc::new(line.with_profile(Profile::through(&points)))
}

#[test]
fn trn_14_every_type_stops_at_a_red_signal_at_the_foot_of_the_steepest_descent() {
    let line = steep_line();
    // La vía 1 baja hasta el PK 15, donde empieza el cantón 6; la vía 2, del 45 al 30.
    [(Track::V1, 6, 0), (Track::V2, 11, 17)]
        .into_iter()
        .for_each(|(track, blocked, from)| {
            TrainKind::CONVENTIONAL_LINE.into_iter().for_each(|kind| {
                let sim = sim(Arc::clone(&line), Options::default())
                    .operator(OperatorCommand::ToggleBlock {
                        track,
                        canton: CantonId(blocked),
                    })
                    .operator(OperatorCommand::Insert {
                        track,
                        canton: CantonId(from),
                        kind,
                    })
                    .run(1_800.0);
                let train = sim
                    .train(TrainNumber::first(track))
                    .expect("sigue en la línea");
                let canton = &line.cantons()[blocked];
                let left = match track {
                    Track::V1 => canton.start - train.head,
                    Track::V2 => train.head - canton.end,
                };
                assert_eq!(train.v, 0.0, "{track:?} {kind:?}");
                assert!((0.0..500.0).contains(&left), "{track:?} {kind:?}: {left}");
                assert!(
                    !logged(&sim, "Zwangsbremsung"),
                    "{track:?} {kind:?}: {:?}",
                    texts(&sim)
                );
                assert_eq!(sim.overruns(), 0, "{track:?} {kind:?}");
            });
        });
}

#[test]
fn trn_14_safety_properties_hold_with_automatic_traffic_on_the_steepest_profile() {
    safety_properties_with_lost_telemetry(steep_line(), &[1, 2]);
}

/// Los minutos que tarda un tren de `kind` en recorrer la línea entera por `track`.
fn end_to_end(line: Arc<Line>, track: Track, kind: TrainKind) -> f64 {
    let sim = sim(line, Options::default())
        .operator(OperatorCommand::Dispatch { track, kind })
        .run_until_empty(12.0 * 3_600.0);
    assert!(
        logged(&sim, " ha llegado a "),
        "{track:?} {kind:?}: {:?}",
        texts(&sim)
    );
    assert!(!logged(&sim, "Zwangsbremsung"), "{track:?} {kind:?}");
    sim.now().duration_since(start()).as_secs_f64() / 60.0
}

#[test]
fn trn_14_the_heaviest_freight_train_runs_the_whole_line_and_the_climb_to_madrid_slows_it_down() {
    let flat = Arc::unwrap_or_clone(full_line()).with_profile(Profile::default());
    let flat = end_to_end(Arc::new(flat), Track::V2, TrainKind::Coal);
    let down = end_to_end(full_line(), Track::V1, TrainKind::Coal);
    let up = end_to_end(full_line(), Track::V2, TrainKind::Coal);
    println!("carbón: llana {flat:.1} min, a Sevilla {down:.1}, a Madrid {up:.1}");
    assert!(up > flat + 1.0, "{up} contra {flat}");
    assert!(down < up, "{down} contra {up}");
    assert!(up < 1.1 * flat, "{up} contra {flat}");
}

#[test]
fn etc_07_a_train_already_at_its_speed_loses_it_on_a_climb_it_cannot_hold() {
    // Primer tramo llano, donde llega a 300 km/h, y el segundo con 25 ‰ de subida.
    let sim = dispatch(
        sim(hs_line(), Options::default()).operator(slope(1, 25)),
        TrainKind::Ave103,
    );
    let speed = |sim: &Simulation| sim.train(TrainNumber(101)).map_or(0.0, |t| kmh(t.v));
    let sim = run_until(sim, "llega a 299 km/h", |s| speed(s) > 299.0);
    let sim = run_until(sim, "sube", |s| head(s, TrainNumber(101)) > 45_000.0);
    assert!(speed(&sim) < 280.0, "{}", speed(&sim));
}
