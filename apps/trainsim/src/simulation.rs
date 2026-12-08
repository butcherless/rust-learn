//! El ejecutor determinista (IMP-06): los mismos actores que la demostración, con un paso fijo de
//! 200 ms, la latencia de la radio y colas explícitas, sin tokio ni reloj real. La misma semilla
//! da siempre la misma sesión, así que las propiedades de seguridad se comprueban de forma
//! reproducible.
//!
//! En cada paso: la radio entrega lo que llega; cada tren itera con la vía tal como estaba al
//! empezar el paso; sus pulsos van por cable al enclavamiento, sus llamadas a la radio y su
//! instrumentación al mundo, que se puede perder con la probabilidad `loss` (COM-11); y el
//! puesto atiende sus temporizadores.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};

use crate::domain::interlocking::{CtcState, Input, Interlocking, Output, TrainSpec};
use crate::domain::line::Line;
use crate::domain::log::{Level, LogEntry};
use crate::domain::post::{OperatorCommand, Post, PostInput, PostOutput};
use crate::domain::pzb::ForcedCause;
use crate::domain::radio::{Call, Delivery, OrderMessage, Radio};
use crate::domain::rng::SplitMix64;
use crate::domain::train::{DriverParams, Train};
use crate::domain::train_id::TrainNumber;
use crate::domain::world::World;

/// El paso del ejecutor y el periodo del bucle de control del tren (TMP-02).
pub const STEP: SignedDuration = SignedDuration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub seed: u64,
    /// El tráfico automático al empezar (TMP-07).
    pub traffic: bool,
    /// La probabilidad de perder cada mensaje informativo (COM-11).
    pub loss: f64,
    pub params: DriverParams,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            seed: 1,
            traffic: false,
            loss: 0.0,
            params: DriverParams::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Simulation {
    line: Arc<Line>,
    params: DriverParams,
    now: Timestamp,
    interlocking: Interlocking,
    trains: BTreeMap<TrainNumber, Train>,
    inbox: BTreeMap<TrainNumber, Vec<OrderMessage>>,
    radio: Radio,
    post: Post,
    world: World,
    loss: f64,
    rng: SplitMix64,
    history: Vec<LogEntry>,
    overruns: usize,
}

impl Simulation {
    pub fn new(line: Arc<Line>, start: Timestamp, options: Options) -> Simulation {
        Simulation {
            interlocking: Interlocking::new(Arc::clone(&line)),
            line,
            params: options.params,
            now: start,
            trains: BTreeMap::new(),
            inbox: BTreeMap::new(),
            radio: Radio::new(),
            post: Post::new(start, options.seed, options.traffic),
            world: World::new(),
            loss: options.loss,
            rng: SplitMix64::new(options.seed ^ 0x5EED),
            history: Vec::new(),
            overruns: 0,
        }
    }

    pub fn now(&self) -> Timestamp {
        self.now
    }

    pub fn trains(&self) -> impl Iterator<Item = &Train> {
        self.trains.values()
    }

    pub fn train(&self, number: TrainNumber) -> Option<&Train> {
        self.trains.get(&number)
    }

    pub fn ctc(&self) -> CtcState {
        self.interlocking.ctc()
    }

    pub fn post(&self) -> &Post {
        &self.post
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// Todo lo que ha ido al registro, en orden, sin el límite de 150 del puesto.
    pub fn history(&self) -> &[LogEntry] {
        &self.history
    }

    /// Las entradas de nivel error.
    pub fn errors(&self) -> impl Iterator<Item = &LogEntry> {
        self.history.iter().filter(|e| e.level == Level::Error)
    }

    /// Las veces que un tren ha rebasado un Hp 0 sin autorización (PZB-05).
    pub fn overruns(&self) -> usize {
        self.overruns
    }

    /// Una orden del operador.
    pub fn operator(self, command: OperatorCommand) -> Simulation {
        self.post_input(PostInput::Operator(command))
    }

    /// Avanza `seconds` de tiempo simulado.
    pub fn run(self, seconds: f64) -> Simulation {
        let steps = (seconds / STEP.as_secs_f64()).round() as usize;
        (0..steps).fold(self, |sim, _| sim.step())
    }

    /// Avanza hasta que no queda ningún tren ni mensaje de radio en camino, o pasan `seconds`.
    pub fn run_until_empty(self, seconds: f64) -> Simulation {
        let steps = (seconds / STEP.as_secs_f64()).round() as usize;
        (0..steps).fold(self, |sim, _| {
            if sim.trains.is_empty() && sim.radio.next_due().is_none() {
                sim
            } else {
                sim.step()
            }
        })
    }

    fn record(self, entry: LogEntry) -> Simulation {
        self.post_input(PostInput::Log(entry))
    }

    fn post_input(mut self, input: PostInput) -> Simulation {
        let (post, out) = self.post.handle(input, &self.line, self.now);
        self.post = post;
        out.into_iter().fold(self, Simulation::post_output)
    }

    fn post_output(mut self, output: PostOutput) -> Simulation {
        match output {
            PostOutput::Logged(entry) => {
                self.history.push(entry);
                self
            }
            PostOutput::Interlocking(command) => self.interlocking_input(Input::Command(command)),
            PostOutput::Radio { number, message } => {
                match std::mem::take(&mut self.radio).send_order(number, message, self.now) {
                    Ok(radio) => {
                        self.radio = radio;
                        self
                    }
                    Err(radio) => {
                        self.radio = radio;
                        self.post_input(PostInput::Unreachable {
                            number,
                            seq: message.seq,
                        })
                    }
                }
            }
        }
    }

    fn interlocking_input(mut self, input: Input) -> Simulation {
        let (interlocking, out) = self.interlocking.handle(input, self.now);
        self.interlocking = interlocking;
        out.into_iter().fold(self, |sim, output| match output {
            Output::Spawn(spec) => sim.spawn(&spec),
            Output::Log(entry) => sim.record(entry),
            Output::Radio { number, order } => sim.post_input(PostInput::Relay { number, order }),
        })
    }

    /// El tren empieza su ciclo de vida: se registra en la radio y aparece en el mundo.
    fn spawn(mut self, spec: &TrainSpec) -> Simulation {
        let train = Train::new(spec);
        self.radio = std::mem::take(&mut self.radio).register(train.number);
        let (world, log) = std::mem::take(&mut self.world).update(train.body(), self.now);
        self.world = world;
        let input = PostInput::Registered {
            number: train.number,
            label: train.label(),
        };
        self.trains.insert(train.number, train);
        let sim = log.into_iter().fold(self, Simulation::record);
        sim.post_input(input)
    }

    fn lost(&mut self) -> bool {
        let (rng, value) = self.rng.unit();
        self.rng = rng;
        value < self.loss
    }

    fn step(mut self) -> Simulation {
        self.now = self.now.checked_add(STEP).unwrap_or(self.now);
        let (radio, due) = std::mem::take(&mut self.radio).due(self.now);
        self.radio = radio;
        let sim = due
            .into_iter()
            .fold(self, |mut sim, delivery| match delivery {
                Delivery::ToTrain { number, message } => {
                    sim.inbox.entry(number).or_default().push(message);
                    sim
                }
                Delivery::ToPost { number, call } => {
                    sim.post_input(PostInput::Call { number, call })
                }
            });
        let trackside = sim.interlocking.trackside();
        let numbers: Vec<TrainNumber> = sim.trains.keys().copied().collect();
        let sim = numbers.into_iter().fold(sim, |mut sim, number| {
            let Some(train) = sim.trains.remove(&number) else {
                return sim;
            };
            let orders = sim.inbox.remove(&number).unwrap_or_default();
            let tail_ahead = sim
                .world
                .tail_ahead(train.track, train.head, number, sim.now);
            let dt = STEP.as_secs_f64();
            let (train, step) =
                train.tick(&sim.line, &sim.params, dt, &orders, &trackside, tail_ahead);
            let mut sim = step
                .pulses
                .into_iter()
                .fold(sim, |sim, pulse| sim.interlocking_input(Input::Axle(pulse)));
            sim.overruns += step
                .calls
                .iter()
                .filter(|call| {
                    matches!(
                        call,
                        Call::Forced {
                            cause: ForcedCause::Magnet2000,
                            ..
                        }
                    )
                })
                .count();
            let now = sim.now;
            sim.radio = step
                .calls
                .into_iter()
                .fold(std::mem::take(&mut sim.radio), |radio, call| {
                    radio.send_call(number, call, now)
                });
            let notes: Vec<String> = step.notes.into_iter().filter(|_| !sim.lost()).collect();
            let now = sim.now;
            let mut sim = notes
                .into_iter()
                .fold(sim, |sim, note| sim.record(LogEntry::info(now, note)));
            if !sim.lost() {
                let (world, log) = std::mem::take(&mut sim.world).update(train.body(), sim.now);
                sim.world = world;
                sim = log.into_iter().fold(sim, Simulation::record);
            }
            if train.finished {
                sim.radio = std::mem::take(&mut sim.radio).deregister(number);
                sim.world = std::mem::take(&mut sim.world).remove(number);
                sim.inbox.remove(&number);
                sim.post_input(PostInput::Deregistered { number })
            } else {
                sim.trains.insert(number, train);
                sim
            }
        });
        sim.post_input(PostInput::Tick)
    }
}
