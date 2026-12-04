//! Los ejemplos de las respuestas del documento OpenAPI. Se construyen con los tipos y las
//! funciones que usa la API, así que no pueden quedarse atrás respecto a ellos.

use axum::http::StatusCode;
use escrutinio_contrato::{CandidacyTotal, Snapshots};

use crate::adapters::http::UNREADABLE;
use crate::adapters::problem::Problem;
use crate::domain::snapshot::{self, ProvinceTotals};

/// Ceuta con todas sus mesas escrutadas: los resultados del Congreso de 2023.
fn ceuta() -> ProvinceTotals {
    ProvinceTotals {
        province: "51".to_owned(),
        stations: 96,
        rejected: 0,
        census: 60_335,
        voters: 33_585,
        blank: 328,
        invalid: 352,
        seconds_since_last: Some(60),
        votes: [
            (5, "PP", 12_887),
            (2, "PSOE", 11_299),
            (6, "VOX", 7_742),
            (10, "SUMAR", 812),
            (8, "LB", 52),
            (1, "FO", 51),
            (9, "RECORTES CERO", 33),
            (3, "PUM+J", 29),
        ]
        .into_iter()
        .map(|(candidacy, acronym, votes)| CandidacyTotal {
            candidacy,
            acronym: acronym.to_owned(),
            votes,
        })
        .collect(),
    }
}

/// La respuesta 200 cuando solo ha llegado Ceuta. De las 52 circunscripciones deja dos, la primera
/// de la tabla, sin mesas, y Ceuta; el total es el de las 52.
pub fn snapshots() -> Snapshots {
    let full = snapshot::snapshots(vec![ceuta()]);
    Snapshots {
        provinces: full
            .provinces
            .into_iter()
            .enumerate()
            .filter(|(index, province)| *index == 0 || province.province == "51")
            .map(|(_, province)| province)
            .collect(),
        total: full.total,
    }
}

/// El error de `GET /snapshots` con ese código.
pub fn unreadable(status: StatusCode) -> Problem {
    Problem::new(status, UNREADABLE)
}

#[cfg(test)]
mod tests {
    use escrutinio_contrato::Pulse;

    use super::*;

    #[test]
    fn the_openapi_example_of_the_results_adds_up() {
        let example = snapshots();
        let found: Vec<_> = example
            .provinces
            .iter()
            .map(|p| (p.name.as_str(), p.stations, p.complete, p.pulse))
            .collect();
        assert_eq!(
            found,
            [
                (example.provinces[0].name.as_str(), 0, false, Pulse::NoData),
                ("Ceuta", 96, true, Pulse::Complete),
            ]
        );
        let ceuta = &example.provinces[1];
        let candidacies: u64 = ceuta.votes.iter().map(|v| v.votes).sum();
        assert_eq!(ceuta.voters, candidacies + ceuta.blank + ceuta.invalid);
        assert_eq!(ceuta.census, ceuta.electorate);
        assert_eq!(
            (example.total.stations, example.total.voters),
            (ceuta.stations, ceuta.voters)
        );
        assert!(!example.total.complete);
    }
}
