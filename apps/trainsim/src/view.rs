//! El panel del puesto de mando (especificación, d; IMP-11): todo lo que se ve, calculado en
//! Rust para que el JavaScript solo pinte. [`panel`] lo construye con lo que publica cada actor:
//! lo que el CTC sabe (cantones, señales, describidor) y, aparte, la capa de simulador (posición
//! a escala, velocidad, PZB y estado), que la web puede ocultar.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::Serialize;

use crate::domain::interlocking::{CtcState, CtcTrack};
use crate::domain::line::{CantonId, Line, STANDARD_CANTON, Track};
use crate::domain::log::Level;
use crate::domain::post::{Post, TRAFFIC_INTERVALS, format_grade};
use crate::domain::rolling_stock::{
    Body, GRADES, MAX_TRAIN_LENGTH, Traction, TrainKind, VECTRON_FORCE_N, VECTRON_MASS_T,
    VECTRON_POWER_W, WagonLimit, acceleration, consist, time_to_vmax, trailing_load, wagon_count,
};
use crate::domain::signals::Aspect;
use crate::domain::train_id::label;
use crate::domain::units::{format_km, kmh};
use crate::domain::world::World;
use crate::runtime::clock::FACTORS;

/// La edad a partir de la cual un tren se dibuja atenuado, en s (especificación, d).
pub const STALE_S: f64 = 3.0;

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
    pub factor: f64,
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
}

/// Una fila del cuadro: un tramo.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub from: StationRef,
    pub to: StationRef,
    pub start: f64,
    pub end: f64,
    pub groups: Vec<Group>,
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

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SignalMark {
    /// El cantón que protege: es lo que se envía para autorizar el rebase.
    pub protects: usize,
    pub position: f64,
    /// Dónde cae en su grupo, en % de su longitud desde el PK más bajo.
    pub offset: f64,
    pub aspect: &'static str,
    pub zs1: bool,
    pub name: String,
    /// Lo que se lee al pasar por encima: `señal de salida de …: Hp 0 + Zs 1`.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CantonTip {
    pub id: usize,
    pub name: String,
    pub start: String,
    pub end: String,
    pub occupied: bool,
    pub blocked: bool,
    pub labels: Vec<String>,
    /// El aspecto de su señal de salida, si la tiene.
    pub aspect: Option<&'static str>,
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
    pub kind: &'static str,
    pub track: u8,
    /// El cantón de su cabeza según el describidor: lo que sabe el CTC.
    pub canton: String,
    pub composition: String,
    pub length: String,
    pub mass: String,
    /// La capa de simulador: vacía si aún no hay instrumentación.
    pub sim: Option<TrainSim>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrainSim {
    pub head: f64,
    pub tail: f64,
    pub pk: String,
    pub row: usize,
    pub kmh: f64,
    pub pzb: String,
    pub status: String,
    pub age: f64,
    pub stale: bool,
    /// El rectángulo a escala en su fila: borde izquierdo y ancho en % del tramo.
    pub left: f64,
    pub width: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SectionRow {
    pub name: String,
    pub km: String,
    pub cantons: usize,
    pub standard: String,
    pub last: String,
    pub groups: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TypeRow {
    pub name: &'static str,
    pub zugart: &'static str,
    pub length: String,
    pub start: String,
    pub brake: String,
    pub to_vmax: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoadRow {
    pub name: String,
    pub wagons: u32,
    pub towed: String,
    pub length: String,
    pub limit: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KindRef {
    pub code: &'static str,
    pub name: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Settings {
    pub grade: f64,
    pub grades: Vec<GradeRef>,
    pub traffic: bool,
    pub minutes: i64,
    pub intervals: Vec<i64>,
    pub factors: Vec<f64>,
    pub kinds: Vec<KindRef>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GradeRef {
    pub value: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LogRow {
    pub time: String,
    pub level: &'static str,
    pub text: String,
}

/// El código de un tipo en el JSON.
pub fn kind_code(kind: TrainKind) -> &'static str {
    match kind {
        TrainKind::Intercity => "intercity",
        TrainKind::Alvia => "alvia",
        TrainKind::Regional => "regional",
        TrainKind::Tanks => "tanks",
        TrainKind::Containers => "containers",
        TrainKind::Coal => "coal",
        TrainKind::Coils => "coils",
    }
}

pub fn kind_from_code(code: &str) -> Option<TrainKind> {
    TrainKind::ALL.into_iter().find(|&k| kind_code(k) == code)
}

fn aspect_code(aspect: Aspect) -> &'static str {
    match aspect {
        Aspect::Hp0 => "hp0",
        Aspect::Ks2 => "ks2",
        Aspect::Ks1 => "ks1",
    }
}

/// El aspecto que se ve, con el Zs 1 si está encendido: `Hp 0 + Zs 1`.
fn aspect_text(ctc: &CtcTrack, protects: CantonId) -> String {
    let aspect = ctc.aspects[protects.0].code();
    if ctc.zs1[protects.0] {
        format!("{aspect} + Zs 1")
    } else {
        aspect.to_string()
    }
}

fn level_code(level: Level) -> &'static str {
    match level {
        Level::Info => "info",
        Level::Warning => "warning",
        Level::Error => "error",
    }
}

/// Una longitud en metros con un decimal y coma: `309,5 m`.
fn meters(m: f64) -> String {
    format!("{m:.1} m").replace('.', ",")
}

/// Una duración: `2 min 06 s`.
fn duration(seconds: f64) -> String {
    let total = seconds.round() as u64;
    format!("{} min {:02} s", total / 60, total % 60)
}

fn decimals(value: f64) -> String {
    format!("{value:.2}").replace('.', ",")
}

/// La hora en UTC y en Madrid, `HH:MM:SS`; Madrid queda en blanco si no hay base de husos.
fn clock_texts(now: Timestamp) -> (String, String) {
    let utc = now.strftime("%H:%M:%S").to_string();
    let madrid = now
        .in_tz("Europe/Madrid")
        .map(|z| z.strftime("%H:%M:%S").to_string())
        .unwrap_or_default();
    (utc, madrid)
}

fn station_ref(line: &Line, index: usize) -> StationRef {
    line.stations().get(index).map_or(
        StationRef {
            code: "?",
            name: "?",
            pk: String::new(),
        },
        |s| StationRef {
            code: s.code,
            name: s.name,
            pk: format_km(s.pk),
        },
    )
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
            offset: if end > start {
                ((s.position - start) / (end - start) * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            },
            aspect: aspect_code(ctc.aspects[s.protects.0]),
            zs1: ctc.zs1[s.protects.0],
            text: format!("{name}: {}", aspect_text(ctc, s.protects)),
            name,
        }
    })
}

fn cell(
    line: &Line,
    track: Track,
    ctc: &CtcTrack,
    (group, cantons): (&str, std::ops::Range<usize>),
    labels: &BTreeMap<u32, String>,
) -> Cell {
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
                name: line.canton_name(canton.id),
                start: format_km(canton.start),
                end: format_km(canton.end),
                occupied: ctc.occupied[canton.id.0],
                blocked: ctc.blocked[canton.id.0],
                labels: ctc.owners[canton.id.0]
                    .iter()
                    .map(|n| label_of(n.0))
                    .collect(),
                aspect: line
                    .exit_signal(track, canton.id)
                    .map(|s| aspect_code(ctc.aspects[s.protects.0])),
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
        format!("{}: {state}{trains} · señal {}", c.name, c.signal)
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

fn rows(line: &Line, ctc: &CtcState, labels: &BTreeMap<u32, String>) -> Vec<Row> {
    line.sections()
        .iter()
        .map(|section| {
            let (start, end) = (
                line.stations().get(section.from).map_or(0.0, |s| s.pk),
                line.stations().get(section.from + 1).map_or(0.0, |s| s.pk),
            );
            Row {
                from: station_ref(line, section.from),
                to: station_ref(line, section.from + 1),
                start,
                end,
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
                                    &ctc.tracks[track.index()],
                                    (&line.group_name(section.from, g), range.clone()),
                                    labels,
                                )
                            }),
                        }
                    })
                    .collect(),
            }
        })
        .collect()
}

fn trains(line: &Line, ctc: &CtcState, world: &World, now: Timestamp) -> Vec<TrainRow> {
    ctc.trains
        .iter()
        .map(|t| {
            let record = &t.record;
            let sim = world.body(record.number).map(|(body, at)| {
                let age = now.duration_since(at).as_secs_f64().max(0.0);
                let row = line
                    .canton_at(body.track, body.head)
                    .and_then(|c| line.canton(c))
                    .map_or(0, |c| c.section);
                let (start, end) = (
                    line.stations().get(row).map_or(0.0, |s| s.pk),
                    line.stations().get(row + 1).map_or(0.0, |s| s.pk),
                );
                let percent = |m: f64| {
                    if end > start {
                        ((m - start) / (end - start) * 100.0).clamp(0.0, 100.0)
                    } else {
                        0.0
                    }
                };
                let (low, high) = (body.head.min(body.tail), body.head.max(body.tail));
                TrainSim {
                    head: body.head,
                    tail: body.tail,
                    pk: format_km(body.head),
                    row,
                    kmh: kmh(body.v).round(),
                    pzb: body.pzb.clone(),
                    status: body.status.text(body.v == 0.0),
                    age: (age * 10.0).round() / 10.0,
                    stale: age > STALE_S,
                    left: percent(low),
                    width: percent(high) - percent(low),
                }
            });
            TrainRow {
                number: record.number.0,
                label: record.label(),
                kind: kind_code(record.kind),
                track: record.track.number(),
                canton: t
                    .head_canton
                    .map_or_else(String::new, |c| line.canton_name(c)),
                composition: record.consist.description.clone(),
                length: meters(record.consist.length),
                mass: record
                    .consist
                    .mass_t
                    .map_or_else(|| String::from("—"), |m| format!("{m:.0} t")),
                sim,
            }
        })
        .collect()
}

fn sections(line: &Line) -> Vec<SectionRow> {
    line.sections()
        .iter()
        .map(|section| {
            let cantons = &line.cantons()[section.cantons.clone()];
            let km = cantons.iter().map(|c| c.length()).sum::<f64>();
            SectionRow {
                name: format!(
                    "{} → {}",
                    station_ref(line, section.from).code,
                    station_ref(line, section.from + 1).code
                ),
                km: format_km(km),
                cantons: cantons.len(),
                standard: format_km(STANDARD_CANTON),
                last: cantons
                    .last()
                    .map_or_else(String::new, |c| format_km(c.length())),
                groups: section
                    .groups
                    .iter()
                    .map(|g| g.len().to_string())
                    .collect::<Vec<_>>()
                    .join(" + "),
            }
        })
        .collect()
}

fn types(grade: f64) -> Vec<TypeRow> {
    TrainKind::ALL
        .into_iter()
        .map(|kind| {
            let spec = kind.spec();
            let c = consist(kind, grade);
            let start = match spec.traction {
                Traction::Passenger { a0, .. } => a0,
                Traction::Locomotive => acceleration(&spec, &c, 0.0),
            };
            TypeRow {
                name: spec.name,
                zugart: spec.zugart.letter(),
                length: meters(c.length),
                start: decimals(start),
                brake: decimals(spec.service_brake),
                to_vmax: time_to_vmax(&spec, &c).map_or_else(|| String::from("—"), duration),
            }
        })
        .collect()
}

fn loads(grade: f64) -> (Vec<LoadRow>, String) {
    let load = trailing_load(grade);
    let rows = TrainKind::ALL
        .into_iter()
        .filter_map(|kind| match kind.spec().body {
            Body::Wagons(wagon) => Some((kind, wagon)),
            Body::Fixed { .. } => None,
        })
        .map(|(kind, wagon)| {
            let (n, limit) = wagon_count(&wagon, grade);
            let c = consist(kind, grade);
            LoadRow {
                name: kind
                    .spec()
                    .name
                    .trim_start_matches("Mercancías ")
                    .to_string(),
                wagons: n,
                towed: format!("{:.0} t", f64::from(n) * wagon.mass_t),
                length: meters(c.length),
                limit: match limit {
                    WagonLimit::Length => "longitud 740 m",
                    WagonLimit::Load if load.starting_t < load.sustaining_t => "arrancar",
                    WagonLimit::Load => "mantener 100 km/h",
                },
            }
        })
        .collect();
    let note = format!(
        "Carga remolcada máxima de una Vectron AC ({:.0} kN, {:.0} kW) en {} ‰: arrancar {:.0} t, mantener 100 km/h {:.0} t. Enganche de tornillo 450 kN: no limita con una sola locomotora. Longitud máxima del tren {:.0} m.",
        VECTRON_FORCE_N / 1000.0,
        VECTRON_POWER_W / 1000.0,
        format_grade(grade),
        load.starting_t - VECTRON_MASS_T,
        load.sustaining_t - VECTRON_MASS_T,
        MAX_TRAIN_LENGTH
    );
    (rows, note)
}

/// El panel completo en un instante.
pub fn panel(
    line: &Line,
    ctc: &CtcState,
    world: &World,
    post: &Post,
    now: Timestamp,
    factor: f64,
    paused: bool,
) -> Panel {
    let labels: BTreeMap<u32, String> = ctc
        .trains
        .iter()
        .map(|t| (t.record.number.0, label(t.record.kind, t.record.number)))
        .collect();
    let (utc, madrid) = clock_texts(now);
    let (loads, load_note) = loads(post.grade);
    let hp0 = Track::ALL
        .into_iter()
        .map(|track| {
            line.cantons()
                .iter()
                .filter(|c| line.signal(track, c.id).is_some())
                .filter(|c| ctc.tracks[track.index()].aspects[c.id.0] == Aspect::Hp0)
                .count()
        })
        .sum();
    Panel {
        header: Header {
            title: format!("Puesto de mando · {}", line.name),
            summary: format!(
                "Línea convencional · {} km · {} estaciones · {} tramos · {} cantones por vía · doble vía con circulación a derechas · señales Ks (código alemán) · PZB 90",
                format_km(line.length()),
                line.stations().len(),
                line.sections().len(),
                line.cantons().len()
            ),
            utc,
            madrid,
            factor,
            paused,
        },
        indicators: Indicators {
            trains: ctc.trains.len(),
            occupied: ctc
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
        rows: rows(line, ctc, &labels),
        trains: trains(line, ctc, world, now),
        sections: sections(line),
        types: types(post.grade),
        loads,
        load_note,
        settings: Settings {
            grade: post.grade,
            grades: GRADES
                .iter()
                .map(|&g| GradeRef {
                    value: g,
                    text: format!("{} ‰", format_grade(g)),
                })
                .collect(),
            traffic: post.traffic.enabled,
            minutes: post.traffic.minutes,
            intervals: TRAFFIC_INTERVALS.to_vec(),
            factors: FACTORS.to_vec(),
            kinds: TrainKind::ALL
                .into_iter()
                .map(|k| KindRef {
                    code: kind_code(k),
                    name: k.spec().name,
                })
                .collect(),
        },
        log: post
            .log()
            .map(|e| LogRow {
                time: e.at.strftime("%H:%M:%S").to_string(),
                level: level_code(e.level),
                text: e.text.clone(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::post::OperatorCommand;
    use crate::domain::radio::Order;
    use crate::domain::train_id::TrainNumber;
    use crate::simulation::{Options, Simulation};
    use std::sync::Arc;

    fn start() -> Timestamp {
        "2026-12-07T05:00:00Z".parse().expect("hora válida")
    }

    fn line() -> Arc<Line> {
        Arc::new(Line::madrid_sevilla().expect("la línea de la especificación es válida"))
    }

    fn view(sim: &Simulation, line: &Line) -> Panel {
        panel(
            line,
            &sim.ctc(),
            sim.world(),
            sim.post(),
            sim.now(),
            1.0,
            false,
        )
    }

    #[test]
    fn the_header_and_the_tables_describe_the_line() {
        let line = line();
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
        assert_eq!(p.types[0].to_vmax, "2 min 06 s");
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
        assert_eq!(p.settings.kinds.len(), 7);
        assert_eq!(p.settings.grades[1].text, "2,5 ‰");
    }

    #[test]
    fn on_a_flat_grade_the_start_limits_the_load() {
        let (rows, note) = loads(0.0);
        assert!(rows.iter().any(|r| r.limit == "arrancar"), "{rows:?}");
        assert!(note.contains("en 0 ‰"));
    }

    #[test]
    fn cells_show_occupation_signals_and_the_train_numbers() {
        let line = line();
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
            Some((4, "ks1"))
        );
        let protecting = v1
            .marks
            .iter()
            .find(|m| m.protects == 2)
            .expect("señal intermedia");
        assert_eq!(protecting.aspect, "hp0");
        assert_eq!(v1.cantons[2].labels, vec![String::from("IC 101")]);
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
                "MPA–ARJ C02: libre · señal Hp 0",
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
        assert_eq!(train.kind, "intercity");
        assert_eq!(train.canton, "MPA–ARJ C03");
        assert_eq!(train.mass, "604 t");
        let sim_layer = train.sim.as_ref().expect("hay instrumentación");
        assert_eq!(sim_layer.row, 0);
        assert!((sim_layer.width - 309.5 / 48_700.0 * 100.0).abs() < 1e-9);
        // La cola, 20 m dentro de C03, se ha movido menos de 1 m en el primer segundo.
        assert!(
            (sim_layer.left - 5_020.0 / 48_700.0 * 100.0).abs() < 0.002,
            "{}",
            sim_layer.left
        );
        assert!(!sim_layer.stale);
        assert_eq!(
            p.log.iter().map(|l| l.level).collect::<Vec<_>>(),
            vec!["info", "warning", "info"]
        );
    }

    #[test]
    fn a_train_without_fresh_instrumentation_is_stale() {
        let line = line();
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
            10.0,
            true,
        );
        let train = &p.trains[0];
        assert_eq!(train.mass, "—");
        assert!(train.sim.as_ref().is_some_and(|s| s.stale));
        assert!(p.header.paused);
        let sim = sim.operator(OperatorCommand::Radio {
            number: TrainNumber(102),
            order: Order::Stop,
        });
        assert_eq!(view(&sim, &line).indicators.radio_pending, 1);
    }

    #[test]
    fn codes_round_trip() {
        TrainKind::ALL
            .into_iter()
            .for_each(|k| assert_eq!(kind_from_code(kind_code(k)), Some(k)));
        assert_eq!(kind_from_code("tren"), None);
        assert_eq!(
            [Level::Info, Level::Warning, Level::Error].map(level_code),
            ["info", "warning", "error"]
        );
        assert_eq!(duration(307.4), "5 min 07 s");
        assert_eq!(meters(332.48), "332,5 m");
        assert_eq!(station_ref(&line(), 99).code, "?");
    }
}
