//! Las señales como estado en la vía (COM-04): el enclavamiento las escribe y los trenes las ven
//! a distancia de visibilidad (COM-05) o al cruzar sus imanes (COM-06).

use std::fmt;

use serde::Serialize;

use super::line::{CantonId, Track};
use super::slope::{Slope, Slopes};

/// El aspecto de una señal Ks; en el JSON, `hp0`, `ks2` o `ks1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Aspect {
    /// Parada.
    Hp0,
    /// Anuncio de parada: la siguiente señal está en Hp 0.
    Ks2,
    /// Vía libre: la siguiente señal no está en Hp 0.
    Ks1,
}

/// Como se lee en el panel: `Hp 0`, `Ks 2`, `Ks 1`.
impl fmt::Display for Aspect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Aspect::Hp0 => "Hp 0",
            Aspect::Ks2 => "Ks 2",
            Aspect::Ks1 => "Ks 1",
        })
    }
}

/// Lo que muestra una señal: su aspecto y si tiene la Zs 1 encendida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalState {
    pub aspect: Aspect,
    pub zs1: bool,
}

/// Lo que el maquinista sabe de la siguiente señal antes de verla (COM-05).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Announcement {
    /// Tras un Ks 2 o un Hp 0, o sin ninguna señal anterior: la siguiente está en Hp 0.
    Hp0,
    /// Tras un Ks 1: la siguiente no está en Hp 0, pero puede estar en Ks 2.
    NotHp0,
}

impl Announcement {
    /// Lo que anuncia una señal cuando la siguiente muestra `next`.
    pub fn of(next: Aspect) -> Announcement {
        match next {
            Aspect::Hp0 => Announcement::Hp0,
            Aspect::Ks2 | Aspect::Ks1 => Announcement::NotHp0,
        }
    }
}

/// Una señal apagada vale Hp 0, sin Zs 1, con los imanes activos (COM-04).
pub const DARK: SignalState = SignalState {
    aspect: Aspect::Hp0,
    zs1: false,
};

/// El estado de todas las señales de la línea, por vía y por cantón protegido.
#[derive(Clone, Debug, PartialEq)]
pub struct Trackside {
    tracks: [Vec<SignalState>; 2],
    slopes: Slopes,
}

impl Trackside {
    pub fn new(tracks: [Vec<SignalState>; 2]) -> Trackside {
        Trackside {
            tracks,
            slopes: Slopes::default(),
        }
    }

    /// La misma vía con las rampas que ha elegido el operador (ETC-07).
    pub fn with_slopes(self, slopes: Slopes) -> Trackside {
        Trackside { slopes, ..self }
    }

    /// La rampa del tramo `section`.
    pub fn slope(&self, section: usize) -> Slope {
        self.slopes.get(section)
    }

    /// La vía sin enclavamiento: todas las señales apagadas.
    pub fn dark() -> Trackside {
        Trackside::new([Vec::new(), Vec::new()])
    }

    /// Lo que muestra la señal que protege `protects`; apagada si el enclavamiento no la escribe.
    pub fn signal(&self, track: Track, protects: CantonId) -> SignalState {
        self.tracks[track.index()]
            .get(protects.0)
            .copied()
            .unwrap_or(DARK)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn com_04_a_dark_signal_shows_hp0_without_zs1() {
        let dark = Trackside::dark();
        assert_eq!(dark.signal(Track::V1, CantonId(3)), DARK);
        let lit = Trackside::new([
            vec![SignalState {
                aspect: Aspect::Ks1,
                zs1: false,
            }],
            vec![],
        ]);
        assert_eq!(lit.signal(Track::V1, CantonId(0)).aspect, Aspect::Ks1);
        assert_eq!(lit.signal(Track::V2, CantonId(0)), DARK);
        assert_eq!(
            [Aspect::Hp0, Aspect::Ks2, Aspect::Ks1].map(|a| a.to_string()),
            ["Hp 0", "Ks 2", "Ks 1"]
        );
    }
}
