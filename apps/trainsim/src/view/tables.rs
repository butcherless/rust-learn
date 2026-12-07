//! Las tablas de debajo del cuadro (especificación, d): los tramos con sus cantones y grupos,
//! los tipos de tren y la carga de los mercancías con la pendiente vigente (TRN-04).

use serde::Serialize;

use super::meters;
use crate::domain::line::{Line, STANDARD_CANTON};
use crate::domain::rolling_stock::{
    Body, Grade, MAX_TRAIN_LENGTH, Traction, TrainKind, VECTRON_FORCE_N, VECTRON_MASS_T,
    VECTRON_POWER_W, WagonLimit, acceleration, consist, time_to_vmax, trailing_load, wagon_count,
};
use crate::domain::units::format_km;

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
    pub zugart: String,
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

/// Una duración: `2 min 06 s`.
fn duration(seconds: f64) -> String {
    let total = seconds.round() as u64;
    format!("{} min {:02} s", total / 60, total % 60)
}

fn decimals(value: f64) -> String {
    format!("{value:.2}").replace('.', ",")
}

pub(super) fn sections(line: &Line) -> Vec<SectionRow> {
    line.sections()
        .iter()
        .filter_map(|section| {
            let (from, to) = line.section_stations(section.from)?;
            let cantons = &line.cantons()[section.cantons.clone()];
            let km = cantons.iter().map(|c| c.length()).sum::<f64>();
            Some(SectionRow {
                name: format!("{} → {}", from.code, to.code),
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
            })
        })
        .collect()
}

pub(super) fn types(grade: Grade) -> Vec<TypeRow> {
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
                zugart: spec.zugart.to_string(),
                length: meters(c.length),
                start: decimals(start),
                brake: decimals(spec.service_brake),
                to_vmax: time_to_vmax(&spec, &c).map_or_else(|| String::from("—"), duration),
            }
        })
        .collect()
}

pub(super) fn loads(grade: Grade) -> (Vec<LoadRow>, String) {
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
        "Carga remolcada máxima de una Vectron AC ({:.0} kN, {:.0} kW) en {}: arrancar {:.0} t, mantener 100 km/h {:.0} t. Enganche de tornillo 450 kN: no limita con una sola locomotora. Longitud máxima del tren {:.0} m.",
        VECTRON_FORCE_N / 1000.0,
        VECTRON_POWER_W / 1000.0,
        grade,
        load.starting_t - VECTRON_MASS_T,
        load.sustaining_t - VECTRON_MASS_T,
        MAX_TRAIN_LENGTH
    );
    (rows, note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_a_flat_grade_the_start_limits_the_load() {
        let (rows, note) = loads(Grade::Flat);
        assert!(rows.iter().any(|r| r.limit == "arrancar"), "{rows:?}");
        assert!(note.contains("en 0 ‰"));
    }

    #[test]
    fn durations_read_in_minutes_and_seconds() {
        assert_eq!(duration(307.4), "5 min 07 s");
        assert_eq!(decimals(0.456), "0,46");
    }
}
