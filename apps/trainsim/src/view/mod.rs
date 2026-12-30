//! El panel del puesto de mando (especificación, d; IMP-11): todo lo que se ve, calculado en
//! Rust para que el JavaScript solo pinte. [`panel`] lo construye con lo que publica cada actor:
//! lo que el CTC sabe (cantones, señales, describidor) y la capa de simulador (posición,
//! velocidad, PZB y estado), que el cuadro de vías integra (IMP-17). Las posiciones de la vía van
//! en % de su grupo, y la de cada tren, relativa a su cantón. Las tablas de la línea y del
//! material están en [`tables`] y el detalle de cada viaje, en [`trips()`].

mod tables;
mod trips;

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::Serialize;

use crate::domain::interlocking::{CtcState, CtcTrack, Siding, SidingStage, TrainRecord};
use crate::domain::line::{
    CantonId, Line, Place, Protection, SIDING_LENGTH, SIDING_OVERLAP, SIDING_SPAN, Station, Track,
};
use crate::domain::log::Level;
use crate::domain::post::{Post, TrafficInterval};
use crate::domain::profile::Ramp;
use crate::domain::rolling_stock::{Family, Grade, MAX_TRAIN_LENGTH, TrainKind};
use crate::domain::signals::Aspect;
use crate::domain::slope::Slope;
use crate::domain::train::{Body, STOP_BEFORE_SIGNAL};
use crate::domain::train_id::{TrainNumber, label};
use crate::domain::units::{format_distance, format_km, kmh};
use crate::domain::world::World;
use crate::runtime::clock::TimeFactor;
pub use tables::{LoadRow, SectionRow, TypeRow};
use tables::{loads, sections, types};
use trips::arrival;
pub use trips::{CantonRef, Trip, trips};

/// La edad a partir de la cual un tren se dibuja atenuado, en s (especificación, d).
pub const STALE_S: f64 = 3.0;
/// Lo mínimo que mide la flecha de un tren, en parte de la longitud de su fila: lo que necesita
/// su velocidad para caber dentro (IMP-17).
const ARROW_SHARE: f64 = 0.035;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Panel {
    pub header: Header,
    pub indicators: Indicators,
    pub rows: Vec<Row>,
    pub trains: Vec<TrainRow>,
    pub sections: Vec<SectionRow>,
    pub types: Vec<TypeRow>,
    pub loads: Vec<LoadRow>,
    pub load_note: String,
    pub settings: Settings,
    pub log: Vec<LogRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Header {
    pub title: String,
    pub summary: String,
    pub utc: String,
    pub madrid: String,
    pub factor: TimeFactor,
    pub paused: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Indicators {
    pub trains: usize,
    pub occupied: usize,
    pub hp0: usize,
    pub blocks: usize,
    pub radio_pending: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StationRef {
    pub code: &'static str,
    pub name: &'static str,
    pub pk: String,
    /// En metros enteros, con su unidad; `None` si la línea no la tiene (GEO-12).
    pub altitude: Option<String>,
    /// Dónde cae en el mapa (IMP-20); `None` si la línea no tiene coordenadas (GEO-14).
    pub map: Option<MapPoint>,
}

/// Un punto del mapa, en km hacia el este y hacia el sur, con un decimal (GEO-14).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MapPoint {
    pub east: f64,
    pub south: f64,
}

impl From<Place> for MapPoint {
    fn from(place: Place) -> MapPoint {
        let (east, south) = place.plane();
        let [east, south] = [east, south].map(|km| (km * 10.0).round() / 10.0);
        MapPoint { east, south }
    }
}

/// Una fila del cuadro: un tramo.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub from: StationRef,
    pub to: StationRef,
    pub start: f64,
    pub end: f64,
    /// Su rampa de escenario, en ‰ (ETC-07): positiva si sube la vía 1; 0 si es llano.
    pub slope: Slope,
    /// Las rampas del tramo, sin huecos: las del perfil (GEO-13) con la de escenario (ETC-07).
    /// Sin perfil, una sola.
    pub ramps: Vec<RampRef>,
    pub groups: Vec<Group>,
}

/// Una rampa del perfil, de PK menor a mayor.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RampRef {
    pub start: f64,
    pub end: f64,
    /// Si sube, baja o es llana para cada vía, en su sentido de la marcha (IMP-19).
    pub climb: [Option<Climb>; 2],
    /// Lo que se lee al pasar por encima: `↘ 5,2 ‰`, que baja hacia los PK mayores, con sus PK y
    /// sus altitudes.
    pub detail: String,
}

/// Un grupo de pantalla (GEO-03), con sus dos vías: `tracks[0]` es la vía 1 y `tracks[1]` la 2.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Group {
    pub name: String,
    pub start: f64,
    pub end: f64,
    pub cantons: usize,
    pub length: String,
    pub tracks: [Cell; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cell {
    pub occupied: bool,
    pub blocked: bool,
    /// La señal de su apartadero, si alguno de sus cantones tiene uno (GEO-07, TRN-12).
    pub siding: Option<SidingSignal>,
    /// Los números de los trenes que la ocupan según el describidor.
    pub owners: Vec<u32>,
    pub labels: Vec<String>,
    /// La señal real de salida de su último cantón en el sentido de la vía.
    pub signal: Option<SignalMark>,
    /// Las señales intermedias del grupo, para que un Hp 0 no quede oculto.
    pub marks: Vec<SignalMark>,
    pub cantons: Vec<CantonTip>,
    /// Grupo, vía, PK y cada cantón con su estado y su señal (especificación, d: tooltips).
    pub tooltip: String,
}

/// La señal triangular de un apartadero (TRN-12).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SidingSignal {
    /// Dónde entra su cantón en el grupo, en % desde el PK más bajo: 0 en vía 1 y 100 en vía 2.
    pub start: f64,
    /// Los metros desde esa entrada hasta el desvío de entrada, tal como se dibuja (IMP-17):
    /// negativos si ampliado empieza en el cantón anterior.
    pub switch: f64,
    /// Hasta su señal.
    pub signal: f64,
    /// Hasta el final del cantón, donde desemboca en el siguiente (GEO-07).
    pub exit: f64,
    /// Sin aspecto, está apagada: el apartadero está libre.
    pub aspect: Option<Aspect>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SignalMark {
    /// El cantón que protege: es lo que se envía para autorizar el rebase.
    pub protects: usize,
    pub position: f64,
    /// Dónde cae en su grupo, en % de su longitud desde el PK más bajo.
    pub offset: f64,
    pub aspect: Aspect,
    pub zs1: bool,
    pub name: String,
    /// Lo que se lee al pasar por encima: `señal de salida de …: Hp 0 + Zs 1`.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CantonTip {
    pub id: usize,
    /// Dónde empieza en su grupo, en % de su longitud desde el PK más bajo.
    pub offset: f64,
    /// Cuánto ocupa, en % de la longitud del grupo.
    pub width: f64,
    pub name: String,
    pub start: String,
    pub end: String,
    pub occupied: bool,
    pub blocked: bool,
    pub siding: bool,
    pub labels: Vec<String>,
    /// El aspecto de su señal de salida, si la tiene.
    pub aspect: Option<Aspect>,
    /// Ese aspecto como se lee, o `—` si el cantón no tiene señal de salida.
    pub signal: String,
    /// El cantón que protege esa señal: es lo que se envía para el Zs 1.
    pub protects: Option<usize>,
    pub zs1: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrainRow {
    pub number: u32,
    pub label: String,
    pub kind: TrainKind,
    /// Viajeros o mercancías: la página elige con ella la silueta de la flecha (IMP-17).
    pub family: Family,
    pub track: Track,
    /// El cantón de su cabeza según el describidor: lo que sabe el CTC.
    pub canton: String,
    /// Su apartadero, si tiene uno (TRN-10, TRN-11): la página ofrece entonces reanudarlo.
    pub siding: Option<String>,
    pub composition: String,
    pub length: String,
    pub mass: String,
    /// La capa de simulador: vacía si aún no hay instrumentación.
    pub sim: Option<TrainSim>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrainSim {
    /// La hora de Madrid a la que llegaría a su estación final, `HH:MM`, o `—` (TRN-09).
    pub eta: String,
    /// El tren que le persigue por su vía, o `—`.
    pub follower: String,
    /// Los metros libres entre su cola y la cabeza del que le persigue, o `—`.
    pub gap: String,
    pub head: f64,
    pub tail: f64,
    pub pk: String,
    pub row: usize,
    pub kmh: f64,
    pub pzb: String,
    pub status: String,
    pub age: f64,
    pub stale: bool,
    /// Se dibuja en el carril del apartadero: está entrando, dentro o saliendo.
    pub aside: bool,
    /// El grupo de su fila donde está la cabeza.
    pub group: usize,
    /// El cantón de la cabeza.
    pub canton: usize,
    /// Cuánto de ese cantón ha recorrido la cabeza, de 0 a 1 (IMP-17).
    pub progress: f64,
    /// Los metros con que se dibuja: su longitud, o más si así no cupiera la velocidad.
    pub drawn: f64,
    /// Si sube o baja en su sentido de la marcha; nada en llano (IMP-19).
    pub climb: Option<Climb>,
}

/// Lo que hace la vía bajo la cabeza de un tren, en el sentido de su marcha (IMP-19).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Climb {
    Up,
    Down,
}

/// La pendiente, en tanto por uno, por debajo de la cual la vía cuenta como llana (IMP-19).
const LEVEL: f64 = 0.0005;

impl Climb {
    fn of(slope: f64) -> Option<Climb> {
        if slope.abs() < LEVEL {
            None
        } else if slope > 0.0 {
            Some(Climb::Up)
        } else {
            Some(Climb::Down)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KindRef {
    pub code: TrainKind,
    pub name: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Settings {
    pub grade: Grade,
    pub grades: Vec<GradeRef>,
    /// Si la línea admite rampas de escenario: solo con ETCS 2 (ETC-07).
    pub slopes_enabled: bool,
    pub slopes: Vec<SlopeRef>,
    pub traffic: bool,
    pub minutes: TrafficInterval,
    pub intervals: Vec<TrafficInterval>,
    pub factors: Vec<TimeFactor>,
    pub kinds: Vec<KindRef>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GradeRef {
    pub value: Grade,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SlopeRef {
    pub value: Slope,
    pub text: String,
}

/// El texto de una rampa que se puede elegir, con la vía que sube.
fn slope_text(slope: Slope) -> String {
    match slope.per_mille().cmp(&0) {
        std::cmp::Ordering::Equal => String::from("Llana"),
        std::cmp::Ordering::Greater => format!("{slope}: sube la vía 1, baja la 2"),
        std::cmp::Ordering::Less => format!("{slope}: sube la vía 2, baja la 1"),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LogRow {
    pub time: String,
    pub level: Level,
    pub text: String,
}

/// El aspecto que se ve, con el Zs 1 si está encendido: `Hp 0 + Zs 1`.
fn aspect_text(ctc: &CtcTrack, protects: CantonId) -> String {
    let aspect = ctc.aspects[protects.0];
    if ctc.zs1[protects.0] {
        format!("{aspect} + Zs 1")
    } else {
        aspect.to_string()
    }
}

/// Una longitud en metros con un decimal y coma: `309,5 m`.
pub(super) fn meters(m: f64) -> String {
    format!("{m:.1} m").replace('.', ",")
}

/// La hora de Madrid con ese formato; `None` si no hay base de husos.
fn madrid_time(at: Timestamp, format: &str) -> Option<String> {
    at.in_tz("Europe/Madrid")
        .ok()
        .map(|z| z.strftime(format).to_string())
}

/// La hora en UTC y en Madrid, `HH:MM:SS`; Madrid queda en blanco si no hay base de husos.
fn clock_texts(now: Timestamp) -> (String, String) {
    let utc = now.strftime("%H:%M:%S").to_string();
    let madrid = madrid_time(now, "%H:%M:%S").unwrap_or_default();
    (utc, madrid)
}

/// Una rampa del cuadro: la del perfil, si la línea lo tiene, más la de escenario del tramo.
fn ramp_ref((start, end): (f64, f64), profile: Option<&Ramp>, scenario: Slope) -> RampRef {
    let per_mille = profile.map_or(0.0, Ramp::per_mille) + f64::from(scenario.per_mille());
    let tenths = format!("{:.1}", per_mille.abs()).replace('.', ",");
    let arrow = if tenths == "0,0" {
        "→"
    } else if per_mille > 0.0 {
        "↗"
    } else {
        "↘"
    };
    let altitudes = profile.map_or_else(String::new, |r| {
        format!(" · de {:.0} a {:.0} m", r.from, r.to)
    });
    RampRef {
        start,
        end,
        climb: Track::ALL.map(|track| Climb::of(per_mille / 1000.0 * track.direction())),
        detail: format!(
            "{arrow} {tenths} ‰ · PK {} a {}{altitudes}",
            format_km(start),
            format_km(end)
        ),
    }
}

/// Las rampas del tramo entre dos PK, de menor a mayor.
fn ramps(line: &Line, (start, end): (f64, f64), scenario: Slope) -> Vec<RampRef> {
    if line.profile().is_flat() {
        return vec![ramp_ref((start, end), None, scenario)];
    }
    line.profile()
        .between(start, end)
        .map(|r| ramp_ref((r.start, r.end), Some(r), scenario))
        .collect()
}

fn station_ref(s: &Station) -> StationRef {
    StationRef {
        code: s.code,
        name: s.name,
        pk: format_km(s.pk),
        altitude: s.altitude.map(|m| format!("{m:.0} m")),
        map: s.place.map(MapPoint::from),
    }
}

/// Lo que muestra la señal de un apartadero según la fase de su tren (TRN-12).
fn siding_aspect(stage: SidingStage) -> Aspect {
    match stage {
        SidingStage::Assigned | SidingStage::Occupied | SidingStage::Leaving => Aspect::Hp0,
        SidingStage::Departing => Aspect::Ks2,
    }
}

fn siding_signal(
    line: &Line,
    ctc: &CtcState,
    track: Track,
    c: CantonId,
    (start, end): (f64, f64),
) -> Option<SidingSignal> {
    if !line.has_siding(track, c) {
        return None;
    }
    let entry = line.junction_position(line.entry_junction(track, c))?;
    let aspect = ctc
        .trains
        .iter()
        .filter(|t| t.record.track == track)
        .find_map(|t| t.siding.filter(|s| s.canton == c))
        .map(|s| siding_aspect(s.stage));
    let state = aspect.map_or_else(|| String::from("apagada"), |a| a.to_string());
    let canton = line.canton(c)?;
    let exit = canton.length();
    let scale = siding_scale(line, canton.section);
    Some(SidingSignal {
        start: percent(entry, (start, end)),
        switch: exit - scale * SIDING_SPAN,
        signal: exit - scale * SIDING_OVERLAP,
        exit,
        aspect,
        text: format!("señal del apartadero de {}: {state}", line.canton_name(c)),
    })
}

/// Dónde cae `position` entre `start` y `end`, en %.
fn percent(position: f64, (start, end): (f64, f64)) -> f64 {
    if end > start {
        ((position - start) / (end - start) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// Las marcas de las señales de salida de unos cantones en una vía.
fn mark(
    line: &Line,
    track: Track,
    ctc: &CtcTrack,
    c: CantonId,
    (start, end): (f64, f64),
) -> Option<SignalMark> {
    line.exit_signal(track, c).map(|s| {
        let name = format!("señal de salida de {}", line.canton_name(c));
        SignalMark {
            protects: s.protects.0,
            position: s.position,
            offset: percent(s.position, (start, end)),
            aspect: ctc.aspects[s.protects.0],
            zs1: ctc.zs1[s.protects.0],
            text: format!("{name}: {}", aspect_text(ctc, s.protects)),
            name,
        }
    })
}

fn cell(
    line: &Line,
    track: Track,
    state: &CtcState,
    (group, cantons): (&str, std::ops::Range<usize>),
    labels: &BTreeMap<u32, String>,
    aside: &Aside,
) -> Cell {
    let ctc = &state.tracks[track.index()];
    let ids: Vec<CantonId> = cantons.clone().map(CantonId).collect();
    // El último cantón en el sentido de la vía: el de PK más alto en vía 1 y el más bajo en vía 2.
    let last = match track {
        Track::V1 => ids.last().copied(),
        Track::V2 => ids.first().copied(),
    };
    let span = (
        ids.first()
            .and_then(|&c| line.canton(c))
            .map_or(0.0, |c| c.start),
        ids.last()
            .and_then(|&c| line.canton(c))
            .map_or(0.0, |c| c.end),
    );
    let label_of = |n: u32| labels.get(&n).cloned().unwrap_or_else(|| n.to_string());
    let owners: Vec<u32> = ids
        .iter()
        .flat_map(|c| ctc.owners[c.0].iter().map(|n| n.0))
        .fold(Vec::new(), |mut all, n| {
            if !all.contains(&n) {
                all.push(n);
            }
            all
        });
    let cell = Cell {
        occupied: ids.iter().any(|c| ctc.occupied[c.0]),
        blocked: ids.iter().any(|c| ctc.blocked[c.0]),
        siding: ids
            .iter()
            .find_map(|&c| siding_signal(line, state, track, c, span)),
        labels: owners.iter().map(|&n| label_of(n)).collect(),
        owners,
        signal: last.and_then(|c| mark(line, track, ctc, c, span)),
        marks: ids
            .iter()
            .filter(|&&c| Some(c) != last)
            .filter_map(|&c| mark(line, track, ctc, c, span))
            .collect(),
        tooltip: String::new(),
        cantons: ids
            .iter()
            .filter_map(|&c| line.canton(c))
            .map(|canton| CantonTip {
                id: canton.id.0,
                offset: percent(canton.start, span),
                width: percent(canton.end, span) - percent(canton.start, span),
                name: line.canton_name(canton.id),
                start: format_km(canton.start),
                end: format_km(canton.end),
                occupied: ctc.occupied[canton.id.0],
                blocked: ctc.blocked[canton.id.0],
                siding: line.has_siding(track, canton.id),
                labels: ctc.owners[canton.id.0]
                    .iter()
                    .map(|n| label_of(n.0))
                    .collect(),
                aspect: line
                    .exit_signal(track, canton.id)
                    .map(|s| ctc.aspects[s.protects.0]),
                signal: line
                    .exit_signal(track, canton.id)
                    .map_or_else(|| String::from("—"), |s| aspect_text(ctc, s.protects)),
                protects: line.exit_signal(track, canton.id).map(|s| s.protects.0),
                zs1: line
                    .exit_signal(track, canton.id)
                    .is_some_and(|s| ctc.zs1[s.protects.0]),
            })
            .collect(),
    };
    let lines = cell.cantons.iter().map(|c| {
        let state = match (c.blocked, c.occupied) {
            (true, _) => "bloqueado",
            (false, true) => "ocupado",
            (false, false) => "libre",
        };
        let trains = if c.labels.is_empty() {
            String::new()
        } else {
            format!(" ({})", c.labels.join(", "))
        };
        let siding = match (c.siding, aside.get(&(track, CantonId(c.id)))) {
            (true, Some(train)) => format!(" · apartadero ({train})"),
            (true, None) => String::from(" · apartadero"),
            (false, _) => String::new(),
        };
        format!("{}: {state}{trains} · señal {}{siding}", c.name, c.signal)
    });
    let head = format!(
        "{group} · vía {} · PK {} – {}",
        track.number(),
        format_km(span.0),
        format_km(span.1)
    );
    Cell {
        tooltip: std::iter::once(head)
            .chain(lines)
            .collect::<Vec<_>>()
            .join("\n"),
        ..cell
    }
}

/// Los metros con que se dibuja un tren de `length` en la fila del tramo `section` (IMP-17).
fn drawn_length(line: &Line, section: usize, length: f64) -> f64 {
    let row = line
        .section_stations(section)
        .map_or(0.0, |(from, to)| to.pk - from.pk);
    length.max(ARROW_SHARE * row)
}

/// Los metros de la flecha de un tren, según la fila en la que va su cabeza.
fn arrow_length(line: &Line, body: &Body) -> f64 {
    let section = line
        .canton_at(body.track, body.head)
        .and_then(|c| line.canton(c))
        .map_or(0, |c| c.section);
    drawn_length(line, section, (body.head - body.tail).abs())
}

/// Si el cantón queda entero por detrás del punto `position` en el sentido de la vía.
fn passed(line: &Line, track: Track, c: CantonId, position: f64) -> bool {
    line.canton(c).is_some_and(|c| match track {
        Track::V1 => c.end <= position,
        Track::V2 => c.start >= position,
    })
}

/// Los cantones que un tren ya ha recorrido por la vía general y que su flecha, con la punta en
/// `head`, aún tapa. El de su apartadero no cuenta aquí (GEO-07) y, una vez que no está entrando
/// en él, tampoco los anteriores.
fn under_arrow<'a>(
    line: &'a Line,
    body: &'a Body,
    head: f64,
    entering: bool,
) -> impl Iterator<Item = CantonId> + 'a {
    let back = head - body.track.direction() * arrow_length(line, body);
    let beyond = move |c: CantonId, siding: CantonId| match body.track {
        Track::V1 => c.0 > siding.0,
        Track::V2 => c.0 < siding.0,
    };
    body.itinerary.visited().iter().copied().filter(move |&c| {
        !passed(line, body.track, c, back)
            && body
                .siding_track
                .is_none_or(|s| c != s && (entering || beyond(c, s)))
    })
}

/// El cantón paralelo a un apartadero en el que los contadores aún cuentan al tren que entra o
/// sale de él (TRN-10, TRN-11), aunque no lo pise.
fn parallel(line: &Line, siding: Option<Siding>, body: &Body) -> Option<CantonId> {
    body.siding_track.filter(|&c| {
        let in_use = siding.is_some_and(|s| {
            s.canton == c
                && match s.stage {
                    SidingStage::Assigned | SidingStage::Departing => true,
                    SidingStage::Occupied | SidingStage::Leaving => false,
                }
        });
        in_use || (!body.aside && !passed(line, body.track, c, body.tail))
    })
}

/// Quita un tren de un cantón que no pisa: queda libre si no hay otro, con las señales como las
/// tiene el enclavamiento.
fn lift(mut shown: CtcState, track: Track, c: CantonId, number: TrainNumber) -> CtcState {
    let t = &mut shown.tracks[track.index()];
    t.owners[c.0].retain(|&n| n != number);
    if t.owners[c.0].is_empty() {
        t.occupied[c.0] = false;
    }
    shown
}

/// Cierra la señal de salida de la vía general paralela a un apartadero del que está saliendo un
/// tren: protege el desvío (TRN-12).
fn close_exit(line: &Line, mut shown: CtcState, track: Track, siding: CantonId) -> CtcState {
    if let Some(next) = line.next(track, siding) {
        shown.tracks[track.index()].aspects[next.0] = Aspect::Hp0;
    }
    shown
}

/// Da por ocupado un cantón: su señal en Hp 0 y la anterior, si estaba en Ks 1, en Ks 2.
fn hold(
    line: &Line,
    mut shown: CtcState,
    (track, c, number): (Track, CantonId, TrainNumber),
) -> CtcState {
    let t = &mut shown.tracks[track.index()];
    t.occupied[c.0] = true;
    t.aspects[c.0] = Aspect::Hp0;
    if !t.owners[c.0].contains(&number) {
        t.owners[c.0].push(number);
    }
    if let Some(before) = line
        .previous(track, c)
        .filter(|b| t.aspects[b.0] == Aspect::Ks1)
    {
        t.aspects[before.0] = Aspect::Ks2;
    }
    shown
}

/// El estado que muestra el cuadro (IMP-17): el del enclavamiento, y además ocupados los cantones
/// que aún tapa la flecha de un tren en la vía general. El de un apartadero con el tren entero
/// dentro no está ocupado, pero sí protegido.
fn as_drawn(line: &Line, ctc: &CtcState, world: &World) -> CtcState {
    ctc.trains.iter().fold(ctc.clone(), |shown, t| {
        let Some((body, _)) = world.body(t.record.number) else {
            return shown;
        };
        let placed = placed(line, t.siding, body);
        // Mientras sale del apartadero, protege también el desvío de salida.
        let leaving = t.siding.filter(|s| {
            s.stage == SidingStage::Departing && (body.aside || body.siding_track == Some(s.canton))
        });
        let shown = match leaving {
            Some(s) => close_exit(line, shown, t.record.track, s.canton),
            None => shown,
        };
        let shown = match parallel(line, t.siding, body).filter(|_| !placed.straddles) {
            Some(c) => lift(shown, body.track, c, body.number),
            None => shown,
        };
        if body.aside {
            return shown;
        }
        let entering = t.siding.is_some_and(|s| s.stage == SidingStage::Assigned);
        under_arrow(line, body, placed.head, entering).fold(shown, |shown, c| {
            hold(line, shown, (body.track, c, body.number))
        })
    })
}

/// Cuánto se amplía un apartadero al dibujarlo: lo mismo que la flecha del tren más largo
/// (IMP-17).
fn siding_scale(line: &Line, section: usize) -> f64 {
    drawn_length(line, section, MAX_TRAIN_LENGTH) / MAX_TRAIN_LENGTH
}

/// Cómo se dibuja un tren (IMP-17).
struct Placed {
    /// El PK donde va la punta de su flecha.
    head: f64,
    /// Va por el carril del apartadero: entrando, dentro o saliendo (GEO-07).
    aside: bool,
    /// Está entrando y aún le queda parte en la vía general, antes del desvío.
    straddles: bool,
}

/// Dónde se dibuja un tren: donde está, salvo en el cantón de su apartadero, que va ampliado.
fn placed(line: &Line, siding: Option<Siding>, body: &Body) -> Placed {
    let there = Placed {
        head: body.head,
        aside: body.aside,
        straddles: false,
    };
    let Some(c) = line.canton_at(body.track, body.head) else {
        return there;
    };
    let own = siding.filter(|s| s.canton == c);
    let entering = own.is_some_and(|s| s.stage == SidingStage::Assigned);
    // Va a tomar el desvío o ya lo ha tomado.
    let routed = entering || body.siding_track == Some(c);
    let (Some(canton), Some(exit)) = (line.canton(c), line.siding_exit(body.track, c)) else {
        return there;
    };
    if !(body.aside || routed || own.is_some()) {
        return there;
    }
    let dir = body.track.direction();
    let scale = siding_scale(line, canton.section);
    let left = drawn_to_exit(scale, canton.length(), (exit - body.head) * dir);
    let switch = scale * SIDING_SPAN;
    Placed {
        head: exit - dir * left,
        aside: body.aside || (routed && left <= switch),
        straddles: entering
            && !body.aside
            && left + arrow_length(line, body) > switch.min(canton.length()),
    }
}

/// Los metros que se dibujan entre un tren y el final del cantón de su apartadero cuando de verdad
/// le faltan `real`: el desvío cae donde se dibuja y, detenido, queda justo antes de la señal
/// dibujada. En los extremos del cantón coinciden, para que no dé saltos.
fn drawn_to_exit(scale: f64, canton: f64, real: f64) -> f64 {
    let stopped = (
        SIDING_OVERLAP + STOP_BEFORE_SIGNAL,
        scale * (SIDING_OVERLAP + SIDING_LENGTH / 12.0),
    );
    // Si el desvío dibujado cae fuera del cantón, no sirve de referencia.
    let switch = Some((SIDING_SPAN, scale * SIDING_SPAN)).filter(|&(_, drawn)| drawn < canton);
    let knots: Vec<(f64, f64)> = [
        Some((0.0, 0.0)),
        Some(stopped),
        switch,
        Some((canton, canton)),
    ]
    .into_iter()
    .flatten()
    .collect();
    knots.windows(2).find(|w| real <= w[1].0).map_or(real, |w| {
        let ((from, drawn_from), (to, drawn_to)) = (w[0], w[1]);
        drawn_from + (real - from) / (to - from) * (drawn_to - drawn_from)
    })
}

/// Los trenes que están dentro de un apartadero, por vía y cantón.
type Aside = BTreeMap<(Track, CantonId), String>;

fn aside(ctc: &CtcState) -> Aside {
    ctc.trains
        .iter()
        .filter_map(|t| {
            t.siding
                .filter(|s| matches!(s.stage, SidingStage::Occupied | SidingStage::Leaving))
                .map(|s| ((t.record.track, s.canton), t.record.label()))
        })
        .collect()
}

fn rows(line: &Line, ctc: &CtcState, labels: &BTreeMap<u32, String>) -> Vec<Row> {
    let aside = aside(ctc);
    line.sections()
        .iter()
        .filter_map(|section| {
            let (from, to) = line.section_stations(section.from)?;
            let (start, end) = (from.pk, to.pk);
            Some(Row {
                from: station_ref(from),
                to: station_ref(to),
                start,
                end,
                slope: ctc.slopes.get(section.from),
                ramps: ramps(line, (start, end), ctc.slopes.get(section.from)),
                groups: section
                    .groups
                    .iter()
                    .enumerate()
                    .map(|(g, range)| {
                        let first = line.cantons().get(range.start);
                        let last = line.cantons().get(range.end.saturating_sub(1));
                        let (g_start, g_end) = (
                            first.map_or(start, |c| c.start),
                            last.map_or(end, |c| c.end),
                        );
                        Group {
                            name: line.group_name(section.from, g),
                            start: g_start,
                            end: g_end,
                            cantons: range.len(),
                            length: format_km(g_end - g_start),
                            tracks: Track::ALL.map(|track| {
                                cell(
                                    line,
                                    track,
                                    ctc,
                                    (&line.group_name(section.from, g), range.clone()),
                                    labels,
                                    &aside,
                                )
                            }),
                        }
                    })
                    .collect(),
            })
        })
        .collect()
}

/// Dónde se dibuja un tren (IMP-17).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Placement {
    row: usize,
    group: usize,
    canton: usize,
    progress: f64,
}

/// El sitio de un tren con la cabeza en `head` y la cola en `tail`: el cantón de la cabeza
/// y cuánto lo ha recorrido.
fn placement(line: &Line, track: Track, head: f64) -> Placement {
    let Some(canton) = line.canton_at(track, head).and_then(|c| line.canton(c)) else {
        return Placement::default();
    };
    let group = line
        .sections()
        .get(canton.section)
        .and_then(|s| s.groups.iter().position(|g| g.contains(&canton.id.0)))
        .unwrap_or_default();
    let inside = match track {
        Track::V1 => head - canton.start,
        Track::V2 => canton.end - head,
    };
    Placement {
        row: canton.section,
        group,
        canton: canton.id.0,
        progress: (inside / (canton.end - canton.start)).clamp(0.0, 1.0),
    }
}

/// El tren que va detrás de `body`: de los de su vía cuya cabeza no ha llegado a la suya, el más
/// cercano.
fn follower<'a>(ctc: &'a CtcState, world: &World, body: &Body) -> Option<&'a TrainRecord> {
    let along = |b: &Body| b.head * b.track.direction();
    ctc.trains
        .iter()
        .filter_map(|t| world.body(t.record.number).map(|(b, _)| (&t.record, b)))
        .filter(|(_, other)| other.track == body.track && along(other) < along(body))
        .max_by(|(_, a), (_, b)| along(a).total_cmp(&along(b)))
        .map(|(record, _)| record)
}

fn trains(line: &Line, ctc: &CtcState, world: &World, now: Timestamp) -> Vec<TrainRow> {
    ctc.trains
        .iter()
        .map(|t| {
            let record = &t.record;
            let sim = world.body(record.number).map(|(body, at)| {
                let age = now.duration_since(at).as_secs_f64().max(0.0);
                let place = placement(line, body.track, body.head);
                let placed = placed(line, t.siding, body);
                let chaser = follower(ctc, world, body);
                TrainSim {
                    eta: arrival(line, record, body, at)
                        .and_then(|(eta, _)| madrid_time(eta, "%H:%M"))
                        .unwrap_or_else(|| String::from("—")),
                    follower: chaser.map_or_else(|| String::from("—"), TrainRecord::label),
                    gap: chaser
                        .and_then(|c| world.gap(record.number, c.number, now))
                        .map_or_else(|| String::from("—"), format_distance),
                    head: body.head,
                    tail: body.tail,
                    pk: format_km(body.head),
                    row: place.row,
                    kmh: kmh(body.v).round(),
                    pzb: body.pzb.clone(),
                    status: body.status.text(body.v == 0.0),
                    age: (age * 10.0).round() / 10.0,
                    stale: age > STALE_S,
                    aside: placed.aside,
                    group: place.group,
                    canton: place.canton,
                    progress: placement(line, body.track, placed.head).progress,
                    drawn: arrow_length(line, body),
                    climb: Climb::of(
                        line.profile().slope_at(body.track, body.head)
                            + ctc.slopes.get(place.row).along(body.track),
                    ),
                }
            });
            TrainRow {
                number: record.number.0,
                label: record.label(),
                kind: record.kind,
                family: record.kind.family(),
                track: record.track,
                canton: t
                    .head_canton
                    .map_or_else(String::new, |c| line.canton_name(c)),
                siding: t.siding.map(|s| {
                    let place = line.canton_name(s.canton);
                    match s.stage {
                        SidingStage::Assigned => format!("va a apartarse en {place}"),
                        SidingStage::Occupied => format!("apartado en {place}"),
                        SidingStage::Leaving => {
                            format!("apartado en {place}, esperando vía libre")
                        }
                        SidingStage::Departing => format!("sale de {place}"),
                    }
                }),
                composition: record.consist.description.clone(),
                length: meters(record.consist.length),
                mass: format!("{:.0} t", record.consist.mass_t),
                sim,
            }
        })
        .collect()
}

/// El panel completo en un instante.
pub fn panel(
    line: &Line,
    ctc: &CtcState,
    world: &World,
    post: &Post,
    now: Timestamp,
    factor: TimeFactor,
    paused: bool,
) -> Panel {
    let labels: BTreeMap<u32, String> = ctc
        .trains
        .iter()
        .map(|t| (t.record.number.0, label(t.record.kind, t.record.number)))
        .collect();
    let (utc, madrid) = clock_texts(now);
    let (loads, load_note) = loads(post.grade, line);
    let shown = as_drawn(line, ctc, world);
    let hp0 = Track::ALL
        .into_iter()
        .map(|track| {
            line.cantons()
                .iter()
                .filter(|c| line.signal(track, c.id).is_some())
                .filter(|c| shown.tracks[track.index()].aspects[c.id.0] == Aspect::Hp0)
                .count()
        })
        .sum();
    Panel {
        header: Header {
            title: format!("Puesto de mando · {}", line.name),
            summary: format!(
                "{} · {} km · {} estaciones · {} tramos · {} cantones por vía · doble vía con circulación a derechas · {}",
                match line.protection() {
                    Protection::Pzb => "Línea convencional",
                    Protection::Etcs2 => "Línea de alta velocidad",
                },
                format_km(line.length()),
                line.stations().len(),
                line.sections().len(),
                line.cantons().len(),
                match line.protection() {
                    Protection::Pzb => String::from("señales Ks (código alemán) · PZB 90"),
                    Protection::Etcs2 => format!(
                        "señales Ks (código alemán) · ETCS nivel 2 a {:.0} km/h",
                        line.vmax_kmh()
                    ),
                }
            ),
            utc,
            madrid,
            factor,
            paused,
        },
        indicators: Indicators {
            trains: ctc.trains.len(),
            occupied: shown
                .tracks
                .iter()
                .map(|t| t.occupied.iter().filter(|&&o| o).count())
                .sum(),
            hp0,
            blocks: ctc
                .tracks
                .iter()
                .map(|t| t.blocked.iter().filter(|&&b| b).count())
                .sum(),
            radio_pending: post.pending(),
        },
        rows: rows(line, &shown, &labels),
        trains: trains(line, ctc, world, now),
        sections: sections(line),
        types: types(post.grade, line),
        loads,
        load_note,
        settings: Settings {
            grade: post.grade,
            grades: Grade::ALL
                .into_iter()
                .filter(|&g| line.admits_grade(g))
                .map(|g| GradeRef {
                    value: g,
                    text: g.to_string(),
                })
                .collect(),
            slopes_enabled: line.protection() == Protection::Etcs2,
            slopes: Slope::all()
                .map(|s| SlopeRef {
                    value: s,
                    text: slope_text(s),
                })
                .collect(),
            traffic: post.traffic.enabled,
            minutes: post.traffic.interval,
            intervals: TrafficInterval::ALL.to_vec(),
            factors: TimeFactor::ALL.to_vec(),
            kinds: line
                .kinds()
                .iter()
                .map(|&k| KindRef {
                    code: k,
                    name: k.spec().name,
                })
                .collect(),
        },
        log: post
            .log()
            .map(|e| LogRow {
                time: e.at.strftime("%H:%M:%S").to_string(),
                level: e.level,
                text: e.text.clone(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::post::OperatorCommand;
    use crate::domain::profile::Profile;
    use crate::domain::radio::Order;
    use crate::domain::slope::Slope;
    use crate::domain::train_id::TrainNumber;
    use crate::fixtures::{shared_line, start};
    use crate::simulation::{Options, Simulation};
    use std::sync::Arc;

    fn view(sim: &Simulation, line: &Line) -> Panel {
        panel(
            line,
            &sim.ctc(),
            sim.world(),
            sim.post(),
            sim.now(),
            TimeFactor::One,
            false,
        )
    }

    #[test]
    fn geo_13_the_panel_shows_the_ramps_of_each_section() {
        let line = shared_line();
        let sim = Simulation::new(Arc::clone(&line), start(), Options::default());
        let p = view(&sim, &line);
        let (up, down) = (Some(Climb::Up), Some(Climb::Down));
        let climbs = |row: usize| -> Vec<[Option<Climb>; 2]> {
            p.rows[row].ramps.iter().map(|r| r.climb).collect()
        };
        assert_eq!(
            climbs(0),
            [[down, up], [down, up], [down, up], [None, None]],
            "cada vía, en su sentido"
        );
        assert_eq!(climbs(9), [[up, down]]);
        assert!(
            p.rows[9].ramps[0].detail.starts_with("↗ 3,2 ‰ · "),
            "{}",
            p.rows[9].ramps[0].detail
        );
        assert_eq!(
            p.rows[0].ramps[0].detail,
            "↘ 5,2 ‰ · PK 0,0 a 10,0 · de 627 a 575 m"
        );
        assert_eq!(p.settings.grades[0].value, Grade::TwoAndHalf);

        // Sin perfil, una rampa por tramo: llana o la de escenario.
        let line = Arc::new(Line::madrid_valencia().expect("línea válida"));
        let sim = Simulation::new(Arc::clone(&line), start(), Options::default()).operator(
            OperatorCommand::SetSlope {
                section: 1,
                slope: Slope::try_from(-25).expect("una rampa que se puede elegir"),
            },
        );
        let p = view(&sim, &line);
        let ramp = |row: usize| {
            (
                p.rows[row].ramps[0].climb,
                p.rows[row].ramps[0].detail.clone(),
            )
        };
        assert_eq!(
            ramp(0),
            ([None, None], String::from("→ 0,0 ‰ · PK 0,0 a 27,4"))
        );
        assert_eq!(
            ramp(1),
            ([down, up], String::from("↘ 25,0 ‰ · PK 27,4 a 77,3"))
        );
        assert!(p.rows.iter().all(|r| r.ramps.len() == 1));
    }

    #[test]
    fn imp_19_a_train_shows_whether_it_climbs_or_descends_in_its_own_direction() {
        // Tras Valdepeñas, una rampa de 3,5 ‰ que baja hacia Sevilla y sube hacia Madrid.
        let climb = |line: &Arc<Line>, track: Track, canton: usize| {
            let sim = Simulation::new(Arc::clone(line), start(), Options::default())
                .operator(OperatorCommand::Insert {
                    track,
                    canton: CantonId(canton),
                    kind: TrainKind::Coal,
                })
                .run(5.0);
            let p = view(&sim, line);
            p.trains[0].sim.as_ref().and_then(|s| s.climb)
        };
        let line = shared_line();
        let canton = line
            .cantons()
            .iter()
            .position(|c| c.start > 226_000.0)
            .expect("hay un cantón tras Valdepeñas");
        assert_eq!(climb(&line, Track::V1, canton), Some(Climb::Down));
        assert_eq!(climb(&line, Track::V2, canton), Some(Climb::Up));
        let flat = Arc::new(line.as_ref().clone().with_profile(Profile::default()));
        assert_eq!(climb(&flat, Track::V1, canton), None);
        assert_eq!(
            serde_json::to_string(&[Climb::Up, Climb::Down]).expect("serializa"),
            r#"["up","down"]"#
        );

        // La rampa de escenario cuenta igual que la del perfil.
        let line = Arc::new(Line::madrid_valencia().expect("línea válida"));
        let sim = Simulation::new(Arc::clone(&line), start(), Options::default())
            .operator(OperatorCommand::SetSlope {
                section: 0,
                slope: Slope::try_from(25).expect("una rampa que se puede elegir"),
            })
            .operator(OperatorCommand::Dispatch {
                track: Track::V1,
                kind: TrainKind::Ave103,
            })
            .run(5.0);
        let p = view(&sim, &line);
        let sim = p.trains[0].sim.as_ref().expect("con instrumentación");
        assert_eq!(sim.climb, Some(Climb::Up));
    }

    #[test]
    fn geo_12_the_panel_shows_the_altitude_only_where_the_line_has_it() {
        let valencia = Arc::new(Line::madrid_valencia().expect("línea válida"));
        [
            (shared_line(), Some("627 m"), Some("494 m")),
            (valencia, None, None),
        ]
        .into_iter()
        .for_each(|(line, from, to)| {
            let sim = Simulation::new(Arc::clone(&line), start(), Options::default());
            let p = view(&sim, &line);
            let row = &p.rows[0];
            assert_eq!(row.from.altitude.as_deref(), from, "{}", line.name);
            assert_eq!(row.to.altitude.as_deref(), to, "{}", line.name);
        });
    }

    #[test]
    fn imp_20_the_panel_places_the_stations_only_where_the_line_has_coordinates() {
        let places = |line: Arc<Line>| -> Vec<Option<MapPoint>> {
            let sim = Simulation::new(Arc::clone(&line), start(), Options::default());
            let rows = view(&sim, &line).rows;
            rows.iter().flat_map(|r| [r.from.map, r.to.map]).collect()
        };
        let sevilla = places(shared_line());
        let (madrid, last) = (sevilla[0], sevilla[sevilla.len() - 1]);
        let (madrid, last) = madrid.zip(last).expect("la línea tiene mapa");
        assert!(sevilla.iter().all(Option::is_some));
        assert!(
            last.east < madrid.east && last.south > madrid.south,
            "Sevilla, al suroeste"
        );
        let valencia = Arc::new(Line::madrid_valencia().expect("línea válida"));
        assert!(places(valencia).iter().all(Option::is_none));
    }

    #[test]
    fn etc_07_the_panel_offers_slopes_only_with_etcs_and_shows_the_chosen_one() {
        let pzb = shared_line();
        let sim = Simulation::new(Arc::clone(&pzb), start(), Options::default());
        assert!(!view(&sim, &pzb).settings.slopes_enabled);

        let line = Arc::new(Line::madrid_valencia().expect("línea válida"));
        let sim = Simulation::new(Arc::clone(&line), start(), Options::default()).operator(
            OperatorCommand::SetSlope {
                section: 2,
                slope: Slope::try_from(-25).expect("una rampa que se puede elegir"),
            },
        );
        let p = view(&sim, &line);
        assert!(p.settings.slopes_enabled);
        assert_eq!(
            p.rows
                .iter()
                .map(|r| r.slope.per_mille())
                .collect::<Vec<_>>(),
            [0, 0, -25, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(p.settings.slopes.len(), 13);
        assert_eq!(p.settings.slopes[0].text, "30 ‰: sube la vía 2, baja la 1");
        assert_eq!(p.settings.slopes[6].text, "Llana");
        assert_eq!(p.settings.slopes[12].text, "30 ‰: sube la vía 1, baja la 2");
        assert_eq!(
            serde_json::to_value(&p.rows[2]).expect("serializa")["slope"],
            -25
        );
    }

    #[test]
    fn the_header_and_the_tables_describe_the_line() {
        let line = shared_line();
        let sim = Simulation::new(Arc::clone(&line), start(), Options::default());
        let p = view(&sim, &line);
        assert_eq!(p.header.title, "Puesto de mando · Madrid – Sevilla");
        assert!(p.header.summary.starts_with(
            "Línea convencional · 571,1 km · 18 estaciones · 17 tramos · 228 cantones por vía"
        ));
        assert_eq!(p.header.utc, "05:00:00");
        assert_eq!(p.rows.len(), 17);
        assert_eq!(p.rows[0].groups.len(), 5);
        assert_eq!(p.rows[0].from.code, "MPA");
        assert_eq!(
            p.sections[0],
            SectionRow {
                name: String::from("MPA → ARJ"),
                km: String::from("48,7"),
                cantons: 19,
                standard: String::from("2,5"),
                last: String::from("3,7"),
                groups: String::from("4 + 4 + 4 + 4 + 3"),
            }
        );
        assert_eq!(p.types[0].to_vmax, "2 min 25 s");
        assert_eq!(p.types[5].start, "0,11");
        assert_eq!(
            p.loads
                .iter()
                .map(|l| (l.name.as_str(), l.wagons, l.limit))
                .collect::<Vec<_>>(),
            vec![
                ("cisternas", 25, "mantener 100 km/h"),
                ("contenedores", 36, "longitud 740 m"),
                ("carbón", 25, "mantener 100 km/h"),
                ("bobinas", 26, "mantener 100 km/h"),
                ("automóviles", 23, "longitud 740 m"),
            ]
        );
        assert_eq!(
            p.load_note,
            "Carga remolcada máxima de una Vectron AC (320 kN, 5600 kW) en 5 ‰: arrancar 2836 t, mantener 100 km/h 2303 t. Enganche de tornillo 450 kN: no limita con una sola locomotora. Longitud máxima del tren 740 m."
        );
        assert_eq!(
            p.indicators,
            Indicators {
                trains: 0,
                occupied: 0,
                hp0: 0,
                blocks: 0,
                radio_pending: 0
            }
        );
        assert_eq!(p.settings.kinds.len(), 8);
        assert_eq!(p.settings.grades[0].text, "2,5 ‰");
    }

    #[test]
    fn imp_17_a_canton_stays_occupied_while_the_drawn_train_is_on_it() {
        let line = shared_line();
        // El tercer cantón de cada vía, y los dos anteriores en el sentido de la marcha.
        [(Track::V1, [0, 1, 2]), (Track::V2, [227, 226, 225])]
            .into_iter()
            .for_each(|(track, [first, second, third])| {
                let tip = |p: &Panel, id: usize| tip(p, track, id);
                let sim = Simulation::new(Arc::clone(&line), start(), Options::default()).operator(
                    OperatorCommand::Dispatch {
                        track,
                        kind: TrainKind::Intercity,
                    },
                );
                let real = |s: &Simulation| s.ctc().tracks[track.index()].occupied[third];
                let sim = run_until(run_until(sim, real), |s| !real(s));

                let held = view(&sim, &line);
                assert!(tip(&held, third).occupied, "{track:?}: aún bajo la flecha");
                assert_eq!(tip(&held, third).labels, [held.trains[0].label.clone()]);
                assert_eq!(tip(&held, second).aspect, Some(Aspect::Hp0), "{track:?}");
                assert_eq!(tip(&held, first).aspect, Some(Aspect::Ks2), "{track:?}");
                assert_eq!(held.indicators.occupied, 2, "{track:?}: los dos cantones");

                let sim = run_until(sim, |s| !tip(&view(s, &line), third).occupied);
                let gone = view(&sim, &line);
                assert_eq!(tip(&gone, second).aspect, Some(Aspect::Ks2), "{track:?}");
                assert_eq!(gone.indicators.occupied, 1, "{track:?}");
            });
    }

    #[test]
    fn cells_show_occupation_signals_and_the_train_numbers() {
        let line = shared_line();
        let sim = Simulation::new(Arc::clone(&line), start(), Options::default())
            .operator(OperatorCommand::Insert {
                track: Track::V1,
                canton: CantonId(2),
                kind: TrainKind::Intercity,
            })
            .operator(OperatorCommand::ToggleBlock {
                track: Track::V2,
                canton: CantonId(10),
            })
            .run(1.0);
        let p = view(&sim, &line);
        let first = &p.rows[0].groups[0];
        assert_eq!(first.name, "MPA–ARJ G1");
        let v1 = &first.tracks[0];
        assert!(v1.occupied);
        assert_eq!(v1.owners, vec![101]);
        assert_eq!(v1.labels, vec![String::from("IC 101")]);
        assert_eq!(
            v1.signal.as_ref().map(|s| (s.protects, s.aspect)),
            Some((4, Aspect::Ks1))
        );
        let protecting = v1
            .marks
            .iter()
            .find(|m| m.protects == 2)
            .expect("señal intermedia");
        assert_eq!(protecting.aspect, Aspect::Hp0);
        assert_eq!(v1.cantons[2].labels, vec![String::from("IC 101")]);
        assert_eq!(
            (v1.cantons[2].offset, v1.cantons[2].width),
            (50.0, 25.0),
            "el tercero de cuatro cantones iguales"
        );
        assert_eq!(
            (v1.cantons[1].protects, v1.cantons[1].zs1),
            (Some(2), false)
        );
        assert_eq!(v1.cantons[1].signal, "Hp 0");
        assert_eq!(protecting.text, "señal de salida de MPA–ARJ C02: Hp 0");
        assert_eq!(protecting.offset, 50.0, "a 5 km de un grupo de 10 km");
        assert_eq!(p.log[0].time, "05:00:00", "hora UTC del emisor");
        assert_eq!(
            v1.tooltip.lines().take(4).collect::<Vec<_>>(),
            [
                "MPA–ARJ G1 · vía 1 · PK 0,0 – 10,0",
                "MPA–ARJ C01: libre · señal Ks 2",
                "MPA–ARJ C02: libre · señal Hp 0 · apartadero",
                "MPA–ARJ C03: ocupado (IC 101) · señal Ks 1",
            ]
        );
        let v2 = &p.rows[0].groups[2].tracks[1];
        assert!(v2.blocked);
        assert_eq!(
            v2.signal.as_ref().map(|s| s.protects),
            Some(7),
            "en vía 2, la salida del cantón más bajo"
        );
        assert_eq!(p.indicators.trains, 1);
        assert_eq!(p.indicators.blocks, 1);
        assert_eq!(p.indicators.hp0, 2);
        let train = &p.trains[0];
        assert_eq!(train.label, "IC 101");
        assert_eq!(train.kind, TrainKind::Intercity);
        assert_eq!(train.family, Family::Passenger);
        assert_eq!(train.canton, "MPA–ARJ C03");
        assert_eq!(train.mass, "604 t");
        let sim_layer = train.sim.as_ref().expect("hay instrumentación");
        assert_eq!(sim_layer.row, 0);
        // Entero dentro de C03, a 20 m de su entrada y con menos de 1 m más en el primer segundo.
        assert_eq!((sim_layer.group, sim_layer.canton), (0, 2));
        assert!(
            (sim_layer.progress - (309.5 + 20.0) / 2_500.0).abs() < 0.001,
            "{}",
            sim_layer.progress
        );
        assert!(!sim_layer.stale);
        assert_eq!(
            p.log.iter().map(|l| l.level).collect::<Vec<_>>(),
            vec![Level::Info, Level::Warning, Level::Info]
        );
    }

    #[test]
    fn trn_09_the_train_list_shows_the_arrival_in_madrid_time() {
        let line = shared_line();
        let sim = Simulation::new(Arc::clone(&line), start(), Options::default()).operator(
            OperatorCommand::Dispatch {
                track: Track::V2,
                kind: TrainKind::Intercity,
            },
        );
        let utc = trips(&line, &sim.ctc(), sim.world(), sim.now())
            .remove(0)
            .eta
            .and_then(|eta| eta.parse::<Timestamp>().ok())
            .expect("tiene ETA");
        let shown = view(&sim, &line).trains.remove(0).sim.map(|s| s.eta);
        // En diciembre Madrid va una hora por delante de UTC.
        let later = utc
            .checked_add(jiff::SignedDuration::from_hours(1))
            .expect("hora válida");
        assert_eq!(shown, Some(later.strftime("%H:%M").to_string()));
    }

    #[test]
    fn imp_13_each_train_names_the_one_chasing_it_on_its_track() {
        let line = shared_line();
        let sim = [
            (Track::V1, 10),
            (Track::V1, 30),
            (Track::V1, 20),
            (Track::V2, 100),
            (Track::V2, 110),
        ]
        .into_iter()
        .fold(
            Simulation::new(Arc::clone(&line), start(), Options::default()),
            |sim, (track, canton)| {
                sim.operator(OperatorCommand::Insert {
                    track,
                    canton: CantonId(canton),
                    kind: TrainKind::Regional,
                })
            },
        )
        .run(1.0);
        let chased: Vec<(String, String, String)> = view(&sim, &line)
            .trains
            .into_iter()
            .filter_map(|t| t.sim.map(|s| (t.label, s.follower, s.gap)))
            .collect();
        // En vía 1 van, de delante atrás, 103, 105 y 101; en vía 2, que baja, 102 y 104. Con el
        // que no tiene detrás no hay distancia.
        let expected = [
            ("RE 101", "—", "—"),
            ("RE 102", "RE 104", "24,9 km"),
            ("RE 103", "RE 105", "24,9 km"),
            ("RE 104", "—", "—"),
            ("RE 105", "RE 101", "26,1 km"),
        ]
        .map(|(train, follower, gap)| {
            (
                String::from(train),
                String::from(follower),
                String::from(gap),
            )
        });
        assert_eq!(chased, expected);
    }

    #[test]
    fn a_train_without_fresh_instrumentation_is_stale() {
        let line = shared_line();
        let sim = Simulation::new(Arc::clone(&line), start(), Options::default())
            .operator(OperatorCommand::Insert {
                track: Track::V2,
                canton: CantonId(200),
                kind: TrainKind::Regional,
            })
            .run(1.0);
        let later = sim
            .now()
            .checked_add(jiff::SignedDuration::from_secs(5))
            .expect("hora válida");
        let p = panel(
            &line,
            &sim.ctc(),
            sim.world(),
            sim.post(),
            later,
            TimeFactor::Ten,
            true,
        );
        let train = &p.trains[0];
        assert_eq!(train.mass, "150 t");
        assert!(train.sim.as_ref().is_some_and(|s| s.stale));
        assert!(p.header.paused);
        let sim = sim.operator(OperatorCommand::Radio {
            number: TrainNumber(102),
            order: Order::Stop,
        });
        assert_eq!(view(&sim, &line).indicators.radio_pending, 1);
    }

    #[test]
    fn imp_17_a_train_is_placed_by_how_far_its_head_is_into_its_canton() {
        let line = shared_line();
        // Los cantones de 2,5 km del primer tramo, de cuatro en cuatro.
        let at = |row, group, canton, progress| Placement {
            row,
            group,
            canton,
            progress,
        };
        [
            ("acaba de asomar", Track::V1, 5_000.0, at(0, 0, 2, 0.0)),
            ("a medio camino", Track::V1, 6_250.0, at(0, 0, 2, 0.5)),
            ("otro grupo", Track::V1, 11_250.0, at(0, 1, 4, 0.5)),
            (
                "vía 2, desde el otro extremo",
                Track::V2,
                7_000.0,
                at(0, 0, 2, 0.2),
            ),
            ("fuera de la línea", Track::V1, -1.0, Placement::default()),
        ]
        .into_iter()
        .for_each(|(case, track, head, expected)| {
            assert_eq!(placement(&line, track, head), expected, "{case}");
        });
    }

    #[test]
    fn imp_11_the_codes_of_the_panel_json() {
        let json = |value: serde_json::Value| value.to_string();
        [
            (
                serde_json::to_value(TrainKind::ALL),
                r#"["intercity","alvia","regional","tanks","containers","coal","coils","cars","avant","ave100","ave112","ave103","ave106","iryo","ouigo","ice3","ice4"]"#,
            ),
            (
                serde_json::to_value([Aspect::Hp0, Aspect::Ks2, Aspect::Ks1]),
                r#"["hp0","ks2","ks1"]"#,
            ),
            (
                serde_json::to_value([Level::Info, Level::Warning, Level::Error]),
                r#"["info","warning","error"]"#,
            ),
            (serde_json::to_value(Track::ALL), "[1,2]"),
            (
                serde_json::to_value(Grade::ALL),
                "[0.0,2.5,5.0,10.0,12.5,15.0]",
            ),
            (serde_json::to_value(TrafficInterval::ALL), "[10,20,30,60]"),
            (
                serde_json::to_value(TimeFactor::ALL),
                "[1.0,2.0,5.0,10.0,50.0]",
            ),
        ]
        .into_iter()
        .for_each(|(value, expected)| {
            assert_eq!(value.map(json).ok().as_deref(), Some(expected));
        });
        assert_eq!(meters(332.48), "332,5 m");
    }

    /// El cantón `id` de una vía tal como está en el cuadro.
    fn tip(p: &Panel, track: Track, id: usize) -> CantonTip {
        p.rows
            .iter()
            .flat_map(|r| &r.groups)
            .flat_map(|g| &g.tracks[track.index()].cantons)
            .find(|c| c.id == id)
            .cloned()
            .expect("el cantón está en el cuadro")
    }

    /// Avanza de segundo en segundo hasta que se cumple `done`.
    fn run_until(sim: Simulation, done: impl Fn(&Simulation) -> bool) -> Simulation {
        std::iter::successors(Some(sim), |s| Some(s.clone().run(1.0)))
            .take(600)
            .find(|s| done(s))
            .expect("llega en menos de 10 min")
    }

    #[test]
    fn geo_07_a_train_using_a_siding_does_not_occupy_the_canton_beside_it() {
        let line = shared_line();
        // El apartadero está en el cantón 20; el 19 es el anterior y el 21 el siguiente.
        let sim = Simulation::new(Arc::clone(&line), start(), Options::default())
            .operator(OperatorCommand::Insert {
                track: Track::V1,
                canton: CantonId(16),
                kind: TrainKind::Regional,
            })
            .operator(OperatorCommand::TakeSiding {
                number: TrainNumber(101),
            });
        let head_in = |s: &Simulation, c: usize| s.ctc().trains[0].head_canton == Some(CantonId(c));
        let beside = |p: &Panel| tip(p, Track::V1, 20);
        let drawn_aside = |p: &Panel| p.trains[0].sim.as_ref().is_some_and(|s| s.aside);

        let entering = run_until(sim, |s| head_in(s, 20));
        let inside = run_until(entering, |s| !beside(&view(s, &line)).occupied);
        let p = view(&inside, &line);
        assert!(drawn_aside(&p), "entero en el apartadero");
        assert_eq!(
            tip(&p, Track::V1, 19).aspect,
            Some(Aspect::Hp0),
            "protegida"
        );

        let leaving = inside.run(600.0).operator(OperatorCommand::LeaveSiding {
            number: TrainNumber(101),
        });
        let p = view(&leaving.clone().run(10.0), &line);
        assert!(drawn_aside(&p), "aún no ha llegado al desvío de salida");
        assert!(!beside(&p).occupied);
        assert!(!tip(&p, Track::V1, 21).occupied);
        assert_eq!(tip(&p, Track::V1, 19).aspect, Some(Aspect::Hp0), "entrada");
        assert_eq!(beside(&p).aspect, Some(Aspect::Hp0), "salida");

        let out = run_until(leaving, |s| head_in(s, 21));
        let p = view(&out.run(1.0), &line);
        assert!(!drawn_aside(&p), "ya en la vía general");
        assert!(tip(&p, Track::V1, 21).occupied);
        assert!(!beside(&p).occupied, "la cola tampoco la pisa");
    }

    #[test]
    fn geo_07_before_its_switch_a_train_heading_to_a_siding_is_on_the_main_track() {
        let line = shared_line();
        // VCA–ASJ C01, el cantón 48, mide 2,5 km: el desvío queda a más de 1 km de su entrada.
        let sim = Simulation::new(Arc::clone(&line), start(), Options::default())
            .operator(OperatorCommand::Insert {
                track: Track::V1,
                canton: CantonId(45),
                kind: TrainKind::Regional,
            })
            .operator(OperatorCommand::TakeSiding {
                number: TrainNumber(101),
            });
        let drawn_aside = |s: &Simulation| {
            view(s, &line).trains[0]
                .sim
                .as_ref()
                .is_some_and(|t| t.aside)
        };
        let occupied = |s: &Simulation| tip(&view(s, &line), Track::V1, 48).occupied;

        let entered = run_until(sim, |s| s.ctc().trains[0].head_canton == Some(CantonId(48)));
        let entered = entered.run(1.0);
        assert!(!drawn_aside(&entered), "aún por la vía general");
        assert!(occupied(&entered));

        let switching = run_until(entered, drawn_aside);
        assert!(occupied(&switching), "la cola aún no ha tomado el desvío");
        let inside = run_until(switching, |s| !occupied(s));
        assert!(drawn_aside(&inside));
    }

    #[test]
    fn geo_07_the_panel_draws_each_siding_at_the_end_of_its_canton() {
        let line = shared_line();
        let p = view(
            &Simulation::new(Arc::clone(&line), start(), Options::default()),
            &line,
        );
        let drawn = |row: usize, group: usize, track: Track| {
            p.rows[row].groups[group].tracks[track.index()]
                .siding
                .as_ref()
                .map(|s| (s.switch.round(), s.signal.round(), s.exit.round()))
        };
        // En LRC–SSJ, a escala: desvío, 888 m útiles, la señal y 200 m hasta el final de un
        // cantón de 3,7 km.
        assert_eq!(drawn(16, 3, Track::V2), Some((2558.0, 3500.0, 3700.0)));
        // En ARJ–VCA, ampliado como la flecha de los trenes, es más largo que su cantón de
        // 2,5 km: acaba donde él y empieza en el anterior.
        let (switch, signal, exit) = drawn(1, 0, Track::V1).expect("tiene apartadero");
        assert!(switch < 0.0 && signal > 0.0 && signal < exit, "{switch}");
        assert_eq!(exit, 2500.0);
        // Ninguno de los 34 se sale de su tramo.
        let mut count = 0;
        p.rows.iter().for_each(|row| {
            let from = row.groups.first().map_or(0.0, |g| g.start);
            let to = row.groups.last().map_or(0.0, |g| g.end);
            row.groups.iter().for_each(|g| {
                Track::ALL.into_iter().for_each(|track| {
                    let Some(s) = &g.tracks[track.index()].siding else {
                        return;
                    };
                    let entry = g.start + s.start / 100.0 * (g.end - g.start);
                    let switch = entry + track.direction() * s.switch;
                    assert!(switch >= from && switch <= to, "{}: {switch}", s.text);
                    count += 1;
                });
            });
        });
        assert_eq!(count, 34);
    }

    #[test]
    fn trn_10_the_panel_shows_where_a_train_is_set_aside() {
        let line = shared_line();
        let sim = Simulation::new(line.clone(), start(), Options::default())
            .operator(OperatorCommand::Insert {
                track: Track::V1,
                canton: CantonId(16),
                kind: TrainKind::Regional,
            })
            .operator(OperatorCommand::TakeSiding {
                number: TrainNumber(101),
            });
        let heading = view(&sim, &line);
        assert_eq!(
            heading.trains[0].siding.as_deref(),
            Some("va a apartarse en ARJ–VCA C02")
        );
        // La señal triangular del apartadero (TRN-12). Su cantón es el segundo de los seis del
        // grupo.
        let signal = |p: &Panel| p.rows[1].groups[0].tracks[0].siding.clone();
        let aspect = |p: &Panel| signal(p).and_then(|s| s.aspect);
        assert_eq!(aspect(&heading), Some(Aspect::Hp0));
        assert_eq!(
            signal(&heading).map(|s| s.text),
            Some(String::from("señal del apartadero de ARJ–VCA C02: Hp 0"))
        );
        assert_eq!(signal(&heading).map(|s| s.start.round()), Some(17.0));
        // En vía 2 se entra por el otro extremo del cantón y, libre, está apagada; un grupo sin
        // apartadero no la tiene.
        assert_eq!(
            heading.rows[1].groups[4].tracks[1]
                .siding
                .as_ref()
                .map(|s| (s.aspect, s.start.round())),
            Some((None, 66.0))
        );
        assert_eq!(heading.rows[1].groups[1].tracks[0].siding, None);
        let sim = sim.run(600.0);
        let p = view(&sim, &line);
        let train = &p.trains[0];
        assert_eq!(train.siding.as_deref(), Some("apartado en ARJ–VCA C02"));
        assert_eq!(train.canton, "");
        assert!(train.sim.as_ref().is_some_and(|s| s.aside));
        let cell = &p.rows[1].groups[0].tracks[0];
        assert!(!cell.occupied);
        assert!(
            cell.tooltip.contains("apartadero (RE 101)"),
            "{}",
            cell.tooltip
        );
        let sim = sim.operator(OperatorCommand::LeaveSiding {
            number: TrainNumber(101),
        });
        let leaving = view(&sim, &line);
        assert_eq!(aspect(&leaving), Some(Aspect::Ks2));
        assert_eq!(
            leaving.trains[0].siding.as_deref(),
            Some("sale de ARJ–VCA C02")
        );
        let p = view(&sim.run(300.0), &line);
        assert_eq!(p.trains[0].siding, None);
        assert_eq!(aspect(&p), None);
    }
}
