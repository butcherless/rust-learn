//! Unidades: internamente metros, segundos y m/s; en pantalla km con un decimal y coma, y km/h.

/// Una distancia o un PK, en metros.
pub type Meters = f64;

/// Una velocidad, en m/s.
pub type Mps = f64;

/// La aceleración de la gravedad, en m/s².
pub const G: f64 = 9.81;

pub fn kmh(v: Mps) -> f64 {
    v * 3.6
}

pub fn mps(kmh: f64) -> Mps {
    kmh / 3.6
}

/// Un PK o una longitud en km con un decimal y coma decimal: `314,7`.
pub fn format_km(m: Meters) -> String {
    format!("{:.1}", m / 1000.0).replace('.', ",")
}

/// Una distancia corta en metros enteros, `523 m`, y desde 1 km en km con un decimal, `1,9 km`.
pub fn format_distance(m: Meters) -> String {
    if m.round() < 1000.0 {
        format!("{:.0} m", m.round())
    } else {
        format!("{} km", format_km(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_kilometres_with_one_decimal_and_a_comma() {
        [
            (0.0, "0,0"),
            (314_700.0, "314,7"),
            (571_100.0, "571,1"),
            (3_749.0, "3,7"),
        ]
        .into_iter()
        .for_each(|(m, text)| assert_eq!(format_km(m), text, "{m} m"));
    }

    #[test]
    fn formats_a_distance_in_metres_below_one_kilometre_and_in_km_above() {
        [
            (0.0, "0 m"),
            (523.4, "523 m"),
            (999.4, "999 m"),
            (999.6, "1,0 km"),
            (1_919.3, "1,9 km"),
            (12_345.0, "12,3 km"),
        ]
        .into_iter()
        .for_each(|(m, text)| assert_eq!(format_distance(m), text, "{m} m"));
    }

    #[test]
    fn converts_between_kmh_and_mps() {
        assert!((kmh(mps(160.0)) - 160.0).abs() < 1e-9);
        assert!((mps(36.0) - 10.0).abs() < 1e-9);
    }
}
