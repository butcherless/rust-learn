//! El puesto de mando (especificación, d y e; COM-08 a COM-10; TMP-07; IMP-07): recibe las
//! órdenes del operador, las reparte entre el enclavamiento (por cable) y los maquinistas (por
//! radio), repite las órdenes sin acuse, atiende las llamadas, expide el tráfico automático y
//! lleva el registro de eventos.
//!
//! [`Post::handle`] es su función de transición (IMP-06).

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::interlocking::Command;
use super::jitter::{self, RADIO_RETRY};
use super::line::{CantonId, Line, PROFILE_MIN_GRADE, Track};
use super::log::LogEntry;
use super::radio::{Call, Order, OrderMessage};
use super::rng::SplitMix64;
use super::rolling_stock::{Grade, TrainKind};
use super::slope::Slope;
use super::train_id::{TrainNumber, remember_departed};
use super::units::format_km;

/// Entradas del registro que se guardan (IMP-07).
pub const LOG_SIZE: usize = 150;
/// El identificador de la secuencia de dispersión del puesto (TMP-10); ningún tren lo usa.
const RETRY_STREAM: u64 = 0;
/// El intervalo del tráfico automático (TMP-07): en el JSON, sus minutos.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(into = "i64", try_from = "i64")]
pub enum TrafficInterval {
    Ten,
    #[default]
    Twenty,
    Thirty,
    Sixty,
}

impl TrafficInterval {
    pub const ALL: [TrafficInterval; 4] = [
        TrafficInterval::Ten,
        TrafficInterval::Twenty,
        TrafficInterval::Thirty,
        TrafficInterval::Sixty,
    ];

    pub fn minutes(self) -> i64 {
        match self {
            TrafficInterval::Ten => 10,
            TrafficInterval::Twenty => 20,
            TrafficInterval::Thirty => 30,
            TrafficInterval::Sixty => 60,
        }
    }

    pub fn duration(self) -> SignedDuration {
        SignedDuration::from_mins(self.minutes())
    }
}

/// Un intervalo que no está entre los que se pueden elegir.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("el intervalo de {0} min no está entre los que se pueden elegir")]
pub struct UnknownInterval(pub i64);

impl TryFrom<i64> for TrafficInterval {
    type Error = UnknownInterval;

    fn try_from(minutes: i64) -> Result<TrafficInterval, UnknownInterval> {
        TrafficInterval::ALL
            .into_iter()
            .find(|i| i.minutes() == minutes)
            .ok_or(UnknownInterval(minutes))
    }
}

impl From<TrafficInterval> for i64 {
    fn from(interval: TrafficInterval) -> i64 {
        interval.minutes()
    }
}

/// `20 min`.
impl fmt::Display for TrafficInterval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} min", self.minutes())
    }
}

/// Lo que el operador puede pedir (especificación, e).
#[derive(Clone, Debug, PartialEq)]
pub enum OperatorCommand {
    Dispatch {
        track: Track,
        kind: TrainKind,
    },
    Insert {
        track: Track,
        canton: CantonId,
        kind: TrainKind,
    },
    ToggleBlock {
        track: Track,
        canton: CantonId,
    },
    ToggleZs1 {
        track: Track,
        protects: CantonId,
    },
    Radio {
        number: TrainNumber,
        order: Order,
    },
    SetGrade {
        grade: Grade,
    },
    /// La rampa de un tramo, de escenario y solo con ETCS 2 (ETC-07).
    SetSlope {
        section: usize,
        slope: Slope,
    },
    SetTraffic {
        enabled: bool,
        interval: TrafficInterval,
    },
    /// Apartar un tren para que lo adelanten (TRN-10).
    TakeSiding {
        number: TrainNumber,
    },
    /// Que siga un tren apartado o camino de un apartadero (TRN-11).
    LeaveSiding {
        number: TrainNumber,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum PostInput {
    Operator(OperatorCommand),
    /// Un tren se ha registrado en la radio con su número (COM-08).
    Registered {
        number: TrainNumber,
        label: String,
    },
    Deregistered {
        number: TrainNumber,
    },
    /// La radio entrega una llamada de un maquinista.
    Call {
        number: TrainNumber,
        call: Call,
    },
    /// La radio ha rechazado una orden: el tren no está registrado.
    Unreachable {
        number: TrainNumber,
        seq: u64,
    },
    /// Una entrada para el registro, de otro actor.
    Log(LogEntry),
    /// El enclavamiento pide que se dé una orden por radio.
    Relay {
        number: TrainNumber,
        order: Order,
    },
    /// Los temporizadores: repeticiones y tráfico automático.
    Tick,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PostOutput {
    Interlocking(Command),
    Radio {
        number: TrainNumber,
        message: OrderMessage,
    },
    /// Una entrada que acaba de ir al registro, para quien lo publique.
    Logged(LogEntry),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pending {
    number: TrainNumber,
    order: Order,
    retry_at: Timestamp,
}

/// El tráfico automático (TMP-07).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Traffic {
    pub enabled: bool,
    pub interval: TrafficInterval,
    pub next_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Post {
    pub grade: Grade,
    pub traffic: Traffic,
    rng: SplitMix64,
    /// La dispersión de los reintentos, aparte para no cambiar el tráfico (TMP-10).
    retries: SplitMix64,
    next_seq: u64,
    pending: BTreeMap<u64, Pending>,
    labels: BTreeMap<TrainNumber, String>,
    /// Los últimos trenes terminados, cuya etiqueta aún se conserva (IMP-16).
    departed: VecDeque<TrainNumber>,
    log: VecDeque<LogEntry>,
    fresh: Vec<LogEntry>,
}

impl Post {
    /// Un puesto con la pendiente por defecto y el tráfico automático cada 20 minutos desde
    /// `start`, si `traffic` lo activa.
    pub fn new(start: Timestamp, seed: u64, traffic: bool) -> Post {
        Post {
            grade: Grade::default(),
            traffic: Traffic {
                enabled: traffic,
                interval: TrafficInterval::default(),
                next_at: start,
            },
            rng: SplitMix64::new(seed),
            retries: jitter::stream(seed, RETRY_STREAM),
            next_seq: 1,
            pending: BTreeMap::new(),
            labels: BTreeMap::new(),
            departed: VecDeque::new(),
            log: VecDeque::new(),
            fresh: Vec::new(),
        }
    }

    /// El registro, el más reciente primero.
    pub fn log(&self) -> impl Iterator<Item = &LogEntry> {
        self.log.iter().rev()
    }

    /// Las órdenes de radio sin acuse.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    pub fn label(&self, number: TrainNumber) -> String {
        self.labels
            .get(&number)
            .cloned()
            .unwrap_or_else(|| number.to_string())
    }

    fn record(&mut self, entry: LogEntry) {
        self.fresh.push(entry.clone());
        self.log.push_back(entry);
        let excess = self.log.len().saturating_sub(LOG_SIZE);
        self.log.drain(..excess);
    }

    /// Cuándo repetir una orden enviada en `now` si no llega su acuse (COM-08, TMP-10).
    fn retry_at(&mut self, now: Timestamp) -> Timestamp {
        let (retries, wait) = jitter::between(self.retries, RADIO_RETRY);
        self.retries = retries;
        now.checked_add(wait).unwrap_or(now)
    }

    /// La función de transición del puesto de mando.
    pub fn handle(
        mut self,
        input: PostInput,
        line: &Line,
        now: Timestamp,
    ) -> (Post, Vec<PostOutput>) {
        let mut out = match input {
            PostInput::Operator(command) => self.operator(command, line, now),
            PostInput::Registered { number, label } => {
                self.labels.insert(number, label);
                Vec::new()
            }
            PostInput::Deregistered { number } => {
                self.pending.retain(|_, p| p.number != number);
                if let Some(old) = remember_departed(&mut self.departed, number) {
                    self.labels.remove(&old);
                }
                Vec::new()
            }
            PostInput::Call { number, call } => self.call(number, call, line, now),
            PostInput::Unreachable { number, seq } => {
                let order = self.pending.remove(&seq).map(|p| p.order);
                let text = format!(
                    "{} rechazada: {} no está registrado en la radio",
                    order.map_or_else(|| String::from("orden"), |o| o.to_string()),
                    self.label(number)
                );
                self.record(LogEntry::warning(now, text));
                Vec::new()
            }
            PostInput::Log(entry) => {
                self.record(entry);
                Vec::new()
            }
            PostInput::Relay { number, order } => self.radio(number, order, now),
            PostInput::Tick => self.tick(line, now),
        };
        out.extend(self.fresh.drain(..).map(PostOutput::Logged));
        (self, out)
    }

    /// Rechaza en el registro un tipo que no circula por la línea (TRN-13).
    fn served(&mut self, kind: TrainKind, line: &Line, now: Timestamp) -> bool {
        let served = line.kinds().contains(&kind);
        if !served {
            let text = format!("{} no circula por la línea {}", kind.spec().name, line.name);
            self.record(LogEntry::warning(now, text));
        }
        served
    }

    fn operator(
        &mut self,
        command: OperatorCommand,
        line: &Line,
        now: Timestamp,
    ) -> Vec<PostOutput> {
        let grade = self.grade;
        match command {
            OperatorCommand::Dispatch { kind, .. } | OperatorCommand::Insert { kind, .. }
                if !self.served(kind, line, now) =>
            {
                Vec::new()
            }
            OperatorCommand::Dispatch { track, kind } => {
                vec![PostOutput::Interlocking(Command::Dispatch {
                    track,
                    kind,
                    grade,
                })]
            }
            OperatorCommand::Insert {
                track,
                canton,
                kind,
            } => vec![PostOutput::Interlocking(Command::Insert {
                track,
                canton,
                kind,
                grade,
            })],
            OperatorCommand::ToggleBlock { track, canton } => {
                vec![PostOutput::Interlocking(Command::ToggleBlock {
                    track,
                    canton,
                })]
            }
            OperatorCommand::ToggleZs1 { track, protects } => {
                vec![PostOutput::Interlocking(Command::ToggleZs1 {
                    track,
                    protects,
                })]
            }
            OperatorCommand::SetSlope { section, slope } => {
                vec![PostOutput::Interlocking(Command::SetSlope {
                    section,
                    slope,
                })]
            }
            OperatorCommand::Radio { number, order } => self.radio(number, order, now),
            OperatorCommand::TakeSiding { number } => {
                vec![PostOutput::Interlocking(Command::TakeSiding { number })]
            }
            OperatorCommand::LeaveSiding { number } => {
                vec![PostOutput::Interlocking(Command::LeaveSiding { number })]
            }
            OperatorCommand::SetGrade { grade } if !line.admits_grade(grade) => {
                let text = format!(
                    "Pendiente determinante de {grade} rechazada: el perfil de la línea {} pide al menos {PROFILE_MIN_GRADE}",
                    line.name
                );
                self.record(LogEntry::warning(now, text));
                Vec::new()
            }
            OperatorCommand::SetGrade { grade } => {
                self.grade = grade;
                let text = format!(
                    "Pendiente determinante: {grade}; cambia la composición de los próximos mercancías"
                );
                self.record(LogEntry::info(now, text));
                Vec::new()
            }
            OperatorCommand::SetTraffic { enabled, interval } => {
                let next_at = if enabled && !self.traffic.enabled {
                    now
                } else {
                    self.traffic.next_at
                };
                self.traffic = Traffic {
                    enabled,
                    interval,
                    next_at,
                };
                let text = if enabled {
                    format!("Tráfico automático cada {interval}")
                } else {
                    String::from("Tráfico automático desactivado")
                };
                self.record(LogEntry::info(now, text));
                Vec::new()
            }
        }
    }

    /// Envía una orden por radio y queda a la espera de su acuse (COM-08).
    fn radio(&mut self, number: TrainNumber, order: Order, now: Timestamp) -> Vec<PostOutput> {
        let seq = self.next_seq;
        self.next_seq += 1;
        let retry_at = self.retry_at(now);
        self.pending.insert(
            seq,
            Pending {
                number,
                order,
                retry_at,
            },
        );
        let text = format!("Radio a {}: {}", self.label(number), order);
        self.record(LogEntry::info(now, text));
        vec![PostOutput::Radio {
            number,
            message: OrderMessage { seq, order },
        }]
    }

    /// Una llamada de un maquinista (COM-09).
    fn call(
        &mut self,
        number: TrainNumber,
        call: Call,
        line: &Line,
        now: Timestamp,
    ) -> Vec<PostOutput> {
        let label = self.label(number);
        let place = |canton: Option<CantonId>| {
            canton.map_or_else(|| String::from("la línea"), |c| line.canton_name(c))
        };
        match call {
            Call::Ack { seq, order } => {
                if self.pending.remove(&seq).is_some() {
                    let text = format!("{label} repite: {}", order);
                    self.record(LogEntry::info(now, text));
                }
                Vec::new()
            }
            Call::Forced { cause, canton } => {
                let text = format!(
                    "{label} llama: {} por {} en {}",
                    cause.brake(),
                    cause,
                    place(canton)
                );
                self.record(LogEntry::error(now, text));
                Vec::new()
            }
            Call::RequestWrittenOrder { canton } => {
                let text = format!(
                    "{label} pide una orden escrita en {} para seguir a la vista",
                    place(canton)
                );
                self.record(LogEntry::warning(now, text));
                Vec::new()
            }
            Call::WaitingAtSignal { canton } => {
                let text = format!(
                    "{label} llama: lleva detenido ante Hp 0 en {}",
                    place(canton)
                );
                self.record(LogEntry::warning(now, text));
                Vec::new()
            }
            Call::Arrived { station } => {
                let name = line
                    .stations()
                    .iter()
                    .find(|s| s.code == station)
                    .map_or(station, |s| s.name);
                self.record(LogEntry::info(now, format!("{label} ha llegado a {name}")));
                Vec::new()
            }
            Call::InSiding { canton } => {
                let text = format!(
                    "{label} confirma que está en el apartadero de {}",
                    line.canton_name(canton)
                );
                self.record(LogEntry::info(now, text));
                vec![PostOutput::Interlocking(Command::OccupySiding { number })]
            }
            Call::Left { pk } => {
                let text = format!(
                    "{label} confirma que ha dejado la línea en el PK {}: se restablecen sus contadores",
                    format_km(pk)
                );
                self.record(LogEntry::info(now, text));
                vec![PostOutput::Interlocking(Command::ResetCounters { number })]
            }
        }
    }

    /// Repite las órdenes sin acuse (COM-08) y expide el tráfico automático (TMP-07).
    fn tick(&mut self, line: &Line, now: Timestamp) -> Vec<PostOutput> {
        let late: Vec<(u64, Pending)> = self
            .pending
            .iter()
            .filter(|(_, p)| p.retry_at <= now)
            .map(|(&seq, &p)| (seq, p))
            .collect();
        late.iter().for_each(|&(seq, p)| {
            let retry_at = self.retry_at(now);
            self.pending.insert(seq, Pending { retry_at, ..p });
        });
        late.iter().for_each(|&(_, p)| {
            let text = format!(
                "{} sin acuse: se repite la {}",
                self.label(p.number),
                p.order
            );
            self.record(LogEntry::warning(now, text));
        });
        let retries = late.into_iter().map(|(seq, p)| PostOutput::Radio {
            number: p.number,
            message: OrderMessage {
                seq,
                order: p.order,
            },
        });
        retries.chain(self.traffic(line, now)).collect()
    }

    /// Un tren por sentido, de un tipo al azar, si toca el tráfico automático (TMP-07).
    fn traffic(&mut self, line: &Line, now: Timestamp) -> Vec<PostOutput> {
        if !self.traffic.enabled || self.traffic.next_at > now {
            return Vec::new();
        }
        let grade = self.grade;
        let (rng, out) =
            Track::ALL
                .into_iter()
                .fold((self.rng, Vec::new()), |(rng, mut out), track| {
                    let (rng, index) = rng.below(line.kinds().len());
                    out.extend(line.kinds().get(index).map(|&kind| {
                        PostOutput::Interlocking(Command::Dispatch { track, kind, grade })
                    }));
                    (rng, out)
                });
        self.rng = rng;
        self.traffic.next_at = now
            .checked_add(self.traffic.interval.duration())
            .unwrap_or(now);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::profile::Profile;
    use crate::domain::pzb::ForcedCause;
    use crate::fixtures::line;

    fn t(seconds: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH
            .checked_add(SignedDuration::from_secs(seconds))
            .expect("hora válida")
    }

    fn post() -> Post {
        let (post, _) = Post::new(t(0), 1, false).handle(
            PostInput::Registered {
                number: TrainNumber(103),
                label: String::from("IC 103"),
            },
            &line(),
            t(0),
        );
        post
    }

    /// Las salidas sin las entradas del registro.
    fn actions(out: Vec<PostOutput>) -> Vec<PostOutput> {
        out.into_iter()
            .filter(|o| !matches!(o, PostOutput::Logged(_)))
            .collect()
    }

    fn texts(post: &Post) -> Vec<String> {
        post.log().map(|e| e.text.clone()).collect()
    }

    #[test]
    fn trn_14_a_line_with_a_profile_refuses_a_grade_that_would_overload_the_freight_trains() {
        let set = |line: &Line| {
            let command = OperatorCommand::SetGrade { grade: Grade::Flat };
            post().handle(PostInput::Operator(command), line, t(0)).0
        };
        let refused = set(&line());
        assert_eq!(refused.grade, Grade::Five);
        assert_eq!(
            texts(&refused),
            [
                "Pendiente determinante de 0 ‰ rechazada: el perfil de la línea Madrid – Sevilla pide al menos 2,5 ‰"
            ]
        );
        let flat = line().with_profile(Profile::default());
        assert_eq!(set(&flat).grade, Grade::Flat);
    }

    #[test]
    fn operator_commands_for_the_interlocking_carry_the_grade() {
        let line = line();
        let (post, _) = post().handle(
            PostInput::Operator(OperatorCommand::SetGrade {
                grade: Grade::TwoAndHalf,
            }),
            &line,
            t(0),
        );
        let (post, out) = post.handle(
            PostInput::Operator(OperatorCommand::Dispatch {
                track: Track::V2,
                kind: TrainKind::Coal,
            }),
            &line,
            t(0),
        );
        let out = actions(out);
        assert_eq!(
            out,
            vec![PostOutput::Interlocking(Command::Dispatch {
                track: Track::V2,
                kind: TrainKind::Coal,
                grade: Grade::TwoAndHalf
            })]
        );
        assert_eq!(
            texts(&post),
            vec![String::from(
                "Pendiente determinante: 2,5 ‰; cambia la composición de los próximos mercancías"
            )]
        );
        let commands = [
            OperatorCommand::Insert {
                track: Track::V1,
                canton: CantonId(3),
                kind: TrainKind::Alvia,
            },
            OperatorCommand::ToggleBlock {
                track: Track::V1,
                canton: CantonId(3),
            },
            OperatorCommand::ToggleZs1 {
                track: Track::V1,
                protects: CantonId(3),
            },
        ];
        let (_, outputs) = commands
            .into_iter()
            .fold((post, Vec::new()), |(post, mut all), c| {
                let (post, out) = post.handle(PostInput::Operator(c), &line, t(0));
                let out = actions(out);
                all.extend(out);
                (post, all)
            });
        assert_eq!(outputs.len(), 3);
    }

    #[test]
    fn com_08_radio_orders_are_repeated_until_acknowledged() {
        let line = line();
        let order = PostInput::Operator(OperatorCommand::Radio {
            number: TrainNumber(103),
            order: Order::Stop,
        });
        let (post, out) = post().handle(order, &line, t(0));
        let out = actions(out);
        let message = OrderMessage {
            seq: 1,
            order: Order::Stop,
        };
        assert_eq!(
            out,
            vec![PostOutput::Radio {
                number: TrainNumber(103),
                message
            }]
        );
        let (post, out) = post.handle(PostInput::Tick, &line, t(9));
        let out = actions(out);
        assert!(out.is_empty());
        // Como tarde, al final del margen de TMP-10.
        let (post, out) = post.handle(PostInput::Tick, &line, t(13));
        let out = actions(out);
        assert_eq!(
            out,
            vec![PostOutput::Radio {
                number: TrainNumber(103),
                message
            }]
        );
        let (post, _) = post.handle(
            PostInput::Call {
                number: TrainNumber(103),
                call: Call::Ack {
                    seq: 1,
                    order: Order::Stop,
                },
            },
            &line,
            t(16),
        );
        assert_eq!(post.pending(), 0);
        assert_eq!(
            texts(&post),
            [
                "IC 103 repite: orden de parada",
                "IC 103 sin acuse: se repite la orden de parada",
                "Radio a IC 103: orden de parada",
            ]
            .map(String::from)
        );
    }

    #[test]
    fn com_08_an_order_without_answer_is_repeated_until_the_train_leaves_the_radio() {
        let line = line();
        let order = PostInput::Operator(OperatorCommand::Radio {
            number: TrainNumber(103),
            order: Order::Withdraw,
        });
        let (post, _) = post().handle(order, &line, t(0));
        let (post, repeats) = (1..=8).fold((post, 0), |(post, n), i| {
            let (post, out) = post.handle(PostInput::Tick, &line, t(13 * i));
            (post, n + actions(out).len())
        });
        assert_eq!(repeats, 8, "una repetición en cada plazo");
        assert_eq!(post.pending(), 1);
        let (post, _) = post.handle(
            PostInput::Deregistered {
                number: TrainNumber(103),
            },
            &line,
            t(105),
        );
        assert_eq!(post.pending(), 0);
    }

    #[test]
    fn tmp_10_orders_sent_together_are_not_repeated_together() {
        let line = line();
        let post = (0..20).fold(post(), |post, _| {
            let order = PostInput::Operator(OperatorCommand::Radio {
                number: TrainNumber(103),
                order: Order::Stop,
            });
            post.handle(order, &line, t(0)).0
        });
        // Las repeticiones en cada uno de los temporizadores del puesto, uno por segundo.
        let (_, repeats) = (9..=13).fold((post, Vec::new()), |(post, mut repeats), second| {
            let (post, out) = post.handle(PostInput::Tick, &line, t(second));
            repeats.push(actions(out).len());
            (post, repeats)
        });
        assert_eq!(repeats[..2], [0, 0], "nunca antes de los 10 s");
        assert_eq!(repeats.iter().sum::<usize>(), 20);
        assert!(repeats[2..].iter().all(|&n| n > 0), "{repeats:?}");
    }

    #[test]
    fn com_08_an_order_to_an_unregistered_train_is_rejected() {
        let line = line();
        let order = PostInput::Operator(OperatorCommand::Radio {
            number: TrainNumber(201),
            order: Order::Stop,
        });
        let (post, _) = post().handle(order, &line, t(0));
        let (post, _) = post.handle(
            PostInput::Unreachable {
                number: TrainNumber(201),
                seq: 1,
            },
            &line,
            t(0),
        );
        assert_eq!(post.pending(), 0);
        assert_eq!(
            texts(&post)[0],
            "orden de parada rechazada: 201 no está registrado en la radio"
        );
        let (post, _) = post.handle(
            PostInput::Deregistered {
                number: TrainNumber(103),
            },
            &line,
            t(0),
        );
        assert_eq!(post.label(TrainNumber(103)), "IC 103");
    }

    #[test]
    fn com_09_driver_calls_go_to_the_log_and_leaving_resets_the_counters() {
        let line = line();
        let calls = [
            Call::Forced {
                cause: ForcedCause::Magnet2000,
                canton: Some(CantonId(1)),
            },
            Call::RequestWrittenOrder {
                canton: Some(CantonId(1)),
            },
            Call::WaitingAtSignal { canton: None },
            Call::Arrived { station: "SSJ" },
            Call::Ack {
                seq: 99,
                order: Order::Stop,
            },
        ];
        let post = calls.into_iter().fold(post(), |post, call| {
            post.handle(
                PostInput::Call {
                    number: TrainNumber(103),
                    call,
                },
                &line,
                t(0),
            )
            .0
        });
        assert_eq!(
            texts(&post),
            [
                "IC 103 ha llegado a Sevilla-Santa Justa",
                "IC 103 llama: lleva detenido ante Hp 0 en la línea",
                "IC 103 pide una orden escrita en MPA–ARJ C02 para seguir a la vista",
                "IC 103 llama: Zwangsbremsung por 2000 Hz en MPA–ARJ C02",
            ]
            .map(String::from)
        );
        let (_, out) = post.handle(
            PostInput::Call {
                number: TrainNumber(103),
                call: Call::Left { pk: 12_345.0 },
            },
            &line,
            t(0),
        );
        let out = actions(out);
        assert_eq!(
            out,
            vec![PostOutput::Interlocking(Command::ResetCounters {
                number: TrainNumber(103)
            })]
        );
    }

    #[test]
    fn tmp_07_automatic_traffic_dispatches_one_train_per_direction() {
        let line = line();
        let (post, out) = Post::new(t(0), 7, true).handle(PostInput::Tick, &line, t(0));
        let out = actions(out);
        let tracks: Vec<Track> = out
            .iter()
            .filter_map(|o| {
                if let PostOutput::Interlocking(Command::Dispatch { track, .. }) = o {
                    Some(*track)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(tracks, vec![Track::V1, Track::V2]);
        let (post, out) = post.handle(PostInput::Tick, &line, t(60 * 19));
        let out = actions(out);
        assert!(out.is_empty());
        let (post, out) = post.handle(PostInput::Tick, &line, t(60 * 20));
        let out = actions(out);
        assert_eq!(out.len(), 2);
        let (again, again_out) = Post::new(t(0), 7, true).handle(PostInput::Tick, &line, t(0));
        let again_out = actions(again_out);
        assert_eq!(
            again.rng,
            Post::new(t(0), 7, true)
                .handle(PostInput::Tick, &line, t(0))
                .0
                .rng
        );
        assert_eq!(again_out.len(), 2);
        let (post, _) = post.handle(
            PostInput::Operator(OperatorCommand::SetTraffic {
                enabled: false,
                interval: TrafficInterval::Ten,
            }),
            &line,
            t(60 * 21),
        );
        let (post, out) = post.handle(PostInput::Tick, &line, t(60 * 60));
        let out = actions(out);
        assert!(out.is_empty());
        let (post, _) = post.handle(
            PostInput::Operator(OperatorCommand::SetTraffic {
                enabled: true,
                interval: TrafficInterval::Thirty,
            }),
            &line,
            t(60 * 61),
        );
        assert_eq!(
            post.traffic.next_at,
            t(60 * 61),
            "al activarlo, expide enseguida"
        );
        assert_eq!(texts(&post)[0], "Tráfico automático cada 30 min");
        assert_eq!(texts(&post)[1], "Tráfico automático desactivado");
    }

    #[test]
    fn imp_07_the_log_keeps_the_last_150_entries() {
        let line = line();
        let post = (0..200).fold(Post::new(t(0), 1, false), |post, i| {
            post.handle(
                PostInput::Log(LogEntry::info(t(i), format!("{i}"))),
                &line,
                t(i),
            )
            .0
        });
        assert_eq!(post.log().count(), LOG_SIZE);
        assert_eq!(post.log().next().map(|e| e.text.as_str()), Some("199"));
    }

    #[test]
    fn tmp_07_traffic_intervals_round_trip_through_their_minutes() {
        TrafficInterval::ALL.into_iter().for_each(|i| {
            assert_eq!(TrafficInterval::try_from(i.minutes()), Ok(i), "{i:?}");
        });
        assert_eq!(TrafficInterval::try_from(15), Err(UnknownInterval(15)));
        assert_eq!(
            UnknownInterval(15).to_string(),
            "el intervalo de 15 min no está entre los que se pueden elegir"
        );
        assert_eq!(TrafficInterval::default().to_string(), "20 min");
    }

    #[test]
    fn imp_16_the_post_forgets_the_labels_of_old_departures() {
        let kept = u32::try_from(crate::domain::train_id::DEPARTED_KEPT).expect("cabe");
        let line = line();
        let now = crate::fixtures::start();
        let post = (1..=kept + 1).fold(Post::new(now, 1, false), |post, n| {
            let number = TrainNumber(n);
            let label = format!("IC {n}");
            let (post, _) = post.handle(PostInput::Registered { number, label }, &line, now);
            post.handle(PostInput::Deregistered { number }, &line, now)
                .0
        });
        assert_eq!(post.labels.len(), crate::domain::train_id::DEPARTED_KEPT);
        assert_eq!(post.label(TrainNumber(1)), "1", "ya olvidado");
        assert_eq!(post.label(TrainNumber(2)), "IC 2");
    }
}
