//! El enclavamiento: el actor que decide la seguridad de la línea. Recibe por cable los pulsos de
//! los contadores de ejes y las órdenes del puesto de mando, y escribe las señales en la vía.
//!
//! - [`Interlocking::handle`] es su función de transición (IMP-06).
//! - La ocupación sale solo de la cuenta de ejes: un cantón está ocupado si su cuenta no es cero
//!   (COM-02, BLQ-03); libre si no está ocupado ni bloqueado (BLQ-02).
//! - El describidor pasa el número del tren al cantón de delante con el primer eje de cada paso
//!   y empareja el resto de ejes con ese paso (COM-03).
//! - Los aspectos se recalculan en toda la vía tras cada entrada (SEN-02, IMP-08); la Zs 1 se
//!   enciende solo en Hp 0 (SEN-04), se apaga si la señal mejora y se consume con la entrada de
//!   ejes en el cantón protegido (SEN-05).
//! - Expedir e insertar reservan el cantón y piden crear el tren; si no está libre, la expedición
//!   se retiene sin consumir número (TRN-01, TRN-02, TRN-03, IMP-12).
//! - Restablecer los contadores de un tren retirado le quita sus ejes y su número (COM-10).

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use jiff::Timestamp;

use super::itinerary::Itinerary;
use super::line::{CantonId, JunctionId, Line, Protection, Track};
use super::log::LogEntry;
use super::radio::Order;
use super::rolling_stock::{Consist, Grade, TrainKind, consist};
use super::signals::{Announcement, Aspect, SignalState, Trackside};
use super::slope::{Slope, Slopes};
use super::train_id::{TrainNumber, label};
use super::units::{Meters, format_km};

/// Distancia de la cabeza al extremo de la línea al expedir desde origen, sin contar la longitud
/// del tren (TRN-02).
pub const ORIGIN_CLEARANCE: Meters = 5.0;

/// Distancia de la cabeza a la entrada del cantón al insertar, sin contar la longitud (TRN-03).
pub const INSERT_CLEARANCE: Meters = 20.0;

/// Qué parte de un paso de ejes cuenta un pulso: el primer eje, o el resto cuando pasa la cola.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passage {
    First,
    Rest,
}

/// Lo que un contador de ejes envía por cable: cuántos ejes han cruzado su junta (COM-02). No
/// sabe de qué tren son.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxlePulse {
    pub track: Track,
    pub junction: JunctionId,
    pub axles: u32,
    pub passage: Passage,
}

/// Cuántos cantones por delante de la cabeza está, como mínimo, el apartadero que se asigna
/// (TRN-10).
pub const SIDING_AHEAD: usize = 3;
/// Cuántos cantones anteriores deben estar libres para volver a la vía general (TRN-11).
pub const SIDING_APPROACH: usize = 2;

/// En qué punto está un apartamiento (TRN-10, TRN-11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidingStage {
    /// El tren va hacia el apartadero.
    Assigned,
    /// El tren está apartado, fuera de la vía general.
    Occupied,
    /// Apartado y esperando que la vía general quede libre.
    Leaving,
    /// De vuelta en la vía general, hasta que su cabeza deje el cantón.
    Departing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Siding {
    pub canton: CantonId,
    pub stage: SidingStage,
}

/// Las órdenes del puesto de mando al enclavamiento.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Dispatch {
        track: Track,
        kind: TrainKind,
        grade: Grade,
    },
    Insert {
        track: Track,
        canton: CantonId,
        kind: TrainKind,
        grade: Grade,
    },
    ToggleBlock {
        track: Track,
        canton: CantonId,
    },
    ToggleZs1 {
        track: Track,
        protects: CantonId,
    },
    ResetCounters {
        number: TrainNumber,
    },
    /// El operador fija la rampa de un tramo, solo en las líneas con ETCS 2 (ETC-07).
    SetSlope {
        section: usize,
        slope: Slope,
    },
    TakeSiding {
        number: TrainNumber,
    },
    /// El maquinista ha comunicado que está en su apartadero.
    OccupySiding {
        number: TrainNumber,
    },
    LeaveSiding {
        number: TrainNumber,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Axle(AxlePulse),
    Command(Command),
}

/// Lo que necesita el ejecutor para crear un tren reservado.
#[derive(Clone, Debug, PartialEq)]
pub struct TrainSpec {
    pub number: TrainNumber,
    pub kind: TrainKind,
    pub track: Track,
    pub consist: Consist,
    pub head: Meters,
    /// El viaje planificado (TRN-08).
    pub itinerary: Itinerary,
    /// Lo que se le anuncia de la primera señal (COM-05).
    pub announced: Announcement,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    Spawn(TrainSpec),
    Log(LogEntry),
    /// Una orden que el puesto debe dar por radio a un maquinista.
    Radio {
        number: TrainNumber,
        order: Order,
    },
}

/// Lo que el enclavamiento sabe de un tren: lo que se planificó al expedirlo.
#[derive(Clone, Debug, PartialEq)]
pub struct TrainRecord {
    pub number: TrainNumber,
    pub kind: TrainKind,
    pub track: Track,
    pub consist: Consist,
}

impl TrainRecord {
    pub fn label(&self) -> String {
        label(self.kind, self.number)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct TrackState {
    /// La cuenta de ejes de cada cantón (COM-02).
    axles: Vec<i64>,
    blocked: Vec<bool>,
    /// La Zs 1, por cantón protegido (SEN-04).
    zs1: Vec<bool>,
    /// El describidor: los números cuya cabeza está en cada cantón, el primero en cabeza (COM-03).
    heads: Vec<VecDeque<TrainNumber>>,
    /// Los pasos abiertos de cada junta: trenes cuya cabeza la ha cruzado y su cola no.
    passages: BTreeMap<JunctionId, VecDeque<TrainNumber>>,
    /// El aspecto de la señal que protege cada cantón; sin señal, no se usa.
    aspects: Vec<Aspect>,
}

impl TrackState {
    fn new(n: usize) -> TrackState {
        TrackState {
            axles: vec![0; n],
            blocked: vec![false; n],
            zs1: vec![false; n],
            heads: vec![VecDeque::new(); n],
            passages: BTreeMap::new(),
            aspects: vec![Aspect::Ks1; n],
        }
    }

    fn occupied(&self, c: CantonId) -> bool {
        self.axles.get(c.0).is_some_and(|&n| n != 0)
    }

    /// Libre: sin ejes y sin bloqueo; fuera de la línea, libre (BLQ-02, BLQ-04).
    fn free(&self, c: CantonId) -> bool {
        !self.occupied(c) && !self.blocked.get(c.0).copied().unwrap_or(false)
    }

    fn add(&mut self, c: Option<CantonId>, axles: i64) {
        if let Some(count) = c.and_then(|c| self.axles.get_mut(c.0)) {
            *count += axles;
        }
    }
}

/// Una vía tal como la ve el puesto de mando.
#[derive(Clone, Debug, PartialEq)]
pub struct CtcTrack {
    pub occupied: Vec<bool>,
    pub blocked: Vec<bool>,
    pub zs1: Vec<bool>,
    pub aspects: Vec<Aspect>,
    /// Los trenes que ocupan cada cantón según el describidor.
    pub owners: Vec<Vec<TrainNumber>>,
}

/// Un tren tal como lo ve el puesto de mando: sus datos y el cantón de su cabeza.
#[derive(Clone, Debug, PartialEq)]
pub struct CtcTrain {
    pub record: TrainRecord,
    pub head_canton: Option<CantonId>,
    pub siding: Option<Siding>,
}

/// Lo que el enclavamiento indica al puesto de mando: un CTC real no sabe más.
#[derive(Clone, Debug, PartialEq)]
pub struct CtcState {
    pub tracks: [CtcTrack; 2],
    pub trains: Vec<CtcTrain>,
    /// Las rampas que ha elegido el operador (ETC-07): las fija él, no las mide el puesto.
    pub slopes: Slopes,
}

#[derive(Clone, Debug)]
pub struct Interlocking {
    line: Arc<Line>,
    tracks: [TrackState; 2],
    trains: BTreeMap<TrainNumber, TrainRecord>,
    sidings: BTreeMap<TrainNumber, Siding>,
    slopes: Slopes,
    next: [TrainNumber; 2],
    version: u64,
}

impl Interlocking {
    pub fn new(line: Arc<Line>) -> Interlocking {
        let n = line.cantons().len();
        Interlocking {
            line,
            tracks: [TrackState::new(n), TrackState::new(n)],
            trains: BTreeMap::new(),
            sidings: BTreeMap::new(),
            slopes: Slopes::default(),
            next: [TrainNumber::first(Track::V1), TrainNumber::first(Track::V2)],
            version: 1,
        }
    }

    pub fn line(&self) -> &Arc<Line> {
        &self.line
    }

    /// Cambia cada vez que cambia algún aspecto o alguna Zs 1: el ejecutor publica la vía
    /// entonces.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// La función de transición del enclavamiento (IMP-06).
    pub fn handle(self, input: Input, now: Timestamp) -> (Interlocking, Vec<Output>) {
        let (next, mut out) = match input {
            Input::Axle(pulse) => self.count(pulse, now),
            Input::Command(command) => self.command(command, now),
        };
        let (next, released) = next.release_sidings(now);
        out.extend(released);
        let (next, log) = next.refresh_signals(now);
        out.extend(log);
        (next, out)
    }

    /// Las señales que se escriben en la vía (COM-04) y las rampas del escenario (ETC-07).
    pub fn trackside(&self) -> Trackside {
        Trackside::new(self.tracks.clone().map(|t| {
            t.aspects
                .iter()
                .zip(&t.zs1)
                .map(|(&aspect, &zs1)| SignalState { aspect, zs1 })
                .collect()
        }))
        .with_slopes(self.slopes.clone())
    }

    /// Lo que se indica al puesto de mando.
    pub fn ctc(&self) -> CtcState {
        let tracks = Track::ALL.map(|track| {
            let t = &self.tracks[track.index()];
            let owners = (0..t.axles.len())
                .map(CantonId)
                .map(|c| {
                    let exit = self.line.exit_junction(track, c);
                    t.heads[c.0]
                        .iter()
                        .chain(t.passages.get(&exit).into_iter().flatten())
                        .copied()
                        .collect()
                })
                .collect();
            CtcTrack {
                occupied: t.axles.iter().map(|&n| n != 0).collect(),
                blocked: t.blocked.clone(),
                zs1: t.zs1.clone(),
                aspects: t.aspects.clone(),
                owners,
            }
        });
        let trains = self
            .trains
            .values()
            .map(|record| CtcTrain {
                record: record.clone(),
                head_canton: self.head_canton(record.track, record.number),
                siding: self.sidings.get(&record.number).copied(),
            })
            .collect();
        CtcState {
            tracks,
            trains,
            slopes: self.slopes.clone(),
        }
    }

    pub fn train(&self, number: TrainNumber) -> Option<&TrainRecord> {
        self.trains.get(&number)
    }

    fn head_canton(&self, track: Track, number: TrainNumber) -> Option<CantonId> {
        self.tracks[track.index()]
            .heads
            .iter()
            .position(|q| q.contains(&number))
            .map(CantonId)
    }

    fn track(&self, track: Track) -> &TrackState {
        &self.tracks[track.index()]
    }

    fn track_mut(&mut self, track: Track) -> &mut TrackState {
        &mut self.tracks[track.index()]
    }

    /// «señal de salida de ARJ–VCA C03, vía 1».
    fn signal_name(&self, track: Track, protects: CantonId) -> String {
        match self.line.signal(track, protects) {
            Some(s) => format!(
                "señal de salida de {}, vía {}",
                self.line.canton_name(s.owner),
                track.number()
            ),
            None => format!(
                "{}, vía {} (sin señal)",
                self.line.canton_name(protects),
                track.number()
            ),
        }
    }

    fn canton_text(&self, track: Track, c: CantonId) -> String {
        format!("{}, vía {}", self.line.canton_name(c), track.number())
    }

    /// Un pulso de contador de ejes (COM-02, COM-03, SEN-05).
    fn count(mut self, pulse: AxlePulse, now: Timestamp) -> (Interlocking, Vec<Output>) {
        let AxlePulse {
            track,
            junction,
            axles,
            passage,
        } = pulse;
        let (behind, ahead) = self.line.junction_cantons(track, junction);
        let n = i64::from(axles);
        let mut out = Vec::new();
        {
            let t = self.track_mut(track);
            t.add(behind, -n);
            t.add(ahead, n);
        }
        if let Some(a) = ahead.filter(|a| self.track(track).zs1[a.0]) {
            self.track_mut(track).zs1[a.0] = false;
            self.version += 1;
            out.push(Output::Log(LogEntry::info(
                now,
                format!(
                    "Zs 1 consumida en la {}: un tren ha entrado en {}",
                    self.signal_name(track, a),
                    self.line.canton_name(a)
                ),
            )));
        }
        match passage {
            Passage::First => {
                let number = behind.and_then(|b| self.track_mut(track).heads[b.0].pop_front());
                match number {
                    Some(number) => {
                        let t = self.track_mut(track);
                        if let Some(a) = ahead {
                            t.heads[a.0].push_back(number);
                        }
                        t.passages.entry(junction).or_default().push_back(number);
                        // Al dejar el cantón, el que salía libera su apartadero (TRN-11).
                        if self.sidings.get(&number).is_some_and(|s| {
                            s.stage == SidingStage::Departing && Some(s.canton) == behind
                        }) {
                            self.sidings.remove(&number);
                        }
                    }
                    None => out.push(Output::Log(LogEntry::warning(
                        now,
                        format!(
                            "Describidor: ejes sin número en la junta {}, vía {}",
                            self.line.junction_position(junction).map_or_else(
                                || junction.0.to_string(),
                                |pk| format!("del PK {}", format_km(pk))
                            ),
                            track.number()
                        ),
                    ))),
                }
            }
            Passage::Rest => {
                let t = self.track_mut(track);
                let number = t.passages.get_mut(&junction).and_then(VecDeque::pop_front);
                t.passages.retain(|_, q| !q.is_empty());
                if let Some(number) = number.filter(|_| ahead.is_none()) {
                    self.trains.remove(&number);
                    self.sidings.remove(&number);
                }
            }
        }
        let negative = [behind, ahead]
            .into_iter()
            .flatten()
            .find(|c| self.track(track).axles[c.0] < 0);
        if let Some(c) = negative {
            out.push(Output::Log(LogEntry::error(
                now,
                format!(
                    "Contador de ejes: cuenta negativa en {}",
                    self.canton_text(track, c)
                ),
            )));
        }
        (self, out)
    }

    fn command(self, command: Command, now: Timestamp) -> (Interlocking, Vec<Output>) {
        match command {
            Command::Dispatch { track, kind, grade } => self.place(track, None, kind, grade, now),
            Command::Insert {
                track,
                canton,
                kind,
                grade,
            } => self.place(track, Some(canton), kind, grade, now),
            Command::ToggleBlock { track, canton } => self.toggle_block(track, canton, now),
            Command::ToggleZs1 { track, protects } => self.toggle_zs1(track, protects, now),
            Command::ResetCounters { number } => self.reset_counters(number, now),
            Command::SetSlope { section, slope } => self.set_slope(section, slope, now),
            Command::TakeSiding { number } => self.take_siding(number, now),
            Command::OccupySiding { number } => self.occupy_siding(number, now),
            Command::LeaveSiding { number } => self.leave_siding(number, now),
        }
    }

    /// Expide desde origen (`canton` vacío) o inserta en un cantón (TRN-02, TRN-03, IMP-12).
    fn place(
        mut self,
        track: Track,
        canton: Option<CantonId>,
        kind: TrainKind,
        grade: Grade,
        now: Timestamp,
    ) -> (Interlocking, Vec<Output>) {
        let consist = consist(kind, grade);
        let dir = track.direction();
        let placement = match canton {
            None => Some(self.line.origin(track) + dir * (consist.length + ORIGIN_CLEARANCE)),
            Some(c) => self.line.canton(c).map(|c| {
                let entry = match track {
                    Track::V1 => c.start,
                    Track::V2 => c.end,
                };
                entry + dir * (consist.length + INSERT_CLEARANCE)
            }),
        };
        let name = kind.spec().name;
        let held = |reason: String| {
            Output::Log(LogEntry::warning(
                now,
                format!(
                    "Expedición de {name} por vía {} retenida: {reason}",
                    track.number()
                ),
            ))
        };
        let Some(head) = placement else {
            return (self, vec![held(String::from("el cantón no existe"))]);
        };
        let tail = head - dir * consist.length;
        let target = match (
            self.line.canton_at(track, tail),
            self.line.canton_at(track, head),
        ) {
            (Some(a), Some(b)) if a == b => a,
            _ => {
                let reason = format!(
                    "no cabe en un cantón con {} m",
                    format_km(consist.length * 1000.0)
                );
                return (self, vec![held(reason)]);
            }
        };
        if !self.track(track).free(target) {
            let reason = format!("{} no está libre", self.line.canton_name(target));
            return (self, vec![held(reason)]);
        }
        // En origen la señal de salida de la estación anuncia la primera señal; a un tren
        // insertado no se la anuncia nadie (COM-05).
        let announced = match canton {
            None => self
                .line
                .next(track, target)
                .map_or(Announcement::Hp0, |c| {
                    Announcement::of(self.aspect(track, c))
                }),
            Some(_) => Announcement::Hp0,
        };
        let number = self.next[track.index()];
        self.next[track.index()] = number.following();
        let record = TrainRecord {
            number,
            kind,
            track,
            consist: consist.clone(),
        };
        let text = format!(
            "{} {} en {}: {}",
            record.label(),
            if canton.is_some() {
                "insertado"
            } else {
                "expedido"
            },
            self.canton_text(track, target),
            consist.summary()
        );
        let t = self.track_mut(track);
        t.axles[target.0] += i64::from(consist.axles);
        t.heads[target.0].push_back(number);
        self.trains.insert(number, record);
        let spawn = Output::Spawn(TrainSpec {
            number,
            kind,
            track,
            consist,
            head,
            itinerary: Itinerary::plan(&self.line, track, target, head),
            announced,
        });
        (self, vec![spawn, Output::Log(LogEntry::info(now, text))])
    }

    fn toggle_block(
        mut self,
        track: Track,
        canton: CantonId,
        now: Timestamp,
    ) -> (Interlocking, Vec<Output>) {
        let Some((start, end)) = self.line.canton(canton).map(|c| (c.start, c.end)) else {
            return (self, Vec::new());
        };
        let blocked = !self.track(track).blocked[canton.0];
        self.track_mut(track).blocked[canton.0] = blocked;
        let text = format!(
            "{} de {} (PK {} – {})",
            if blocked {
                "Bloqueo manual"
            } else {
                "Desbloqueo"
            },
            self.canton_text(track, canton),
            format_km(start),
            format_km(end)
        );
        (self, vec![Output::Log(LogEntry::warning(now, text))])
    }

    /// Enciende la Zs 1 si la señal existe y está en Hp 0; si ya estaba encendida, la retira
    /// (SEN-04).
    /// Fija la rampa de un tramo (ETC-07): el enclavamiento la escribe en la vía y los trenes
    /// la leen de ahí. Se rechaza en una línea con PZB, que ya tiene su perfil (GEO-13).
    fn set_slope(
        mut self,
        section: usize,
        slope: Slope,
        now: Timestamp,
    ) -> (Interlocking, Vec<Output>) {
        let text = match (self.line.protection(), self.line.section_stations(section)) {
            (Protection::Etcs2, Some((from, to))) => {
                self.slopes = std::mem::take(&mut self.slopes).with(section, slope);
                self.version += 1;
                match slope.per_mille().cmp(&0) {
                    std::cmp::Ordering::Equal => {
                        format!("Tramo {}–{}: vía llana", from.code, to.code)
                    }
                    std::cmp::Ordering::Greater => format!(
                        "Tramo {}–{}: rampa de {slope}, sube hacia {}",
                        from.code, to.code, to.name
                    ),
                    std::cmp::Ordering::Less => format!(
                        "Tramo {}–{}: rampa de {slope}, sube hacia {}",
                        from.code, to.code, from.name
                    ),
                }
            }
            (Protection::Etcs2, None) => format!("Rampa rechazada: el tramo {section} no existe"),
            (Protection::Pzb, _) => format!(
                "Rampa rechazada: la línea {} no admite rampas, solo la de ETCS 2",
                self.line.name
            ),
        };
        (self, vec![Output::Log(LogEntry::warning(now, text))])
    }

    fn toggle_zs1(
        mut self,
        track: Track,
        protects: CantonId,
        now: Timestamp,
    ) -> (Interlocking, Vec<Output>) {
        let name = self.signal_name(track, protects);
        let exists = self.line.signal(track, protects).is_some();
        let lit = self
            .track(track)
            .zs1
            .get(protects.0)
            .copied()
            .unwrap_or(false);
        let text = if lit {
            self.track_mut(track).zs1[protects.0] = false;
            self.version += 1;
            format!("Zs 1 retirada en la {name}")
        } else if exists && self.track(track).aspects[protects.0] == Aspect::Hp0 {
            self.track_mut(track).zs1[protects.0] = true;
            self.version += 1;
            format!(
                "Zs 1 (Ersatzsignal) en la {name}: autorizado el rebase en Hp 0 hacia {}",
                self.line.canton_name(protects)
            )
        } else if exists {
            format!("Zs 1 rechazada en la {name}: la señal no está en Hp 0")
        } else {
            format!("Zs 1 rechazada en {name}")
        };
        (self, vec![Output::Log(LogEntry::warning(now, text))])
    }

    /// Quita los ejes y el número de un tren que ha dejado la línea sin pasar por los contadores
    /// (COM-10). Con un paso abierto, el cantón de delante tiene su primer eje y el de detrás
    /// el resto; sin él, su cantón de cabeza los tiene todos.
    fn reset_counters(
        mut self,
        number: TrainNumber,
        now: Timestamp,
    ) -> (Interlocking, Vec<Output>) {
        let Some(record) = self.trains.remove(&number) else {
            let text =
                format!("Restablecimiento de contadores: el tren {number} no está en la línea");
            return (self, vec![Output::Log(LogEntry::warning(now, text))]);
        };
        let track = record.track;
        // Apartado, sus ejes ya no están en los contadores de la vía general (TRN-11).
        if let Some(siding) = self
            .sidings
            .remove(&number)
            .filter(|s| matches!(s.stage, SidingStage::Occupied | SidingStage::Leaving))
        {
            let text = format!(
                "Apartadero de {} libre tras retirar {}",
                self.canton_text(track, siding.canton),
                record.label()
            );
            return (self, vec![Output::Log(LogEntry::warning(now, text))]);
        }
        let axles = i64::from(record.consist.axles);
        let line = Arc::clone(&self.line);
        let open = self
            .track(track)
            .passages
            .iter()
            .find(|(_, q)| q.contains(&number))
            .map(|(&j, _)| j);
        let head = self.head_canton(track, number);
        let t = self.track_mut(track);
        let cleared: Vec<CantonId> = match open {
            Some(j) => {
                let (behind, ahead) = line.junction_cantons(track, j);
                t.add(behind, 1 - axles);
                t.add(ahead, -1);
                t.passages
                    .values_mut()
                    .for_each(|q| q.retain(|&n| n != number));
                t.passages.retain(|_, q| !q.is_empty());
                [behind, ahead].into_iter().flatten().collect()
            }
            None => {
                t.add(head, -axles);
                head.into_iter().collect()
            }
        };
        t.heads.iter_mut().for_each(|q| q.retain(|&n| n != number));
        let names: Vec<String> = cleared.iter().map(|&c| line.canton_name(c)).collect();
        let text = format!(
            "Contadores restablecidos tras retirar {}: {}, vía {}",
            record.label(),
            names.join(", "),
            track.number()
        );
        (self, vec![Output::Log(LogEntry::warning(now, text))])
    }

    /// El primer apartadero asignable por delante de `head` en la vía (TRN-10).
    fn next_siding(&self, track: Track, head: CantonId) -> Option<CantonId> {
        std::iter::successors(Some(head), |&c| self.line.next(track, c))
            .skip(SIDING_AHEAD)
            .find(|&c| {
                self.line.has_siding(track, c)
                    && !self.sidings.iter().any(|(n, s)| {
                        s.canton == c && self.trains.get(n).is_some_and(|t| t.track == track)
                    })
            })
    }

    /// Asigna un apartadero a un tren y manda decírselo (TRN-10).
    fn take_siding(mut self, number: TrainNumber, now: Timestamp) -> (Interlocking, Vec<Output>) {
        let refused = |il: Interlocking, reason: &str| {
            let text = format!("Apartar el tren {number} rechazado: {reason}");
            (il, vec![Output::Log(LogEntry::warning(now, text))])
        };
        let Some(record) = self.trains.get(&number).cloned() else {
            return refused(self, "no está en la línea");
        };
        if self.sidings.contains_key(&number) {
            return refused(self, "ya tiene un apartadero");
        }
        let Some(canton) = self
            .head_canton(record.track, number)
            .and_then(|head| self.next_siding(record.track, head))
        else {
            return refused(self, "no queda ningún apartadero libre por delante");
        };
        self.sidings.insert(
            number,
            Siding {
                canton,
                stage: SidingStage::Assigned,
            },
        );
        let text = format!(
            "{} se apartará en {}",
            record.label(),
            self.canton_text(record.track, canton)
        );
        (
            self,
            vec![
                Output::Log(LogEntry::info(now, text)),
                Output::Radio {
                    number,
                    order: Order::TakeSiding(canton),
                },
            ],
        )
    }

    /// Saca de la vía general los ejes y el número de un tren que ya está en su apartadero
    /// (TRN-10). Si la asignación se anuló mientras tanto, no hay nada que sacar.
    fn occupy_siding(mut self, number: TrainNumber, now: Timestamp) -> (Interlocking, Vec<Output>) {
        let assigned = self
            .sidings
            .get(&number)
            .filter(|s| s.stage == SidingStage::Assigned)
            .map(|s| s.canton);
        let (Some(canton), Some(record)) = (assigned, self.trains.get(&number).cloned()) else {
            return (self, Vec::new());
        };
        let track = record.track;
        if self.head_canton(track, number) != Some(canton) {
            let text = format!(
                "{} dice estar apartado, pero el describidor no lo tiene en {}",
                record.label(),
                self.canton_text(track, canton)
            );
            return (self, vec![Output::Log(LogEntry::error(now, text))]);
        }
        let t = self.track_mut(track);
        t.add(Some(canton), -i64::from(record.consist.axles));
        t.heads[canton.0].retain(|&n| n != number);
        self.sidings.insert(
            number,
            Siding {
                canton,
                stage: SidingStage::Occupied,
            },
        );
        let text = format!(
            "{} apartado en {}: la vía general queda libre",
            record.label(),
            self.canton_text(track, canton)
        );
        (self, vec![Output::Log(LogEntry::info(now, text))])
    }

    /// Anula una asignación o deja pedida la vuelta a la vía general (TRN-11).
    fn leave_siding(mut self, number: TrainNumber, now: Timestamp) -> (Interlocking, Vec<Output>) {
        let (Some(siding), Some(record)) = (
            self.sidings.get(&number).copied(),
            self.trains.get(&number).cloned(),
        ) else {
            let text = format!("Reanudar el tren {number} rechazado: no tiene apartadero");
            return (self, vec![Output::Log(LogEntry::warning(now, text))]);
        };
        let label = record.label();
        let place = self.canton_text(record.track, siding.canton);
        match siding.stage {
            SidingStage::Departing => {
                let text = format!("{label} ya está saliendo de {place}");
                (self, vec![Output::Log(LogEntry::info(now, text))])
            }
            SidingStage::Assigned => {
                // Con el desvío ya tomado, sigue por él hasta el cantón siguiente (TRN-11).
                let text = if self.head_canton(record.track, number) == Some(siding.canton) {
                    self.sidings.insert(
                        number,
                        Siding {
                            stage: SidingStage::Departing,
                            ..siding
                        },
                    );
                    format!("{label} ya no se detiene en el apartadero de {place}")
                } else {
                    self.sidings.remove(&number);
                    format!("{label} ya no se aparta en {place}")
                };
                (
                    self,
                    vec![
                        Output::Log(LogEntry::info(now, text)),
                        Output::Radio {
                            number,
                            order: Order::LeaveSiding,
                        },
                    ],
                )
            }
            SidingStage::Occupied | SidingStage::Leaving => {
                self.sidings.insert(
                    number,
                    Siding {
                        stage: SidingStage::Leaving,
                        ..siding
                    },
                );
                let text = format!("{label} saldrá de {place} cuando la vía general esté libre");
                (self, vec![Output::Log(LogEntry::info(now, text))])
            }
        }
    }

    /// Si están libres el cantón del apartadero, los anteriores que pide TRN-11 y el siguiente,
    /// donde desemboca.
    fn clear_to_rejoin(&self, track: Track, canton: CantonId) -> bool {
        std::iter::successors(Some(canton), |&c| self.line.previous(track, c))
            .take(1 + SIDING_APPROACH)
            .chain(self.line.next(track, canton))
            .all(|c| self.track(track).free(c))
    }

    /// Devuelve a la vía general los trenes que esperan salir y ya pueden, de uno en uno: el que
    /// vuelve ocupa vía para el siguiente (TRN-11).
    fn release_sidings(self, now: Timestamp) -> (Interlocking, Vec<Output>) {
        let waiting: Vec<(TrainNumber, CantonId)> = self
            .sidings
            .iter()
            .filter(|(_, s)| s.stage == SidingStage::Leaving)
            .map(|(&n, s)| (n, s.canton))
            .collect();
        waiting
            .into_iter()
            .fold((self, Vec::new()), |(mut il, mut out), (number, canton)| {
                let Some(record) = il
                    .trains
                    .get(&number)
                    .filter(|t| il.clear_to_rejoin(t.track, canton))
                    .cloned()
                else {
                    return (il, out);
                };
                let t = il.track_mut(record.track);
                t.add(Some(canton), i64::from(record.consist.axles));
                t.heads[canton.0].push_back(number);
                il.sidings.insert(
                    number,
                    Siding {
                        canton,
                        stage: SidingStage::Departing,
                    },
                );
                let text = format!(
                    "Vía general libre: {} sale de {}",
                    record.label(),
                    il.canton_text(record.track, canton)
                );
                out.push(Output::Log(LogEntry::info(now, text)));
                out.push(Output::Radio {
                    number,
                    order: Order::LeaveSiding,
                });
                (il, out)
            })
    }

    /// Recalcula los aspectos de las dos vías y apaga las Zs 1 de las señales que ya no están en
    /// Hp 0 (SEN-02, SEN-05, IMP-08).
    fn refresh_signals(self, now: Timestamp) -> (Interlocking, Vec<Output>) {
        Track::ALL
            .into_iter()
            .fold((self, Vec::new()), |(il, out), track| {
                il.refresh_track(track, now, out)
            })
    }

    /// Los aspectos de una vía, y las Zs 1 que se apagan porque su señal ya no está en Hp 0.
    fn refresh_track(
        mut self,
        track: Track,
        now: Timestamp,
        mut out: Vec<Output>,
    ) -> (Interlocking, Vec<Output>) {
        let aspects: Vec<Aspect> = (0..self.track(track).axles.len())
            .map(|b| self.aspect(track, CantonId(b)))
            .collect();
        if aspects != self.track(track).aspects {
            self.track_mut(track).aspects = aspects;
            self.version += 1;
        }
        let lapsed: Vec<CantonId> = (0..self.track(track).zs1.len())
            .map(CantonId)
            .filter(|b| {
                let t = self.track(track);
                t.zs1[b.0] && t.aspects[b.0] != Aspect::Hp0
            })
            .collect();
        lapsed
            .iter()
            .for_each(|b| self.track_mut(track).zs1[b.0] = false);
        self.version += lapsed.len() as u64;
        out.extend(lapsed.iter().map(|&b| {
            Output::Log(LogEntry::info(
                now,
                format!(
                    "Zs 1 apagada en la {}: la señal ya no está en Hp 0",
                    self.signal_name(track, b)
                ),
            ))
        }));
        (self, out)
    }

    /// Si un tren que va a apartarse en `canton` es el siguiente en llegar: está a
    /// [`SIDING_AHEAD`] cantones o menos y no hay ejes entre su cabeza y él (TRN-10).
    fn route_to_siding(&self, track: Track, canton: CantonId) -> bool {
        self.sidings
            .iter()
            .filter(|(_, s)| s.canton == canton && s.stage == SidingStage::Assigned)
            .filter(|(n, _)| self.trains.get(n).is_some_and(|t| t.track == track))
            .filter_map(|(&n, _)| self.head_canton(track, n))
            .any(|head| {
                let ahead: Vec<CantonId> =
                    std::iter::successors(self.line.next(track, head), |&c| {
                        self.line.next(track, c)
                    })
                    .take(SIDING_AHEAD)
                    .collect();
                ahead
                    .iter()
                    .position(|&c| c == canton)
                    .is_some_and(|i| ahead[..=i].iter().all(|&c| !self.track(track).occupied(c)))
            })
    }

    /// Hp 0 si `b` no está libre; si no, Ks 2 si el siguiente no está libre (SEN-02) o si es el
    /// apartadero de un tren que llega (TRN-10); si no, Ks 1.
    fn aspect(&self, track: Track, b: CantonId) -> Aspect {
        let t = self.track(track);
        if !t.free(b) {
            Aspect::Hp0
        } else if self.line.next(track, b).is_some_and(|b2| !t.free(b2))
            || self.route_to_siding(track, b)
        {
            Aspect::Ks2
        } else {
            Aspect::Ks1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::log::Level;
    use crate::domain::rolling_stock::Grade;
    use crate::fixtures::line;

    fn now() -> Timestamp {
        Timestamp::UNIX_EPOCH
    }

    fn interlocking() -> Interlocking {
        Interlocking::new(Arc::new(line()))
    }

    fn apply(il: Interlocking, input: Input) -> (Interlocking, Vec<Output>) {
        il.handle(input, now())
    }

    fn command(il: Interlocking, command: Command) -> (Interlocking, Vec<Output>) {
        apply(il, Input::Command(command))
    }

    fn pulse(
        il: Interlocking,
        track: Track,
        j: usize,
        axles: u32,
        passage: Passage,
    ) -> Interlocking {
        apply(
            il,
            Input::Axle(AxlePulse {
                track,
                junction: JunctionId(j),
                axles,
                passage,
            }),
        )
        .0
    }

    fn insert(
        il: Interlocking,
        track: Track,
        canton: usize,
        kind: TrainKind,
    ) -> (Interlocking, Vec<Output>) {
        command(
            il,
            Command::Insert {
                track,
                canton: CantonId(canton),
                kind,
                grade: Grade::default(),
            },
        )
    }

    fn texts(out: &[Output]) -> Vec<String> {
        out.iter()
            .filter_map(|o| match o {
                Output::Log(e) => Some(e.text.clone()),
                Output::Spawn(_) | Output::Radio { .. } => None,
            })
            .collect()
    }

    fn aspect(il: &Interlocking, track: Track, b: usize) -> Aspect {
        il.trackside().signal(track, CantonId(b)).aspect
    }

    #[test]
    fn sen_02_aspects_follow_the_two_cantons_ahead() {
        let (il, _) = insert(interlocking(), Track::V1, 10, TrainKind::Regional);
        assert_eq!(
            aspect(&il, Track::V1, 10),
            Aspect::Hp0,
            "protege el ocupado"
        );
        assert_eq!(aspect(&il, Track::V1, 9), Aspect::Ks2, "anuncia el ocupado");
        assert_eq!(aspect(&il, Track::V1, 8), Aspect::Ks1);
        assert_eq!(aspect(&il, Track::V1, 11), Aspect::Ks1);
        assert_eq!(
            aspect(&il, Track::V2, 10),
            Aspect::Ks1,
            "la otra vía es independiente"
        );
        assert_eq!(aspect(&il, Track::V2, 11), Aspect::Ks1);
    }

    #[test]
    fn sen_02_on_track_2_the_canton_after_is_the_lower_one() {
        let (il, _) = insert(interlocking(), Track::V2, 10, TrainKind::Regional);
        assert_eq!(aspect(&il, Track::V2, 10), Aspect::Hp0);
        assert_eq!(aspect(&il, Track::V2, 11), Aspect::Ks2);
        assert_eq!(aspect(&il, Track::V2, 9), Aspect::Ks1);
    }

    #[test]
    fn blq_02_a_manual_block_counts_as_occupied_and_toggles() {
        let toggle = |il| {
            command(
                il,
                Command::ToggleBlock {
                    track: Track::V2,
                    canton: CantonId(50),
                },
            )
        };
        let before = interlocking();
        let version = before.version();
        let (il, out) = toggle(before);
        assert_eq!(aspect(&il, Track::V2, 50), Aspect::Hp0);
        assert!(il.version() > version);
        assert_eq!(
            texts(&out),
            ["Bloqueo manual de VCA–ASJ C03, vía 2 (PK 125,0 – 127,5)"]
                .map(String::from)
                .to_vec()
        );
        assert_eq!(
            out.first()
                .map(|o| matches!(o, Output::Log(e) if e.level == Level::Warning)),
            Some(true)
        );
        let (il, out) = toggle(il);
        assert_eq!(aspect(&il, Track::V2, 50), Aspect::Ks1);
        assert!(texts(&out)[0].starts_with("Desbloqueo de VCA–ASJ C03"));
    }

    #[test]
    fn com_02_the_head_occupies_the_next_canton_and_the_tail_frees_the_last() {
        let (il, _) = insert(interlocking(), Track::V1, 10, TrainKind::Intercity);
        let il = pulse(il, Track::V1, 11, 1, Passage::First);
        assert_eq!(
            aspect(&il, Track::V1, 10),
            Aspect::Hp0,
            "la cola retiene el cantón"
        );
        assert_eq!(aspect(&il, Track::V1, 11), Aspect::Hp0);
        let il = pulse(il, Track::V1, 11, 47, Passage::Rest);
        assert_eq!(aspect(&il, Track::V1, 10), Aspect::Ks2);
        assert_eq!(aspect(&il, Track::V1, 11), Aspect::Hp0);
        let ctc = il.ctc();
        assert_eq!(ctc.tracks[0].occupied.iter().filter(|&&o| o).count(), 1);
    }

    #[test]
    fn com_03_the_describer_moves_the_number_with_the_first_axle() {
        let (il, _) = insert(interlocking(), Track::V2, 20, TrainKind::Coal);
        let number = TrainNumber(102);
        let il = pulse(il, Track::V2, 20, 1, Passage::First);
        let ctc = il.ctc();
        assert_eq!(ctc.trains[0].head_canton, Some(CantonId(19)));
        assert_eq!(ctc.tracks[1].owners[19], vec![number]);
        assert_eq!(
            ctc.tracks[1].owners[20],
            vec![number],
            "su cola sigue en el 20"
        );
        let il = pulse(il, Track::V2, 20, 103, Passage::Rest);
        assert_eq!(il.ctc().tracks[1].owners[20], Vec::<TrainNumber>::new());
    }

    #[test]
    fn com_03_axles_without_a_number_are_reported() {
        let il = interlocking();
        let (il, out) = apply(
            il,
            Input::Axle(AxlePulse {
                track: Track::V1,
                junction: JunctionId(5),
                axles: 1,
                passage: Passage::First,
            }),
        );
        assert_eq!(
            texts(&out),
            vec![
                String::from("Describidor: ejes sin número en la junta del PK 12,5, vía 1"),
                String::from("Contador de ejes: cuenta negativa en MPA–ARJ C05, vía 1"),
            ]
        );
        assert_eq!(aspect(&il, Track::V1, 5), Aspect::Hp0);
        assert_eq!(
            aspect(&il, Track::V1, 4),
            Aspect::Hp0,
            "una cuenta negativa no libera"
        );
    }

    #[test]
    fn com_02_a_train_leaving_the_line_closes_its_count() {
        let (il, _) = insert(interlocking(), Track::V1, 227, TrainKind::Regional);
        let il = pulse(il, Track::V1, 228, 1, Passage::First);
        let il = pulse(il, Track::V1, 228, 9, Passage::Rest);
        assert_eq!(aspect(&il, Track::V1, 227), Aspect::Ks1);
        assert!(il.ctc().trains.is_empty());
        assert_eq!(il.train(TrainNumber(101)), None);
    }

    #[test]
    fn trn_02_dispatch_reserves_the_entry_canton_and_creates_the_train() {
        let (il, out) = command(
            interlocking(),
            Command::Dispatch {
                track: Track::V1,
                kind: TrainKind::Intercity,
                grade: Grade::default(),
            },
        );
        let Some(Output::Spawn(spec)) = out.first() else {
            panic!("no crea el tren: {out:?}");
        };
        assert_eq!(spec.number, TrainNumber(101));
        assert!(
            (spec.head - 314.5).abs() < 1e-9,
            "longitud + 5 m: {}",
            spec.head
        );
        assert_eq!(
            aspect(&il, Track::V1, 0),
            Aspect::Hp0,
            "nadie la ha protegido, pero está ocupada"
        );
        assert_eq!(
            texts(&out),
            vec![String::from(
                "IC 101 expedido en MPA–ARJ C01, vía 1: BR 101 (19,10 m) + 11 coches de 26,40 m, 309,5 m, 604 t"
            )]
        );
        let (_, out) = command(
            il,
            Command::Dispatch {
                track: Track::V2,
                kind: TrainKind::Regional,
                grade: Grade::default(),
            },
        );
        let Some(Output::Spawn(spec)) = out.first() else {
            panic!("no crea el tren: {out:?}");
        };
        assert_eq!(spec.number, TrainNumber(102));
        assert!((spec.head - (571_100.0 - 85.7)).abs() < 1e-6);
    }

    #[test]
    fn com_05_the_departure_signal_announces_the_first_signal() {
        let dispatch = || Command::Dispatch {
            track: Track::V1,
            kind: TrainKind::Regional,
            grade: Grade::default(),
        };
        let insert = Command::Insert {
            track: Track::V1,
            canton: CantonId(5),
            kind: TrainKind::Regional,
            grade: Grade::default(),
        };
        // (caso, cantón bloqueado, orden, lo anunciado)
        [
            ("vía libre", None, dispatch(), Announcement::NotHp0),
            (
                "primera señal en Hp 0",
                Some(1),
                dispatch(),
                Announcement::Hp0,
            ),
            (
                "primera señal en Ks 2",
                Some(2),
                dispatch(),
                Announcement::NotHp0,
            ),
            ("insertado", None, insert, Announcement::Hp0),
        ]
        .into_iter()
        .for_each(|(case, blocked, order, expected)| {
            let il = blocked.into_iter().fold(interlocking(), |il, c| {
                let block = Command::ToggleBlock {
                    track: Track::V1,
                    canton: CantonId(c),
                };
                command(il, block).0
            });
            let (_, out) = command(il, order);
            let Some(Output::Spawn(spec)) = out.first() else {
                panic!("{case}: no crea el tren: {out:?}");
            };
            assert_eq!(spec.announced, expected, "{case}");
        });
    }

    #[test]
    fn trn_02_a_held_dispatch_does_not_consume_the_number() {
        let dispatch = |il| {
            command(
                il,
                Command::Dispatch {
                    track: Track::V1,
                    kind: TrainKind::Coal,
                    grade: Grade::default(),
                },
            )
        };
        let (il, _) = dispatch(interlocking());
        let (il, out) = dispatch(il);
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Expedición de Mercancías carbón por vía 1 retenida: MPA–ARJ C01 no está libre"
            )]
        );
        let il = pulse(il, Track::V1, 1, 1, Passage::First);
        let il = pulse(il, Track::V1, 1, 103, Passage::Rest);
        let (_, out) = dispatch(il);
        assert!(matches!(out.first(), Some(Output::Spawn(s)) if s.number == TrainNumber(103)));
    }

    #[test]
    fn trn_03_insert_stops_the_train_inside_the_canton() {
        let (_, out) = insert(interlocking(), Track::V2, 5, TrainKind::Alvia);
        let Some(Output::Spawn(spec)) = out.first() else {
            panic!("no crea el tren: {out:?}");
        };
        assert!(
            (spec.head - (15_000.0 - 204.2)).abs() < 1e-6,
            "{}",
            spec.head
        );
        assert!(texts(&out)[0].starts_with("AV 102 insertado en MPA–ARJ C06, vía 2"));
        let (_, out) = insert(interlocking(), Track::V1, 999, TrainKind::Alvia);
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Expedición de Alvia S-130 por vía 1 retenida: el cantón no existe"
            )]
        );
    }

    #[test]
    fn trn_03_a_train_that_does_not_fit_in_one_canton_is_held() {
        let short = Line::new(
            "corta",
            vec![
                crate::domain::line::Station {
                    code: "A",
                    name: "A",
                    pk: 0.0,
                    altitude: None,
                    place: None,
                },
                crate::domain::line::Station {
                    code: "B",
                    name: "B",
                    pk: 2_500.0,
                    altitude: None,
                    place: None,
                },
                crate::domain::line::Station {
                    code: "C",
                    name: "C",
                    pk: 3_000.0,
                    altitude: None,
                    place: None,
                },
            ],
        )
        .expect("línea válida");
        let il = Interlocking::new(Arc::new(short));
        let (_, out) = insert(il, Track::V1, 1, TrainKind::Containers);
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Expedición de Mercancías contenedores por vía 1 retenida: no cabe en un cantón con 726,0 m"
            )]
        );
    }

    #[test]
    fn sen_04_zs1_only_lights_on_a_signal_at_hp0() {
        let zs1 = |il, protects| {
            command(
                il,
                Command::ToggleZs1 {
                    track: Track::V1,
                    protects: CantonId(protects),
                },
            )
        };
        let (il, out) = zs1(interlocking(), 30);
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Zs 1 rechazada en la señal de salida de ARJ–VCA C11, vía 1: la señal no está en Hp 0"
            )]
        );
        let (il, out) = zs1(il, 0);
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Zs 1 rechazada en MPA–ARJ C01, vía 1 (sin señal)"
            )]
        );
        let (il, _) = insert(il, Track::V1, 30, TrainKind::Regional);
        let (il, out) = zs1(il, 30);
        assert!(il.trackside().signal(Track::V1, CantonId(30)).zs1);
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Zs 1 (Ersatzsignal) en la señal de salida de ARJ–VCA C11, vía 1: autorizado el rebase en Hp 0 hacia ARJ–VCA C12"
            )]
        );
        let (il, out) = zs1(il, 30);
        assert!(
            !il.trackside().signal(Track::V1, CantonId(30)).zs1,
            "otro clic la retira"
        );
        assert!(texts(&out)[0].starts_with("Zs 1 retirada"));
    }

    #[test]
    fn sen_05_zs1_is_consumed_by_the_axles_entering_the_protected_canton() {
        let (il, _) = insert(interlocking(), Track::V1, 30, TrainKind::Regional);
        let (il, _) = insert(il, Track::V1, 29, TrainKind::Regional);
        let (il, _) = command(
            il,
            Command::ToggleZs1 {
                track: Track::V1,
                protects: CantonId(30),
            },
        );
        let (il, out) = apply(
            il,
            Input::Axle(AxlePulse {
                track: Track::V1,
                junction: JunctionId(30),
                axles: 1,
                passage: Passage::First,
            }),
        );
        assert!(
            !il.trackside().signal(Track::V1, CantonId(30)).zs1,
            "autoriza a un solo tren"
        );
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Zs 1 consumida en la señal de salida de ARJ–VCA C11, vía 1: un tren ha entrado en ARJ–VCA C12"
            )]
        );
        assert_eq!(
            il.ctc().tracks[0].owners[30],
            vec![TrainNumber(101), TrainNumber(103)]
        );
    }

    #[test]
    fn sen_05_zs1_goes_out_when_the_signal_clears() {
        let (il, _) = command(
            interlocking(),
            Command::ToggleBlock {
                track: Track::V1,
                canton: CantonId(40),
            },
        );
        let (il, _) = command(
            il,
            Command::ToggleZs1 {
                track: Track::V1,
                protects: CantonId(40),
            },
        );
        let (il, out) = command(
            il,
            Command::ToggleBlock {
                track: Track::V1,
                canton: CantonId(40),
            },
        );
        assert!(!il.trackside().signal(Track::V1, CantonId(40)).zs1);
        assert_eq!(
            texts(&out)[1],
            "Zs 1 apagada en la señal de salida de ARJ–VCA C21, vía 1: la señal ya no está en Hp 0"
        );
    }

    #[test]
    fn com_10_resetting_the_counters_frees_the_cantons_of_a_withdrawn_train() {
        let reset = |il, number| {
            command(
                il,
                Command::ResetCounters {
                    number: TrainNumber(number),
                },
            )
        };
        let (il, _) = insert(interlocking(), Track::V1, 10, TrainKind::Intercity);
        let (il, _) = insert(il, Track::V1, 20, TrainKind::Intercity);
        let il = pulse(il, Track::V1, 21, 1, Passage::First);
        let (il, out) = reset(il, 101);
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Contadores restablecidos tras retirar IC 101: MPA–ARJ C11, vía 1"
            )]
        );
        let (il, out) = reset(il, 103);
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Contadores restablecidos tras retirar IC 103: ARJ–VCA C02, ARJ–VCA C03, vía 1"
            )]
        );
        let ctc = il.ctc();
        assert!(ctc.tracks[0].occupied.iter().all(|&o| !o));
        assert!(ctc.tracks[0].owners.iter().all(Vec::is_empty));
        let (_, out) = reset(il, 101);
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Restablecimiento de contadores: el tren 101 no está en la línea"
            )]
        );
    }

    #[test]
    fn toggling_a_block_outside_the_line_does_nothing() {
        let (_, out) = command(
            interlocking(),
            Command::ToggleBlock {
                track: Track::V1,
                canton: CantonId(999),
            },
        );
        assert!(out.is_empty());
    }

    /// Las órdenes de radio que pide el enclavamiento.
    fn radios(out: &[Output]) -> Vec<(u32, Order)> {
        out.iter()
            .filter_map(|o| match o {
                Output::Radio { number, order } => Some((number.0, *order)),
                Output::Log(_) | Output::Spawn(_) => None,
            })
            .collect()
    }

    fn siding_of(il: &Interlocking, number: u32) -> Option<Siding> {
        il.ctc()
            .trains
            .into_iter()
            .find(|t| t.record.number == TrainNumber(number))
            .and_then(|t| t.siding)
    }

    fn occupied(il: &Interlocking, c: usize) -> bool {
        il.ctc().tracks[0].occupied[c]
    }

    const FIRST: TrainNumber = TrainNumber(101);

    #[test]
    fn trn_10_the_siding_is_the_first_free_one_three_cantons_ahead() {
        // Los apartaderos de vía 1 están en los cantones 1, 20 y 48.
        [(16, 20), (17, 20), (18, 48), (20, 48)]
            .into_iter()
            .for_each(|(from, siding)| {
                let (il, _) = insert(interlocking(), Track::V1, from, TrainKind::Regional);
                let (il, out) = command(il, Command::TakeSiding { number: FIRST });
                assert_eq!(
                    radios(&out),
                    vec![(101, Order::TakeSiding(CantonId(siding)))],
                    "desde el cantón {from}"
                );
                assert_eq!(
                    siding_of(&il, 101),
                    Some(Siding {
                        canton: CantonId(siding),
                        stage: SidingStage::Assigned
                    })
                );
            });
        // El que ya está asignado no se da a otro tren, ni dos veces al mismo.
        let (il, _) = insert(interlocking(), Track::V1, 10, TrainKind::Regional);
        let (il, _) = insert(il, Track::V1, 5, TrainKind::Regional);
        let (il, _) = command(il, Command::TakeSiding { number: FIRST });
        let second = TrainNumber(103);
        let (il, out) = command(il, Command::TakeSiding { number: second });
        assert_eq!(radios(&out), vec![(103, Order::TakeSiding(CantonId(48)))]);
        let (_, out) = command(il, Command::TakeSiding { number: second });
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Apartar el tren 103 rechazado: ya tiene un apartadero"
            )]
        );
    }

    #[test]
    fn trn_10_the_signal_before_the_siding_announces_the_stop_to_its_train() {
        let take = Command::TakeSiding { number: FIRST };
        // La señal que protege el cantón 20, el del apartadero.
        let entry = |il: &Interlocking| aspect(il, Track::V1, 20);
        let (il, _) = insert(interlocking(), Track::V1, 16, TrainKind::Regional);
        let (il, _) = command(il, take.clone());
        assert_eq!(entry(&il), Aspect::Ks1, "a cuatro cantones, todavía no");
        let il = pulse(il, Track::V1, 17, 1, Passage::First);
        let il = pulse(il, Track::V1, 17, 9, Passage::Rest);
        assert_eq!(entry(&il), Aspect::Ks2);
        assert_eq!(aspect(&il, Track::V2, 20), Aspect::Ks1, "solo en su vía");
        let (cancelled, _) = command(il, Command::LeaveSiding { number: FIRST });
        assert_eq!(entry(&cancelled), Aspect::Ks1);
        // Con otro tren entre medias, el anuncio no es para él.
        let (il, _) = insert(interlocking(), Track::V1, 17, TrainKind::Regional);
        let (il, _) = insert(il, Track::V1, 19, TrainKind::Regional);
        let (il, _) = command(il, take);
        assert_eq!(entry(&il), Aspect::Ks1);
        // Y al apartarse el tren, la señal vuelve a Ks 1.
        let il = arrived_at_siding();
        let (il, _) = command(il, Command::OccupySiding { number: FIRST });
        assert_eq!(entry(&il), Aspect::Ks1);
    }

    #[test]
    fn imp_16_a_train_that_arrives_leaves_nothing_behind() {
        let fresh = interlocking();
        let end = fresh.line.cantons().len();
        let (il, _) = insert(interlocking(), Track::V1, end - 1, TrainKind::Regional);
        let axles = u32::try_from(il.track(Track::V1).axles[end - 1]).expect("positivos");
        let il = pulse(il, Track::V1, end, 1, Passage::First);
        let il = pulse(il, Track::V1, end, axles - 1, Passage::Rest);
        assert!(il.trains.is_empty() && il.sidings.is_empty());
        assert_eq!(il.tracks, fresh.tracks);
    }

    #[test]
    fn trn_10_trains_without_a_siding_ahead_are_refused() {
        let (il, _) = insert(interlocking(), Track::V1, 227, TrainKind::Regional);
        [
            (
                Command::TakeSiding { number: FIRST },
                "Apartar el tren 101 rechazado: no queda ningún apartadero libre por delante",
            ),
            (
                Command::TakeSiding {
                    number: TrainNumber(555),
                },
                "Apartar el tren 555 rechazado: no está en la línea",
            ),
            (
                Command::LeaveSiding { number: FIRST },
                "Reanudar el tren 101 rechazado: no tiene apartadero",
            ),
        ]
        .into_iter()
        .for_each(|(order, text)| {
            let (_, out) = command(il.clone(), order);
            assert_eq!(texts(&out), vec![String::from(text)]);
        });
    }

    /// Un regional asignado al apartadero del cantón 20 que ya ha llegado a él.
    fn arrived_at_siding() -> Interlocking {
        let (il, _) = insert(interlocking(), Track::V1, 17, TrainKind::Regional);
        let (il, _) = command(il, Command::TakeSiding { number: FIRST });
        [18, 19, 20].into_iter().fold(il, |il, junction| {
            let il = pulse(il, Track::V1, junction, 1, Passage::First);
            pulse(il, Track::V1, junction, 9, Passage::Rest)
        })
    }

    #[test]
    fn trn_11_a_train_aside_frees_the_main_track_and_waits_to_come_back() {
        let il = arrived_at_siding();
        assert!(occupied(&il, 20));
        let (il, _) = command(il, Command::OccupySiding { number: FIRST });
        assert!(!occupied(&il, 20));
        assert_eq!(aspect(&il, Track::V1, 20), Aspect::Ks1);
        assert_eq!(il.ctc().trains[0].head_canton, None);
        // Con un tren dos cantones antes, no puede volver todavía.
        let (il, _) = insert(il, Track::V1, 18, TrainKind::Intercity);
        let (il, out) = command(il, Command::LeaveSiding { number: FIRST });
        assert!(radios(&out).is_empty());
        assert_eq!(
            siding_of(&il, 101).map(|s| s.stage),
            Some(SidingStage::Leaving)
        );
        // El otro tren pasa de largo. Aún no puede volver cuando deja libre el cantón 20: está
        // en el 21, donde desemboca el apartadero.
        let il = [19, 20, 21].into_iter().fold(il, |il, junction| {
            let il = pulse(il, Track::V1, junction, 1, Passage::First);
            pulse(il, Track::V1, junction, 47, Passage::Rest)
        });
        assert!(!occupied(&il, 20));
        assert_eq!(
            siding_of(&il, 101).map(|s| s.stage),
            Some(SidingStage::Leaving)
        );
        let il = pulse(il, Track::V1, 22, 1, Passage::First);
        let (il, out) = apply(
            il,
            Input::Axle(AxlePulse {
                track: Track::V1,
                junction: JunctionId(22),
                axles: 47,
                passage: Passage::Rest,
            }),
        );
        assert_eq!(radios(&out), vec![(101, Order::LeaveSiding)]);
        let departing = Some(SidingStage::Departing);
        assert_eq!(siding_of(&il, 101).map(|s| s.stage), departing);
        assert!(occupied(&il, 20));
        assert_eq!(il.ctc().trains[0].head_canton, Some(CantonId(20)));
        let (il, out) = command(il, Command::LeaveSiding { number: FIRST });
        assert_eq!(
            texts(&out),
            vec![String::from(
                "RE 101 ya está saliendo de ARJ–VCA C02, vía 1"
            )]
        );
        // El apartadero queda libre cuando la cabeza deja el cantón.
        let il = pulse(il, Track::V1, 21, 1, Passage::First);
        assert_eq!(siding_of(&il, 101), None);
    }

    #[test]
    fn trn_11_resuming_before_arriving_cancels_and_withdrawing_aside_frees_the_siding() {
        let (il, _) = insert(interlocking(), Track::V1, 10, TrainKind::Regional);
        let (il, _) = command(il, Command::TakeSiding { number: FIRST });
        let (il, out) = command(il, Command::LeaveSiding { number: FIRST });
        assert_eq!(radios(&out), vec![(101, Order::LeaveSiding)]);
        assert_eq!(siding_of(&il, 101), None);
        // El aviso de llegada de una asignación anulada no saca ejes de la vía.
        let (il, _) = command(il, Command::OccupySiding { number: FIRST });
        assert!(occupied(&il, 10));
        let (il, _) = command(arrived_at_siding(), Command::OccupySiding { number: FIRST });
        let (il, out) = command(il, Command::ResetCounters { number: FIRST });
        assert_eq!(
            texts(&out),
            vec![String::from(
                "Apartadero de ARJ–VCA C02, vía 1 libre tras retirar RE 101"
            )]
        );
        assert!(il.ctc().trains.is_empty());
        assert!(il.ctc().tracks[0].occupied.iter().all(|&o| !o));
    }

    #[test]
    fn trn_11_resuming_past_the_switch_keeps_the_siding_until_the_train_leaves_it() {
        let (il, out) = command(arrived_at_siding(), Command::LeaveSiding { number: FIRST });
        assert_eq!(radios(&out).len(), 1);
        assert_eq!(
            siding_of(&il, 101).map(|s| s.stage),
            Some(SidingStage::Departing)
        );
        // Sus ejes siguen contados junto al apartadero y la parada que avisó de llegada no vale.
        let (il, _) = command(il, Command::OccupySiding { number: FIRST });
        assert!(occupied(&il, 20));
        let il = pulse(il, Track::V1, 21, 1, Passage::First);
        assert_eq!(siding_of(&il, 101), None);
    }

    #[test]
    fn trn_10_a_siding_report_the_describer_denies_is_an_error() {
        let (il, _) = insert(interlocking(), Track::V1, 10, TrainKind::Regional);
        let (il, _) = command(il, Command::TakeSiding { number: FIRST });
        let (il, out) = command(il, Command::OccupySiding { number: FIRST });
        assert_eq!(
            texts(&out),
            vec![String::from(
                "RE 101 dice estar apartado, pero el describidor no lo tiene en ARJ–VCA C02, vía 1"
            )]
        );
        assert!(occupied(&il, 10));
    }
}
