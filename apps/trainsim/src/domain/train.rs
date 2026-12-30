//! El tren: física, maquinista y PZB a bordo (especificación, c; COM-05 a COM-09).
//!
//! [`Train::tick`] es una iteración del bucle de control:
//!
//! 1. Atiende las órdenes de radio, descarta los duplicados por secuencia y las repite como acuse
//!    (COM-08, TMP-04).
//! 2. Observa: la siguiente señal si está a distancia de visibilidad, y si no lo que anunció la
//!    anterior (COM-05); en marcha a la vista, la cola del tren de delante (COM-07).
//! 3. Conduce: la velocidad objetivo es el mínimo de todas las restricciones ([`Train::target`])
//!    y se integra con tracción, freno de servicio o de urgencia.
//! 4. Detecta lo que ha cruzado: imanes de 500, 1000 y 2000 Hz según el estado real de la señal
//!    (COM-06), y juntas, que cuentan el primer eje con la cabeza y el resto con la cola
//!    (COM-02).
//! 5. Vigila con la PZB ([`Pzb::supervise`]) y llama por radio en los casos de COM-09.
//! 6. Frena para detenerse en la estación final y, al llegar, cierra la cuenta de sus ejes y
//!    termina (TRN-05).

use super::interlocking::{AxlePulse, Passage, TrainSpec};
use super::itinerary::Itinerary;
use super::line::{CantonId, Line, Protection, SIDING_SWITCH, Signal, Track};
use super::pzb::{CURVE_500, ForcedCause, MAGNET_500, Pzb, PzbEvent};
use super::radio::{Call, Order, OrderMessage};
use super::rolling_stock::{Consist, TrainKind, TrainType, acceleration_on};
use super::signals::{Announcement, Aspect, SignalState, Trackside};
use super::slope::STEEPEST;
use super::train_id::{TrainNumber, label};
use super::units::{Meters, Mps, format_km, kmh, mps};

/// El maquinista conduce 5 km/h por debajo de las curvas de la PZB.
pub const DRIVER_MARGIN_KMH: f64 = 5.0;
/// Se detiene 40 m antes de una señal en Hp 0.
pub const STOP_BEFORE_SIGNAL: Meters = 40.0;
/// A cuánto del punto de parada, como mucho, un tren detenido entra en el apartadero (TRN-10).
pub const SIDING_TOLERANCE: Meters = 50.0;
/// La velocidad máxima en el apartadero, al entrar y hasta pasar el desvío de salida (TRN-10,
/// TRN-11).
pub const SIDING_KMH: f64 = 70.0;
/// La marcha a la vista: 40 km/h y parada a 200 m del obstáculo.
pub const SIGHT_KMH: f64 = 40.0;
pub const SIGHT_GAP: Meters = 200.0;
/// Por encima del objetivo en más de esto, frena con la deceleración de urgencia.
pub const EMERGENCY_EXCESS_KMH: f64 = 10.0;
/// Por debajo de esto, con objetivo 0, el tren se detiene.
pub const STOP_SPEED: Mps = 0.3;
/// El ETCS 2 frena de urgencia si la velocidad pasa de su curva de urgencia en más de esto
/// (ETC-04).
pub const ETCS_EMERGENCY_MARGIN_KMH: f64 = 3.0;

/// Lo que el maquinista y la física necesitan saber del simulador.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DriverParams {
    /// A qué distancia ve una señal (COM-05).
    pub signal_sighting: Meters,
    /// A qué distancia ve la cola del tren de delante (COM-07).
    pub obstacle_sighting: Meters,
    /// Lo que tarda en pulsar la tecla de vigilancia (PZB-02).
    pub reaction: f64,
    /// Tras cuánto tiempo detenido ante un Hp 0 llama al puesto (COM-09).
    pub waiting_call: f64,
}

impl Default for DriverParams {
    fn default() -> DriverParams {
        DriverParams {
            signal_sighting: 1_000.0,
            obstacle_sighting: 500.0,
            reaction: 1.5,
            waiting_call: 180.0,
        }
    }
}

/// El estado de conducción, por prioridad (especificación, c).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrivingStatus {
    /// Zwangsbremsung de 2000 Hz: espera una orden escrita.
    AwaitingOrder,
    Forced(ForcedCause),
    StopOrder,
    /// Apartado, o camino del apartadero sin nada que lo frene antes (TRN-10).
    Siding,
    Sight,
    /// ETCS 2: frena para detenerse en el final de su autorización de movimiento (ETC-03).
    MovementAuthorityEnd,
    /// ETCS 2: marcha con la autorización de movimiento libre más allá de lo que ve (ETC-03).
    MovementAuthority,
    Hp0,
    Ks2,
    Ks1,
}

impl DrivingStatus {
    /// El texto de la tabla de trenes; `stopped` distingue «detenido» de «frenando».
    pub fn text(self, stopped: bool) -> String {
        match (self, stopped) {
            (DrivingStatus::AwaitingOrder, _) => {
                String::from("Zwangsbremsung 2000 Hz · espera orden")
            }
            (DrivingStatus::Forced(cause), _) if cause.needs_order() => {
                format!("{} {} · espera orden", cause.brake(), cause)
            }
            (DrivingStatus::Forced(cause), _) => format!("{} {}", cause.brake(), cause),
            (DrivingStatus::StopOrder, true) => String::from("Parado por orden"),
            (DrivingStatus::StopOrder, false) => String::from("Parando por orden"),
            (DrivingStatus::Siding, true) => String::from("Apartado"),
            (DrivingStatus::Siding, false) => String::from("Hacia el apartadero"),
            (DrivingStatus::Sight, _) => String::from("Marcha a la vista"),
            (DrivingStatus::MovementAuthorityEnd, true) => {
                String::from("ETCS 2 · detenido en el final de la autorización")
            }
            (DrivingStatus::MovementAuthorityEnd, false) => {
                String::from("ETCS 2 · frenando hasta el final de la autorización")
            }
            (DrivingStatus::MovementAuthority, _) => String::from("ETCS 2 · autorización libre"),
            (DrivingStatus::Hp0, true) => String::from("Detenido ante Hp 0"),
            (DrivingStatus::Hp0, false) => String::from("Frenando ante Hp 0"),
            (DrivingStatus::Ks2, _) => String::from("Halt erwarten"),
            (DrivingStatus::Ks1, _) => String::from("Fahrt"),
        }
    }
}

/// Dónde está el tren respecto a los apartaderos (TRN-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Berth {
    /// En la vía general, sin apartadero asignado.
    Main,
    /// Camino del apartadero de ese cantón.
    Heading(CantonId),
    Aside,
}

/// La señal del final de un apartadero para el tren que entra en él (TRN-10).
const SIDING_STOP: SignalState = SignalState {
    aspect: Aspect::Hp0,
    zs1: false,
};

/// Lo que el tren publica en cada iteración para la instrumentación y el mundo (COM-11).
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub number: TrainNumber,
    pub kind: TrainKind,
    pub track: Track,
    pub head: Meters,
    pub tail: Meters,
    pub v: Mps,
    pub status: DrivingStatus,
    pub pzb: String,
    pub itinerary: Itinerary,
    /// Está en un apartadero, fuera de la vía general (TRN-10).
    pub aside: bool,
    /// El cantón del último apartadero cuyo desvío ha tomado: desde ahí hasta el final del
    /// cantón va en paralelo a la vía general (GEO-07).
    pub siding_track: Option<CantonId>,
}

/// Lo que produce una iteración.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    /// Por cable, desde los contadores que ha cruzado (COM-02).
    pub pulses: Vec<AxlePulse>,
    /// Por radio (COM-08, COM-09).
    pub calls: Vec<Call>,
    /// Para el registro, por el canal informativo (COM-11).
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Train {
    pub number: TrainNumber,
    pub kind: TrainKind,
    pub track: Track,
    pub consist: Consist,
    pub head: Meters,
    pub v: Mps,
    pub pzb: Pzb,
    pub status: DrivingStatus,
    /// Su viaje, con lo que ya ha visitado (TRN-08).
    pub itinerary: Itinerary,
    announced: Announcement,
    /// Va por una línea con ETCS 2 (ETC-01), no con PZB.
    etcs: bool,
    /// Lo que le queda hasta el final de su autorización de movimiento, si lo hay (ETC-03).
    ma: Option<Meters>,
    /// Pasó un Ks 2 y aún no ha visto la siguiente fuera de Hp 0: no acelera.
    after_ks2: bool,
    /// El cantón autorizado en marcha a la vista.
    sight: Option<CantonId>,
    stop_order: bool,
    berth: Berth,
    siding_track: Option<CantonId>,
    last_order: u64,
    waiting_for: f64,
    called_waiting: bool,
    pub finished: bool,
}

/// Lo que el maquinista tiene delante al fijar la velocidad objetivo.
#[derive(Clone, Copy, Debug)]
struct Lookahead {
    ahead: Option<Ahead>,
    seen: Option<SignalState>,
    gap: Option<Meters>,
    /// La distancia al desvío de entrada y la parada de su apartadero (TRN-10).
    siding: Option<(Meters, Meters)>,
    /// El final de la autorización de movimiento del ETCS 2 y el estado de su señal (ETC-03).
    etcs_end: Option<(Meters, SignalState)>,
    /// La velocidad máxima efectiva de su tipo en la línea.
    vmax: Mps,
    ceiling: Mps,
}

/// La siguiente señal y la distancia hasta ella.
#[derive(Clone, Copy, Debug)]
struct Ahead {
    signal: Signal,
    distance: Meters,
}

impl Train {
    /// El tren recién reservado, parado (TRN-02, TRN-03). Hasta que vea la primera señal, conduce
    /// según lo que se le ha anunciado de ella (COM-05).
    pub fn new(spec: &TrainSpec) -> Train {
        Train {
            number: spec.number,
            kind: spec.kind,
            track: spec.track,
            consist: spec.consist.clone(),
            head: spec.head,
            v: 0.0,
            pzb: Pzb::new(spec.kind.spec().zugart),
            status: DrivingStatus::Hp0,
            itinerary: spec.itinerary.clone(),
            announced: spec.announced,
            etcs: false,
            ma: None,
            after_ks2: false,
            sight: None,
            stop_order: false,
            berth: Berth::Main,
            siding_track: None,
            last_order: 0,
            waiting_for: 0.0,
            called_waiting: false,
            finished: false,
        }
    }

    pub fn label(&self) -> String {
        label(self.kind, self.number)
    }

    pub fn tail(&self) -> Meters {
        self.head - self.track.direction() * self.consist.length
    }

    pub fn body(&self) -> Body {
        Body {
            number: self.number,
            kind: self.kind,
            track: self.track,
            head: self.head,
            tail: self.tail(),
            v: self.v,
            status: self.status,
            pzb: self.protection_summary(),
            itinerary: self.itinerary.clone(),
            aside: self.berth == Berth::Aside,
            siding_track: self.siding_track,
        }
    }

    /// Lo que se ve en la tabla de trenes: la PZB, o la autorización de movimiento del ETCS 2.
    fn protection_summary(&self) -> String {
        if !self.etcs {
            return self.pzb.summary();
        }
        match (self.pzb.forced, self.ma) {
            (Some(_), _) => String::from("EB"),
            (None, Some(d)) => format!("ETCS 2 · AM {} km", format_km(d)),
            (None, None) => String::from("ETCS 2 · AM libre"),
        }
    }

    /// El final de la autorización de movimiento: la primera señal en Hp 0 por delante, sin el
    /// límite de visibilidad, porque el ETCS 2 la recibe por radio (ETC-03).
    fn authority(
        &self,
        line: &Line,
        signal_of: &impl Fn(CantonId) -> SignalState,
    ) -> Option<(Meters, SignalState)> {
        let first = line.canton_at(self.track, self.head)?;
        let own = self.ahead(line)?;
        let dir = self.track.direction();
        std::iter::successors(Some(first), |&c| line.next(self.track, c))
            .filter_map(|c| {
                if c == first {
                    Some(own)
                } else {
                    line.exit_signal(self.track, c).map(|signal| Ahead {
                        signal,
                        distance: (signal.position - self.head) * dir,
                    })
                }
            })
            .find_map(|a| {
                let state = signal_of(a.signal.protects);
                (state.aspect == Aspect::Hp0).then_some((a.distance, state))
            })
    }

    /// Si ha tomado un apartadero y aún no ha pasado entero su desvío de salida, que empieza
    /// donde acaba el cantón (TRN-11).
    fn leaving_siding(&self, line: &Line) -> bool {
        let dir = self.track.direction();
        self.siding_track
            .and_then(|c| line.siding_exit(self.track, c))
            .is_some_and(|exit| (exit + dir * SIDING_SWITCH - self.tail()) * dir > 0.0)
    }

    fn ahead(&self, line: &Line) -> Option<Ahead> {
        let canton = line.canton_at(self.track, self.head)?;
        let mut signal = line.exit_signal(self.track, canton)?;
        // Dentro del cantón de su apartadero, la señal que tiene delante es la de este (TRN-12).
        signal.position = match self.berth {
            Berth::Heading(c) if c == canton => {
                line.siding_signal(self.track, c).unwrap_or(signal.position)
            }
            Berth::Heading(_) | Berth::Main | Berth::Aside => signal.position,
        };
        Some(Ahead {
            signal,
            distance: (signal.position - self.head) * self.track.direction(),
        })
    }

    /// Atiende una orden: un duplicado solo se vuelve a repetir (TMP-04, COM-08).
    fn receive(mut self, message: &OrderMessage, line: &Line) -> (Train, Call) {
        let ack = Call::Ack {
            seq: message.seq,
            order: message.order,
        };
        if message.seq <= self.last_order {
            return (self, ack);
        }
        self.last_order = message.seq;
        match message.order {
            Order::Stop => self.stop_order = true,
            Order::Proceed => self.stop_order = false,
            Order::WrittenOrder => {
                if self.pzb.awaiting_order() {
                    self.pzb = self.pzb.written_order();
                    self.sight = line.canton_at(self.track, self.head);
                }
            }
            Order::Withdraw => self.finished = true,
            Order::TakeSiding(canton) => self.berth = Berth::Heading(canton),
            Order::LeaveSiding => {
                let within = match self.berth {
                    Berth::Aside => true,
                    Berth::Heading(c) => line.canton_at(self.track, self.head) == Some(c),
                    Berth::Main => false,
                };
                // Dentro del apartadero, su señal queda superada (TRN-11): sin esto se
                // arrastraría con la vigilancia de 500 Hz hasta la señal de salida y, parado
                // lejos de ella, no podría arrancar. Antes de llegar, las vigilancias son de las
                // señales de la vía general.
                if within {
                    self.pzb = self.pzb.signal_passed();
                    self.after_ks2 = false;
                }
                self.berth = Berth::Main;
                self.stop_order = false;
            }
        }
        (self, ack)
    }

    /// Una iteración del bucle de control de `dt` segundos.
    pub fn tick(
        self,
        line: &Line,
        params: &DriverParams,
        dt: f64,
        orders: &[OrderMessage],
        trackside: &Trackside,
        tail_ahead: Option<Meters>,
    ) -> (Train, Step) {
        let (mut train, acks) =
            orders
                .iter()
                .fold((self, Vec::new()), |(train, mut calls), message| {
                    let (train, ack) = train.receive(message, line);
                    calls.push(ack);
                    (train, calls)
                });
        let mut step = Step {
            calls: acks,
            ..Step::default()
        };
        if train.finished {
            step.calls.push(Call::Left { pk: train.head });
            step.notes
                .push(format!("{} retirado de la línea", train.label()));
            return (train, step);
        }
        let spec = train.kind.spec();
        let dir = train.track.direction();
        train.etcs = line.protection() == Protection::Etcs2;
        // La rampa del escenario y la del perfil (ETC-07, TRN-14): el tren frena con la gravedad de donde está, y calcula
        // sus curvas con la peor que le queda por delante hasta donde puede necesitar pararse.
        let slope = slope_at(line, trackside, train.track, train.head);
        let local = spec.on_slope(slope);
        let planned = spec.on_slope(worst_slope_ahead(
            line,
            trackside,
            train.track,
            train.head,
            braking_window(&spec, train.v),
        ));

        // Lo que falta hasta el desvío de entrada y la señal del apartadero asignado (TRN-10).
        let berth = |train: &Train| match train.berth {
            Berth::Heading(c) => line
                .siding_entry(train.track, c)
                .zip(line.siding_signal(train.track, c))
                .map(|(entry, signal)| {
                    (c, (entry - train.head) * dir, (signal - train.head) * dir)
                }),
            Berth::Main | Berth::Aside => None,
        };
        // Con el desvío de entrada ya pasado sin haberlo tomado, no se aparta.
        let missed =
            berth(&train).filter(|&(c, entry, _)| entry < 0.0 && train.siding_track != Some(c));
        if let Some((c, ..)) = missed {
            train.berth = Berth::Main;
            step.notes.push(format!(
                "{}: el apartadero de {} ya ha quedado atrás",
                train.label(),
                line.canton_name(c)
            ));
        }
        let siding = berth(&train).map(|(_, entry, end)| (entry, end - STOP_BEFORE_SIGNAL));
        // Camino del apartadero, su final es una parada, no la señal de la general.
        let track = train.track;
        let stop_at = berth(&train).and_then(|(c, ..)| line.next(track, c));
        let signal_of = |protects: CantonId| {
            if stop_at == Some(protects) {
                SIDING_STOP
            } else {
                trackside.signal(track, protects)
            }
        };

        // Observar (COM-05, COM-07).
        let ahead = train.ahead(line);
        let seen = ahead
            .filter(|a| a.distance <= params.signal_sighting)
            .map(|a| signal_of(a.signal.protects));
        if seen.is_some_and(|s| s.aspect != Aspect::Hp0) {
            train.after_ks2 = false;
        }
        let gap = tail_ahead
            .map(|tail| ((tail - train.head) * dir).max(0.0))
            .filter(|&gap| gap <= params.obstacle_sighting);
        // Con ETCS 2, el final de la autorización de movimiento, sin límite de visibilidad.
        let etcs_end = train
            .etcs
            .then(|| train.authority(line, &signal_of))
            .flatten();
        train.ma = etcs_end.map(|(distance, _)| distance);

        // Conducir.
        let terminus = line.terminus(train.track).map_or(line.end(), |s| s.pk);
        let arrival = arrival_speed((terminus - train.head) * dir, planned.service_brake, dt);
        // Los topes que no dependen de las señales: parar en la estación final y no correr por el
        // desvío de salida de un apartadero.
        let ceiling = if train.leaving_siding(line) {
            arrival.min(mps(SIDING_KMH - DRIVER_MARGIN_KMH))
        } else {
            arrival
        };
        let target = train.target(
            &planned,
            &Lookahead {
                ahead,
                seen,
                gap,
                siding,
                etcs_end,
                vmax: line.vmax(&spec),
                ceiling,
            },
        );
        let excess = train.v > target + mps(EMERGENCY_EXCESS_KMH);
        let deceleration = if train.pzb.forced.is_some() || excess {
            local.emergency_brake
        } else {
            local.service_brake
        };
        // También a la velocidad objetivo: en una subida que la tracción no vence, la pierde.
        let v = if train.v <= target {
            (train.v + acceleration_on(&spec, &train.consist, train.v, slope) * dt)
                .clamp(0.0, target)
        } else {
            (train.v - deceleration * dt).max(target)
        };
        let v = if target == 0.0 && v < STOP_SPEED {
            0.0
        } else {
            v
        };
        let moved = train.head + dir * v * dt;
        let arrived = (moved - terminus) * dir >= 0.0;
        // Al llegar queda parado: la curva de frenado lo trae casi a 0.
        let (head, v) = if arrived { (terminus, 0.0) } else { (moved, v) };
        let (before, before_tail) = (train.head, train.tail());
        let was_stopped = train.v == 0.0;
        train.head = head;
        train.v = v;
        let crossed = |p: Meters| (p - before) * dir > 0.0 && (p - head) * dir <= 0.0;

        // Imanes (COM-06, PZB-01, PZB-04, PZB-05, PZB-08).
        if let Some(a) = ahead {
            let actual = signal_of(a.signal.protects);
            if !train.etcs
                && crossed(a.signal.position - dir * MAGNET_500)
                && actual.aspect == Aspect::Hp0
            {
                train.pzb = train.pzb.influence_500();
            }
            if crossed(a.signal.position) {
                train = train.pass_signal(actual, a.signal.protects, line, &mut step);
            }
        }

        // Juntas (COM-02) y fin de la marcha a la vista.
        let axles = train.consist.axles;
        let junctions = line.crossed_junctions(train.track, before, head);
        step.pulses.extend(junctions.iter().map(|&j| AxlePulse {
            track: train.track,
            junction: j,
            axles: 1,
            passage: Passage::First,
        }));
        // La marcha a la vista termina al entrar en un cantón distinto del que la autorizó.
        let left_sight = train.sight.filter(|&a| {
            junctions.iter().any(|&j| {
                line.junction_cantons(train.track, j)
                    .1
                    .is_some_and(|c| c != a)
            })
        });
        if let Some(a) = left_sight {
            train.sight = None;
            train.pzb = train.pzb.end_befehl();
            step.notes.push(format!(
                "{}: fin de la marcha a la vista tras {}",
                train.label(),
                line.canton_name(a)
            ));
        }
        let tail = train.tail();
        let rest = |j| AxlePulse {
            track: train.track,
            junction: j,
            axles: axles.saturating_sub(1),
            passage: Passage::Rest,
        };
        step.pulses.extend(
            line.crossed_junctions(train.track, before_tail, tail)
                .into_iter()
                .map(rest),
        );

        // Vigilar (PZB-02, PZB-03, PZB-06, PZB-07).
        let next_clear = train
            .ahead(line)
            .filter(|a| a.distance <= params.signal_sighting)
            .is_some_and(|a| signal_of(a.signal.protects).aspect != Aspect::Hp0);
        let (pzb, event) = if train.etcs {
            // El ETCS 2 solo mantiene o libera el frenado de emergencia y vigila su curva de
            // urgencia hasta el final de la autorización (ETC-04).
            let (pzb, event) = train.pzb.hold(v, dt);
            let remaining = etcs_end
                .filter(|(_, state)| !state.zs1)
                .map(|(d, _)| d - (head - before).abs());
            let overspeed = pzb.forced.is_none()
                && remaining.is_some_and(|d| {
                    kmh(v)
                        > kmh((2.0 * planned.emergency_brake * d.max(0.0)).sqrt())
                            + ETCS_EMERGENCY_MARGIN_KMH
                });
            if overspeed {
                let (pzb, event) = pzb.etcs_trip(ForcedCause::EtcsSpeed, v);
                (pzb, Some(event))
            } else {
                (pzb, event)
            }
        } else {
            train
                .pzb
                .supervise(v, dt, (head - before).abs(), next_clear, params.reaction)
        };
        train.pzb = pzb;
        let canton = line.canton_at(train.track, train.head);
        // Al llegar al desvío de entrada lo toma (GEO-07).
        train.siding_track = berth(&train)
            .filter(|&(c, entry, _)| canton == Some(c) && entry <= 0.0)
            .map(|(c, ..)| c)
            .or(train.siding_track);
        // El viaje avanza al entrar en un cantón (TRN-08).
        if let Some(c) = canton {
            train.itinerary = train.itinerary.reach(c);
        }
        match event {
            Some(PzbEvent::Forced {
                cause,
                v_kmh,
                limit_kmh,
            }) => {
                step.calls.push(Call::Forced { cause, canton });
                if cause.needs_order() {
                    step.calls.push(Call::RequestWrittenOrder { canton });
                }
                step.notes.push(format!(
                    "{}: {} por {} a {v_kmh:.0} km/h (límite {limit_kmh:.0})",
                    train.label(),
                    cause.brake(),
                    cause
                ));
            }
            Some(PzbEvent::Released) => step.notes.push(format!(
                "{}: Zwangsbremsung liberada (Freitaste)",
                train.label()
            )),
            None => {}
        }

        // Detenido en el punto de parada de su apartadero, entra en él (TRN-10).
        if let Some((c, ..)) = berth(&train).filter(|&(c, _, end)| {
            v == 0.0 && canton == Some(c) && end <= STOP_BEFORE_SIGNAL + SIDING_TOLERANCE
        }) {
            train.berth = Berth::Aside;
            step.calls.push(Call::InSiding { canton: c });
            step.notes.push(format!(
                "{} entra en el apartadero de {}",
                train.label(),
                line.canton_name(c)
            ));
        }

        // Estado, paradas y llamadas (COM-09).
        let seen_now = train
            .ahead(line)
            .filter(|a| a.distance <= params.signal_sighting)
            .map(|a| signal_of(a.signal.protects));
        train.status = train.status_for(seen_now, train.ahead(line).is_some());
        let name = canton.map_or_else(String::new, |c| line.canton_name(c));
        if v == 0.0 && !was_stopped && !arrived {
            step.notes.push(format!(
                "{} detenido en {name}: {}",
                train.label(),
                train.status.text(true)
            ));
        } else if v > 0.0 && was_stopped {
            let verb = if train.itinerary.travelled(before) > 0.0 {
                "reanuda"
            } else {
                "inicia"
            };
            step.notes
                .push(format!("{} {verb} la marcha en {name}", train.label()));
        }
        let waiting = v == 0.0
            && matches!(
                train.status,
                DrivingStatus::Hp0 | DrivingStatus::MovementAuthorityEnd
            )
            && train
                .ahead(line)
                .is_some_and(|a| a.distance <= params.signal_sighting);
        train.waiting_for = if waiting { train.waiting_for + dt } else { 0.0 };
        if !waiting {
            train.called_waiting = false;
        } else if train.waiting_for >= params.waiting_call && !train.called_waiting {
            train.called_waiting = true;
            step.calls.push(Call::WaitingAtSignal { canton });
        }

        // Llegada (TRN-05).
        if arrived {
            step.pulses.extend(
                line.crossed_junctions(train.track, train.tail(), train.head)
                    .into_iter()
                    .map(rest),
            );
            if let Some(station) = line.terminus(train.track).map(|s| s.code) {
                step.calls.push(Call::Arrived { station });
                step.notes
                    .push(format!("{} llega a {station}", train.label()));
            }
            train.finished = true;
        }
        (train, step)
    }

    /// Pasa una señal con su estado real: 1000 Hz en Ks 2, tecla de orden con Zs 1,
    /// Zwangsbremsung de 2000 Hz en Hp 0 sin ella; y aprende lo que anuncia (COM-05, COM-06).
    fn pass_signal(
        mut self,
        actual: SignalState,
        protects: CantonId,
        line: &Line,
        step: &mut Step,
    ) -> Train {
        self.pzb = self.pzb.signal_passed();
        if self.etcs {
            return self.pass_signal_etcs(actual, protects, line, step);
        }
        match actual.aspect {
            Aspect::Ks1 => {
                self.announced = Announcement::NotHp0;
                self.after_ks2 = false;
            }
            Aspect::Ks2 => {
                self.pzb = self.pzb.influence_1000();
                self.announced = Announcement::Hp0;
                self.after_ks2 = true;
            }
            Aspect::Hp0 if actual.zs1 => {
                self.pzb = self.pzb.befehl();
                self.announced = Announcement::Hp0;
                self.sight = Some(protects);
                step.notes.push(format!(
                    "{} rebasa con Zs 1 la señal de {}: marcha a la vista",
                    self.label(),
                    line.canton_name(protects)
                ));
            }
            Aspect::Hp0 => {
                let (pzb, event) = self.pzb.influence_2000(self.v);
                self.pzb = pzb;
                self.announced = Announcement::Hp0;
                let PzbEvent::Forced { cause, v_kmh, .. } = event else {
                    return self;
                };
                let canton = Some(protects);
                step.calls.push(Call::Forced { cause, canton });
                step.calls.push(Call::RequestWrittenOrder { canton });
                step.notes.push(format!(
                    "{} rebasa en Hp 0 la señal de {} a {v_kmh:.0} km/h: Zwangsbremsung 2000 Hz",
                    self.label(),
                    line.canton_name(protects)
                ));
            }
        }
        self
    }

    /// Pasa una señal con ETCS 2: no hay imanes ni anuncios. Con Zs 1 sigue a la vista; en Hp 0
    /// sin ella ha rebasado el final de su autorización y frena de emergencia (ETC-05).
    fn pass_signal_etcs(
        mut self,
        actual: SignalState,
        protects: CantonId,
        line: &Line,
        step: &mut Step,
    ) -> Train {
        match (actual.aspect, actual.zs1) {
            (Aspect::Ks1 | Aspect::Ks2, _) => {}
            (Aspect::Hp0, true) => {
                self.sight = Some(protects);
                step.notes.push(format!(
                    "{} rebasa con Zs 1 la señal de {}: marcha a la vista",
                    self.label(),
                    line.canton_name(protects)
                ));
            }
            (Aspect::Hp0, false) => {
                let (pzb, event) = self.pzb.etcs_trip(ForcedCause::EtcsAuthority, self.v);
                self.pzb = pzb;
                let PzbEvent::Forced { cause, v_kmh, .. } = event else {
                    return self;
                };
                let canton = Some(protects);
                step.calls.push(Call::Forced { cause, canton });
                step.calls.push(Call::RequestWrittenOrder { canton });
                step.notes.push(format!(
                    "{} rebasa el final de su autorización en la señal de {} a {v_kmh:.0} km/h: {} ETCS",
                    self.label(),
                    line.canton_name(protects),
                    cause.brake().to_lowercase()
                ));
            }
        }
        self
    }

    /// El aspecto con el que conduce: el que ve o, si no lo ve, el anunciado; tras un Ks 1, como
    /// ante un Ks 2 (COM-05). En una bajada fuerte eso lo hace frenar antes de ver la señal, a
    /// propósito: visto a 1000 m, un Ks 2 ya no da tiempo a llegar a la velocidad que pide
    /// (TRN-14).
    fn expected(&self, seen: Option<SignalState>) -> SignalState {
        seen.unwrap_or(SignalState {
            aspect: match self.announced {
                Announcement::Hp0 => Aspect::Hp0,
                Announcement::NotHp0 => Aspect::Ks2,
            },
            zs1: false,
        })
    }

    fn status_for(&self, seen: Option<SignalState>, has_signal: bool) -> DrivingStatus {
        match (self.driving_status(seen, has_signal), self.berth) {
            (
                DrivingStatus::Ks1
                | DrivingStatus::Ks2
                | DrivingStatus::MovementAuthority
                | DrivingStatus::MovementAuthorityEnd,
                Berth::Heading(_),
            ) => DrivingStatus::Siding,
            (status, _) => status,
        }
    }

    /// El estado sin contar que vaya camino del apartadero.
    fn driving_status(&self, seen: Option<SignalState>, has_signal: bool) -> DrivingStatus {
        let expected = self.expected(seen);
        if self
            .pzb
            .forced
            .is_some_and(|f| f.cause == ForcedCause::Magnet2000)
        {
            DrivingStatus::AwaitingOrder
        } else if let Some(forced) = self.pzb.forced {
            DrivingStatus::Forced(forced.cause)
        } else if self.stop_order {
            DrivingStatus::StopOrder
        } else if self.berth == Berth::Aside {
            DrivingStatus::Siding
        } else if self.sight.is_some() || (expected.aspect == Aspect::Hp0 && expected.zs1) {
            DrivingStatus::Sight
        } else if self.etcs {
            self.etcs_status()
        } else if !has_signal {
            DrivingStatus::Ks1
        } else {
            match (seen.map(|s| s.aspect), self.announced) {
                (Some(Aspect::Ks1), _) | (None, Announcement::NotHp0) => DrivingStatus::Ks1,
                (Some(Aspect::Ks2), _) => DrivingStatus::Ks2,
                (Some(Aspect::Hp0), _) | (None, Announcement::Hp0) => DrivingStatus::Hp0,
            }
        }
    }

    /// El estado con ETCS 2: frena hasta el final de su autorización cuando ya está a la
    /// distancia en que tendría que empezar a frenar (con un 20 % y 100 m de holgura), y si no,
    /// va con la autorización libre (ETC-03).
    fn etcs_status(&self) -> DrivingStatus {
        let braking = self.v * self.v / (2.0 * self.kind.spec().service_brake);
        match self.ma {
            Some(d) if d <= 1.2 * braking + STOP_BEFORE_SIGNAL + 100.0 => {
                DrivingStatus::MovementAuthorityEnd
            }
            Some(_) | None => DrivingStatus::MovementAuthority,
        }
    }

    /// La velocidad objetivo: el mínimo de todas las restricciones (especificación, c).
    fn target(&self, spec: &TrainType, look: &Lookahead) -> Mps {
        let Lookahead {
            ahead,
            seen,
            gap,
            siding,
            etcs_end,
            vmax,
            ceiling,
        } = *look;
        if self.pzb.forced.is_some() || self.stop_order || self.berth == Berth::Aside {
            return 0.0;
        }
        let b = spec.service_brake;
        let margin = DRIVER_MARGIN_KMH;
        // curva(vt, d) = √(vt² + 2·b·d), con vt en km/h.
        let curve =
            |vt_kmh: f64, d: Meters| (mps(vt_kmh.max(0.0)).powi(2) + 2.0 * b * d.max(0.0)).sqrt();
        let c1000 = spec.zugart.curve_1000();
        let c500 = spec.zugart.curve_500();
        let expected = self.expected(seen);
        // Con ETCS 2 solo cuenta el final de la autorización; con PZB, la señal que ve.
        let etcs_signal = etcs_end.map(|(d, state)| {
            if state.zs1 {
                curve(SIGHT_KMH, d)
            } else {
                curve(0.0, d - STOP_BEFORE_SIGNAL)
            }
        });
        let signal = ahead.filter(|_| !self.etcs).map(|a| {
            let d = a.distance;
            let approach_500 = if d > MAGNET_500 {
                curve(c500.from - margin, d - MAGNET_500)
                    .min(curve(c500.to - margin, d - (MAGNET_500 - CURVE_500)))
            } else {
                f64::INFINITY
            };
            match expected.aspect {
                Aspect::Ks1 => f64::INFINITY,
                Aspect::Ks2 => {
                    // Llegar a la señal a vm para seguir bajo la curva de 1000 Hz.
                    let vm = if 3.6 * b >= (c1000.from - c1000.to) / c1000.seconds {
                        c1000.from - margin
                    } else {
                        c1000.to - margin + 3.6 * b * c1000.seconds
                    };
                    curve(vm, d)
                }
                Aspect::Hp0 if expected.zs1 => curve(SIGHT_KMH, d).min(approach_500),
                Aspect::Hp0 => curve(0.0, d - STOP_BEFORE_SIGNAL).min(approach_500),
            }
        });
        let m1000 = self.pzb.m1000.map(|m| {
            if m.restrictive {
                mps(40.0)
            } else if m.elapsed < c1000.seconds {
                let limit = self.pzb.limit_1000().unwrap_or(c1000.to);
                mps((limit - margin).min(c1000.to - margin + 3.6 * b * (c1000.seconds - m.elapsed)))
            } else {
                mps(c1000.to - margin)
            }
        });
        let m500 = self.pzb.m500.map(|m| {
            if m.restrictive {
                mps(20.0)
            } else {
                let limit = mps(self.pzb.limit_500().unwrap_or(c500.to) - margin);
                if m.distance < CURVE_500 {
                    limit.min(curve(c500.to - margin, CURVE_500 - m.distance))
                } else {
                    limit
                }
            }
        });
        let sight = (self.sight.is_some() || self.pzb.befehl).then(|| {
            gap.map_or(mps(SIGHT_KMH), |g| {
                mps(SIGHT_KMH).min(curve(0.0, g - SIGHT_GAP))
            })
        });
        let heading = siding.is_some();
        let siding =
            siding.map(|(entry, stop)| curve(SIDING_KMH - margin, entry).min(curve(0.0, stop)));
        let target = [
            Some(vmax),
            etcs_signal,
            signal,
            m1000,
            m500,
            sight,
            siding,
            Some(ceiling),
        ]
        .into_iter()
        .flatten()
        .fold(f64::INFINITY, f64::min);
        // Hacia el apartadero la parada no se abre nunca: quien se detiene antes debe poder
        // llegar hasta ella, dentro de su límite.
        if self.after_ks2 && expected.aspect == Aspect::Hp0 && !heading {
            target.min(self.v)
        } else {
            target
        }
    }
}

/// Lo que se añade a la distancia de frenado en la bajada más fuerte al mirar la rampa de
/// delante: lo que se recorre en un paso y la parada 40 m antes de la señal, con holgura.
const SLOPE_WINDOW_MARGIN: Meters = 1_000.0;

/// La pendiente en `p`, en el sentido de la marcha y en tanto por uno: la rampa de escenario de
/// su tramo (ETC-07) más la del perfil de la línea (TRN-14).
fn slope_at(line: &Line, trackside: &Trackside, track: Track, p: Meters) -> f64 {
    line.canton_at(track, p)
        .and_then(|c| line.canton(c))
        .map_or(0.0, |c| trackside.slope(c.section).along(track))
        + line.profile().slope_at(track, p)
}

/// Hasta dónde puede necesitar frenar un tren a `v`: su distancia de frenado en la bajada más
/// fuerte que se puede elegir, con un margen.
fn braking_window(spec: &TrainType, v: Mps) -> Meters {
    let worst = spec.on_slope(-STEEPEST).service_brake;
    v * v / (2.0 * worst) + SLOPE_WINDOW_MARGIN
}

/// La peor rampa para frenar, la menor en el sentido de la marcha, entre `from` y `window`
/// metros por delante (ETC-07): con ella se calculan las curvas, que así valen en todo el
/// camino que puede hacer falta. Con las del perfil de la línea es igual (TRN-14). Sin rampas, es 0.
fn worst_slope_ahead(
    line: &Line,
    trackside: &Trackside,
    track: Track,
    from: Meters,
    window: Meters,
) -> f64 {
    let to = from + track.direction() * window;
    let (low, high) = (from.min(to), from.max(to));
    line.stations()
        .windows(2)
        .enumerate()
        .filter(|(_, ends)| ends[0].pk < high && ends[1].pk > low)
        .map(|(section, _)| trackside.slope(section).along(track))
        .reduce(f64::min)
        .unwrap_or(0.0)
        + line.profile().worst_between(track, low, high)
}

/// La velocidad con la que, frenando a `b` en pasos de `dt`, se detiene justo a `d` metros
/// (TRN-05): la `v` de `v²/2b + v·dt/2 = d`. Con `curva(0, d)` a secas, cada paso avanza un poco
/// de más y el tren llegaría todavía a unos 8 km/h.
fn arrival_speed(d: Meters, b: f64, dt: f64) -> Mps {
    let half_step = b * dt / 2.0;
    (half_step.powi(2) + 2.0 * b * d.max(0.0)).sqrt() - half_step
}

/// La velocidad de un tren en km/h, redondeada, para la pantalla.
pub fn speed_kmh(v: Mps) -> f64 {
    kmh(v).round()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::interlocking::{Command, Input, Interlocking, Output};
    use crate::domain::line::JunctionId;
    use crate::domain::profile::Profile;
    use crate::domain::rolling_stock::{Grade, consist};
    use crate::domain::signals::DARK;
    use crate::fixtures::line;
    use jiff::Timestamp;
    use std::sync::Arc;

    const DT: f64 = 0.25;

    /// Un tren en `head` que ya va a `speed_kmh`.
    fn train_at(kind: TrainKind, track: Track, head: Meters, speed_kmh: f64) -> Train {
        let line = line();
        let from = line
            .canton_at(track, head)
            .expect("el tren está en la línea");
        let spec = TrainSpec {
            number: TrainNumber(if track == Track::V1 { 101 } else { 102 }),
            kind,
            track,
            consist: consist(kind, Grade::default()),
            head,
            itinerary: Itinerary::plan(&line, track, from, head),
            announced: Announcement::Hp0,
        };
        Train {
            v: mps(speed_kmh),
            ..Train::new(&spec)
        }
    }

    fn clear(line: &Line) -> Trackside {
        Interlocking::new(Arc::new(line.clone())).trackside()
    }

    /// Una vía con todas las señales en Ks 1 salvo las indicadas.
    fn trackside(line: &Line, overrides: &[(Track, usize, SignalState)]) -> Trackside {
        let n = line.cantons().len();
        let mut tracks = [
            vec![
                SignalState {
                    aspect: Aspect::Ks1,
                    zs1: false
                };
                n
            ],
            vec![
                SignalState {
                    aspect: Aspect::Ks1,
                    zs1: false
                };
                n
            ],
        ];
        overrides
            .iter()
            .for_each(|&(track, b, s)| tracks[track.index()][b] = s);
        Trackside::new(tracks)
    }

    fn hp0(zs1: bool) -> SignalState {
        SignalState {
            aspect: Aspect::Hp0,
            zs1,
        }
    }

    /// Hace correr un tren `seconds` con una vía fija, y junta lo que produce.
    fn run(train: Train, line: &Line, side: &Trackside, seconds: f64) -> (Train, Step) {
        let params = DriverParams::default();
        let steps = (seconds / DT).round() as usize;
        (0..steps).fold((train, Step::default()), |(train, mut all), _| {
            if train.finished {
                return (train, all);
            }
            let (train, step) = train.tick(line, &params, DT, &[], side, None);
            all.pulses.extend(step.pulses);
            all.calls.extend(step.calls);
            all.notes.extend(step.notes);
            (train, all)
        })
    }

    #[test]
    fn accelerates_to_the_line_maximum_on_a_clear_line() {
        let line = line();
        let train = train_at(TrainKind::Intercity, Track::V1, 314.5, 60.0);
        let (train, step) = run(train, &line, &clear(&line), 180.0);
        assert!(
            (speed_kmh(train.v) - 160.0).abs() < 1e-9,
            "{}",
            kmh(train.v)
        );
        assert_eq!(train.status, DrivingStatus::Ks1);
        assert!(step.calls.is_empty());
        assert!(step.pulses.iter().all(|p| p.track == Track::V1));
        let firsts = step
            .pulses
            .iter()
            .filter(|p| p.passage == Passage::First)
            .count();
        let rests = step
            .pulses
            .iter()
            .filter(|p| p.passage == Passage::Rest)
            .count();
        assert!(firsts >= rests && firsts - rests <= 1, "{firsts} / {rests}");
        assert!(
            step.pulses
                .iter()
                .filter(|p| p.passage == Passage::Rest)
                .all(|p| p.axles == 47)
        );
    }

    #[test]
    fn com_05_the_first_signal_counts_as_hp0_until_the_driver_sees_it() {
        let line = line();
        let train = train_at(TrainKind::Intercity, Track::V1, 314.5, 0.0);
        assert_eq!(train.status, DrivingStatus::Hp0);
        let side = trackside(&line, &[(Track::V1, 1, hp0(false))]);
        let (train, step) = run(train, &line, &side, 300.0);
        assert_eq!(train.v, 0.0);
        let gap = 2_500.0 - train.head;
        assert!(
            (35.0..=45.0).contains(&gap),
            "se detiene a {gap} m de la señal"
        );
        assert_eq!(train.status, DrivingStatus::Hp0);
        assert!(
            step.notes
                .iter()
                .any(|n| n == "IC 101 detenido en MPA–ARJ C01: Detenido ante Hp 0"),
            "{:?}",
            step.notes
        );
        assert!(train.pzb.m500.is_some_and(|m| m.restrictive));
        assert!(step.calls.iter().all(|c| !matches!(c, Call::Forced { .. })));
    }

    /// La bajada más fuerte del perfil por la vía 1, de 7,2 ‰, y su primera señal.
    const STEEP_DESCENT: (Meters, Meters) = (267_400.0, 277_400.0);
    const STEEP_SIGNAL: Meters = 269_900.0;

    /// Un tren a 160 km/h en `head`, en la vía 1, que viene de un Ks 1.
    fn after_ks1(kind: TrainKind, head: Meters) -> Train {
        Train {
            announced: Announcement::NotHp0,
            ..train_at(kind, Track::V1, head, 160.0)
        }
    }

    #[test]
    fn trn_14_only_on_a_steep_descent_the_driver_brakes_before_seeing_a_clear_signal() {
        let steep = line();
        let flat = line().with_profile(Profile::default());
        let params = DriverParams::default();
        // La velocidad mínima en la bajada, con todas las señales en Ks 1.
        let slowest = |kind, line: &Line| {
            let side = trackside(line, &[]);
            let start = after_ks1(kind, STEEP_DESCENT.0 + 100.0);
            std::iter::successors(Some(start), |train| {
                Some(train.clone().tick(line, &params, DT, &[], &side, None).0)
            })
            .take(5_000)
            .take_while(|train| train.head < STEEP_DESCENT.1)
            .map(|train| kmh(train.v))
            .fold(f64::INFINITY, f64::min)
        };
        [
            ("Intercity, bajada", TrainKind::Intercity, &steep, 156.5),
            ("Alvia, bajada", TrainKind::Alvia, &steep, 156.5),
            ("Regional, bajada", TrainKind::Regional, &steep, 160.0),
            ("Intercity, llano", TrainKind::Intercity, &flat, 160.0),
            ("Alvia, llano", TrainKind::Alvia, &flat, 160.0),
        ]
        .into_iter()
        .for_each(|(case, kind, line, expected)| {
            let found = slowest(kind, line);
            assert!((found - expected).abs() < 0.2, "{case}: {found} km/h");
        });
    }

    #[test]
    fn trn_14_on_a_steep_descent_a_ks2_first_braked_for_at_1000_m_ends_in_a_forced_stop() {
        let line = line();
        let protects = line
            .canton_at(Track::V1, STEEP_SIGNAL + 1.0)
            .expect("la señal protege un cantón");
        let ks2 = SignalState {
            aspect: Aspect::Ks2,
            zs1: false,
        };
        let side = trackside(&line, &[(Track::V1, protects.0, ks2)]);
        // Desde 1000 m, a 160 km/h: lo que haría sin la precaución de COM-05.
        [
            ("con la precaución", 2_400.0, false),
            ("a 160 km/h hasta verla", 1_000.0, true),
        ]
        .into_iter()
        .for_each(|(case, before, forced)| {
            [TrainKind::Intercity, TrainKind::Alvia]
                .into_iter()
                .for_each(|kind| {
                    let train = after_ks1(kind, STEEP_SIGNAL - before);
                    let (_, step) = run(train, &line, &side, 120.0);
                    let found = step.calls.iter().any(|c| {
                        matches!(
                            c,
                            Call::Forced {
                                cause: ForcedCause::Curve1000,
                                ..
                            }
                        )
                    });
                    assert_eq!(found, forced, "{case}, {kind:?}: {:?}", step.calls);
                });
        });
    }

    #[test]
    fn com_09_a_driver_waiting_at_hp0_calls_once() {
        let line = line();
        let train = train_at(TrainKind::Regional, Track::V2, 2_600.0, 0.0);
        let side = trackside(&line, &[(Track::V2, 0, hp0(false))]);
        let (_, step) = run(train, &line, &side, 400.0);
        let calls: Vec<&Call> = step
            .calls
            .iter()
            .filter(|c| matches!(c, Call::WaitingAtSignal { .. }))
            .collect();
        assert_eq!(
            calls,
            vec![&Call::WaitingAtSignal {
                canton: Some(CantonId(1))
            }]
        );
    }

    #[test]
    fn pzb_01_a_ks2_starts_the_1000_hz_monitor_and_the_train_stops_at_the_next_hp0() {
        let line = line();
        let train = train_at(TrainKind::Intercity, Track::V1, 314.5, 0.0);
        let ks2 = SignalState {
            aspect: Aspect::Ks2,
            zs1: false,
        };
        let side = trackside(&line, &[(Track::V1, 2, ks2), (Track::V1, 3, hp0(false))]);
        let (train, step) = run(train, &line, &side, 400.0);
        assert_eq!(train.v, 0.0);
        let gap = 7_500.0 - train.head;
        assert!((35.0..=45.0).contains(&gap), "{gap}");
        assert!(
            step.calls.iter().all(|c| !matches!(c, Call::Forced { .. })),
            "{:?}",
            step.notes
        );
    }

    #[test]
    fn com_06_a_signal_that_drops_to_hp0_too_late_brakes_the_train_at_2000_hz() {
        let line = line();
        let train = train_at(TrainKind::Intercity, Track::V1, 1_900.0, 160.0);
        let train = Train {
            announced: Announcement::NotHp0,
            ..train
        };
        let (train, _) = run(train, &line, &clear(&line), 0.2);
        let (train, step) = run(
            train,
            &line,
            &trackside(&line, &[(Track::V1, 1, hp0(false))]),
            60.0,
        );
        assert!(train.pzb.awaiting_order());
        assert_eq!(train.status, DrivingStatus::AwaitingOrder);
        assert_eq!(train.v, 0.0);
        assert!(step.calls.contains(&Call::RequestWrittenOrder {
            canton: Some(CantonId(1))
        }));
        assert!(
            step.notes
                .iter()
                .any(|n| n.starts_with("IC 101 rebasa en Hp 0 la señal de MPA–ARJ C02")),
            "{:?}",
            step.notes
        );
        let written = OrderMessage {
            seq: 1,
            order: Order::WrittenOrder,
        };
        let (train, step) = train.tick(
            &line,
            &DriverParams::default(),
            DT,
            &[written],
            &clear(&line),
            None,
        );
        assert_eq!(
            step.calls[0],
            Call::Ack {
                seq: 1,
                order: Order::WrittenOrder
            }
        );
        assert!(!train.pzb.awaiting_order());
        assert_eq!(train.status, DrivingStatus::Sight);
        let (train, step) = run(train, &line, &clear(&line), 400.0);
        assert!(
            train.sight.is_none(),
            "la marcha a la vista acaba en el cantón siguiente"
        );
        assert!(
            step.notes
                .iter()
                .any(|n| n == "IC 101: fin de la marcha a la vista tras MPA–ARJ C02")
        );
    }

    #[test]
    fn pzb_08_with_zs1_the_train_passes_hp0_at_sight_speed() {
        let line = line();
        let train = train_at(TrainKind::Regional, Track::V1, 1_000.0, 100.0);
        let side = trackside(&line, &[(Track::V1, 1, hp0(true))]);
        let (train, step) = run(train, &line, &side, 90.0);
        assert!(train.head > 2_500.0, "{}", train.head);
        assert!(kmh(train.v) <= 40.5, "{}", kmh(train.v));
        assert_eq!(train.status, DrivingStatus::Sight);
        assert!(train.pzb.befehl);
        assert!(
            step.calls.iter().all(|c| !matches!(c, Call::Forced { .. })),
            "{:?}",
            step.notes
        );
        assert!(
            step.notes
                .iter()
                .any(|n| n == "RE 101 rebasa con Zs 1 la señal de MPA–ARJ C02: marcha a la vista")
        );
    }

    #[test]
    fn com_07_in_sight_running_the_driver_stops_200_m_behind_the_train_ahead() {
        let line = line();
        let train = Train {
            sight: Some(CantonId(1)),
            ..train_at(TrainKind::Regional, Track::V1, 2_600.0, 40.0)
        };
        let params = DriverParams::default();
        let side = clear(&line);
        let tail_ahead = 3_400.0;
        let (train, _) = (0..1_000).fold((train, Step::default()), |(t, s), _| {
            let (t, _) = t.tick(&line, &params, DT, &[], &side, Some(tail_ahead));
            (t, s)
        });
        assert_eq!(train.v, 0.0);
        let gap = tail_ahead - train.head;
        assert!((195.0..=205.0).contains(&gap), "{gap}");
    }

    #[test]
    fn com_08_orders_are_acknowledged_and_duplicates_only_repeated() {
        let line = line();
        let side = clear(&line);
        let params = DriverParams::default();
        let train = train_at(TrainKind::Alvia, Track::V1, 30_000.0, 100.0);
        let stop = OrderMessage {
            seq: 7,
            order: Order::Stop,
        };
        let (train, step) = train.tick(&line, &params, DT, &[stop], &side, None);
        assert_eq!(
            step.calls,
            vec![Call::Ack {
                seq: 7,
                order: Order::Stop
            }]
        );
        assert_eq!(train.status, DrivingStatus::StopOrder);
        let (train, step) = run(train, &line, &side, 60.0);
        assert_eq!(train.v, 0.0);
        assert!(step.notes.iter().any(|n| n.ends_with("Parado por orden")));
        let proceed = OrderMessage {
            seq: 8,
            order: Order::Proceed,
        };
        let (train, step) = train.tick(&line, &params, DT, &[proceed, stop], &side, None);
        assert!(
            !train.stop_order,
            "la parada repetida no se ejecuta otra vez"
        );
        assert!(train.v > 0.0);
        assert!(
            step.notes
                .iter()
                .any(|n| n.starts_with("AV 101 reanuda la marcha"))
        );
    }

    #[test]
    fn com_10_a_withdrawn_train_leaves_without_counting_its_axles() {
        let line = line();
        let train = train_at(TrainKind::Coal, Track::V2, 100_000.0, 50.0);
        let withdraw = OrderMessage {
            seq: 1,
            order: Order::Withdraw,
        };
        let (train, step) = train.tick(
            &line,
            &DriverParams::default(),
            DT,
            &[withdraw],
            &clear(&line),
            None,
        );
        assert!(train.finished);
        assert!(step.pulses.is_empty());
        assert_eq!(
            step.calls,
            vec![
                Call::Ack {
                    seq: 1,
                    order: Order::Withdraw
                },
                Call::Left { pk: 100_000.0 }
            ]
        );
        assert_eq!(
            step.notes,
            vec![String::from("CAR 102 retirado de la línea")]
        );
    }

    #[test]
    fn trn_05_every_train_brakes_to_a_stop_at_the_terminus() {
        // Llana: en una rampa, el freno de servicio es el del tipo más la gravedad (TRN-14).
        let line = line().with_profile(Profile::default());
        let side = clear(&line);
        let params = DriverParams::default();
        TrainKind::ALL.into_iter().for_each(|kind| {
            let spec = kind.spec();
            let vmax = kmh(line.vmax(&spec));
            let start = train_at(kind, Track::V2, 5_000.0, vmax);
            // La velocidad antes de cada iteración, hasta que llega.
            let speeds: Vec<Mps> = std::iter::successors(Some(start), |train| {
                (!train.finished).then(|| {
                    let (next, _) = train.clone().tick(&line, &params, DT, &[], &side, None);
                    next
                })
            })
            .take(5_000)
            .map(|train| train.v)
            .collect();
            let [.., before, arrived] = speeds[..] else {
                panic!("{kind:?}: no avanza");
            };
            assert_eq!(arrived, 0.0, "{kind:?}");
            assert!(kmh(before) < 2.0, "{kind:?}: llega a {} km/h", kmh(before));
            // Con el freno de servicio, nunca el de urgencia.
            let hardest = speeds[..speeds.len() - 1]
                .windows(2)
                .map(|w| (w[0] - w[1]) / DT)
                .fold(0.0, f64::max);
            assert!(
                hardest <= spec.service_brake + 1e-9,
                "{kind:?}: frena a {hardest} m/s²"
            );
        });
    }

    #[test]
    fn trn_05_arriving_closes_the_count_and_ends_the_train() {
        let line = line();
        let train = train_at(TrainKind::Regional, Track::V2, 1_000.0, 100.0);
        let (train, step) = run(train, &line, &clear(&line), 120.0);
        assert!(train.finished);
        assert_eq!((train.head, train.v), (0.0, 0.0));
        assert!(step.calls.contains(&Call::Arrived { station: "MPA" }));
        assert_eq!(step.notes, ["RE 102 llega a MPA"]);
        let last: Vec<&AxlePulse> = step
            .pulses
            .iter()
            .filter(|p| p.junction == JunctionId(0))
            .collect();
        assert_eq!(last.len(), 2, "primer eje y resto en la junta del extremo");
        assert_eq!(last[1].axles, 9);
    }

    #[test]
    fn trn_08_the_train_marks_each_canton_it_enters() {
        let line = line();
        // Un regional por vía 2 desde el cantón 2 hasta Madrid.
        let train = train_at(TrainKind::Regional, Track::V2, 6_000.0, 100.0);
        assert_eq!(train.body().itinerary.visited(), [CantonId(2)]);
        let (train, _) = run(train, &line, &clear(&line), 60.0);
        assert_eq!(train.body().itinerary.visited(), [CantonId(2), CantonId(1)]);
        assert_eq!(train.itinerary.pending(), [CantonId(0)]);
        let (train, _) = run(train, &line, &clear(&line), 300.0);
        assert!(train.finished);
        assert_eq!(train.itinerary.visited().len(), 3);
        assert!(train.itinerary.pending().is_empty());
    }

    #[test]
    fn com_04_a_dark_line_stops_every_train() {
        let line = line();
        let train = train_at(TrainKind::Coal, Track::V1, 400.0, 0.0);
        let (train, _) = run(train, &line, &Trackside::dark(), 400.0);
        assert_eq!(train.v, 0.0);
        assert!(train.head < 2_500.0 - 35.0);
        assert_eq!(Trackside::dark().signal(Track::V1, CantonId(1)), DARK);
    }

    #[test]
    fn the_interlocking_and_the_train_agree_on_the_axle_count() {
        let line = line();
        let il = Interlocking::new(Arc::new(line.clone()));
        let (il, out) = il.handle(
            Input::Command(Command::Insert {
                track: Track::V1,
                canton: CantonId(3),
                kind: TrainKind::Containers,
                grade: Grade::default(),
            }),
            Timestamp::UNIX_EPOCH,
        );
        let Some(Output::Spawn(spec)) = out.first() else {
            panic!("{out:?}");
        };
        let train = Train::new(spec);
        let (_, step) = run(train, &line, &clear(&line), 600.0);
        let il = step.pulses.into_iter().fold(il, |il, p| {
            il.handle(Input::Axle(p), Timestamp::UNIX_EPOCH).0
        });
        let ctc = il.ctc();
        assert_eq!(ctc.tracks[0].occupied.iter().filter(|&&o| o).count(), 1);
        let head = ctc.trains[0]
            .head_canton
            .expect("su cabeza está en la línea");
        assert!(ctc.tracks[0].occupied[head.0]);
    }

    #[test]
    fn each_status_has_its_text() {
        assert_eq!(
            [
                DrivingStatus::AwaitingOrder.text(true),
                DrivingStatus::Forced(ForcedCause::Curve500).text(true),
                DrivingStatus::StopOrder.text(false),
                DrivingStatus::Sight.text(true),
                DrivingStatus::Hp0.text(false),
                DrivingStatus::Ks2.text(false),
                DrivingStatus::Ks1.text(false),
            ],
            [
                "Zwangsbremsung 2000 Hz · espera orden",
                "Zwangsbremsung 500 Hz",
                "Parando por orden",
                "Marcha a la vista",
                "Frenando ante Hp 0",
                "Halt erwarten",
                "Fahrt",
            ]
            .map(String::from)
        );
    }

    fn order(seq: u64, order: Order) -> OrderMessage {
        OrderMessage { seq, order }
    }

    #[test]
    fn trn_10_a_train_stops_in_its_siding_and_only_leaves_when_told() {
        let line = line();
        let side = clear(&line);
        let params = DriverParams::default();
        // El apartadero de ARJ–VCA C02 está en el cantón 20, de 51,2 a 53,7 km: su desvío de
        // entrada a los 52.558 m y su señal a los 53.500 m.
        let train = train_at(TrainKind::Regional, Track::V1, 44_000.0, 120.0);
        let take = order(1, Order::TakeSiding(CantonId(20)));
        let (train, _) = train.tick(&line, &params, DT, &[take], &side, None);
        assert_eq!(train.status, DrivingStatus::Siding);
        assert!(!train.body().aside);
        // Toma el desvío sin superar los 70 km/h, ni dentro. La vía general está en Ks 1: la
        // parada es la del apartadero.
        let mut train = train;
        let mut inside = Vec::new();
        let mut all = Step::default();
        for _ in 0..3_000 {
            let (next, step) = train.tick(&line, &params, DT, &[], &side, None);
            all.calls.extend(step.calls);
            if next.head >= 52_558.0 {
                inside.push(kmh(next.v));
            }
            train = next;
        }
        let step = all;
        assert!(
            inside.first().is_some_and(|&v| v > 60.0 && v <= 70.0),
            "{:?}",
            inside.first()
        );
        assert!(inside.iter().all(|&v| v <= 70.0), "{inside:?}");
        assert_eq!(train.v, 0.0);
        assert!(train.body().aside);
        let left = 53_500.0 - train.head;
        assert!(
            left > 0.0 && left <= STOP_BEFORE_SIGNAL + SIDING_TOLERANCE,
            "{left}"
        );
        assert_eq!(
            step.calls,
            vec![Call::InSiding {
                canton: CantonId(20)
            }]
        );
        assert_eq!(train.status.text(true), "Apartado");
        // «Continuar» no lo saca del apartadero.
        let proceed = order(2, Order::Proceed);
        let (train, _) = train.tick(&line, &params, DT, &[proceed], &side, None);
        let (train, _) = run(train, &line, &side, 60.0);
        assert!(train.v == 0.0 && train.body().aside);
        let leave = order(3, Order::LeaveSiding);
        let (train, _) = train.tick(&line, &params, DT, &[leave], &side, None);
        // Arranca sin la vigilancia de 500 Hz del apartadero.
        assert!(!train.pzb.monitoring(), "{:?}", train.pzb);
        // No pasa de 70 km/h hasta que la cola deja atrás el desvío de salida, 54 m más allá del
        // final del cantón; luego recupera la marcha (TRN-11).
        let mut train = train;
        let mut leaving = Vec::new();
        for _ in 0..1_500 {
            train = train.tick(&line, &params, DT, &[], &side, None).0;
            if train.tail() < 53_754.0 {
                leaving.push(kmh(train.v));
            }
        }
        assert!(!train.body().aside);
        assert!(train.tail() > 53_754.0, "{}", train.head);
        let fastest = leaving.iter().copied().fold(0.0, f64::max);
        assert!(fastest > 60.0 && fastest <= 70.0, "{fastest}");
        assert!(kmh(train.v) > 70.0, "{}", kmh(train.v));
    }

    #[test]
    fn trn_10_a_train_stopped_short_still_reaches_its_siding() {
        let line = line();
        let params = DriverParams::default();
        // Ks 2 a la entrada del apartadero, como lo pone el enclavamiento.
        let side = trackside(
            &line,
            &[(
                Track::V1,
                20,
                SignalState {
                    aspect: Aspect::Ks2,
                    zs1: false,
                },
            )],
        );
        let train = train_at(TrainKind::Regional, Track::V1, 44_000.0, 120.0);
        let take = order(1, Order::TakeSiding(CantonId(20)));
        let (train, _) = train.tick(&line, &params, DT, &[take], &side, None);
        let train = (0..3_000).fold(train, |train, _| {
            if train.head > 53_000.0 {
                train
            } else {
                train.tick(&line, &params, DT, &[], &side, None).0
            }
        });
        assert!(train.head < 53_200.0 && train.v > 0.0);
        let stop = order(2, Order::Stop);
        let (train, _) = train.tick(&line, &params, DT, &[stop], &side, None);
        let (train, _) = run(train, &line, &side, 60.0);
        assert!(train.v == 0.0 && !train.body().aside);
        // Si se anula el apartamiento ahí, sigue hasta pasar la señal de salida.
        let cancel = order(3, Order::LeaveSiding);
        let (cancelled, _) = train
            .clone()
            .tick(&line, &params, DT, &[cancel], &side, None);
        let (cancelled, _) = run(cancelled, &line, &side, 600.0);
        assert!(cancelled.head > 53_700.0, "{}", cancelled.head);
        // Y si continúa, llega al apartadero.
        let proceed = order(3, Order::Proceed);
        let (train, _) = train.tick(&line, &params, DT, &[proceed], &side, None);
        let (train, _) = run(train, &line, &side, 600.0);
        assert!(train.body().aside, "{} {:?}", train.head, train.status);
    }

    #[test]
    fn trn_10_a_siding_left_behind_is_ignored() {
        let line = line();
        let side = clear(&line);
        let train = train_at(TrainKind::Regional, Track::V1, 60_000.0, 100.0);
        let take = order(1, Order::TakeSiding(CantonId(20)));
        let (train, step) = train.tick(&line, &DriverParams::default(), DT, &[take], &side, None);
        assert_eq!(
            step.notes,
            vec![String::from(
                "RE 101: el apartadero de ARJ–VCA C02 ya ha quedado atrás"
            )]
        );
        let (train, _) = run(train, &line, &side, 30.0);
        assert!(train.v > 0.0);
        assert_eq!(train.status, DrivingStatus::Ks1);
    }
}
