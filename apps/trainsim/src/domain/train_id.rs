//! La numeración de los trenes (TRN-01): ida impares desde 101, vuelta pares desde 102, de 2 en 2.
//! El identificador que ve el operador es el prefijo del tipo y el número: `IC 103`.

use std::collections::VecDeque;
use std::fmt;

use serde::{Deserialize, Serialize};

use super::line::Track;
use super::rolling_stock::TrainKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TrainNumber(pub u32);

impl TrainNumber {
    /// El primer número de cada vía.
    pub fn first(track: Track) -> TrainNumber {
        match track {
            Track::V1 => TrainNumber(101),
            Track::V2 => TrainNumber(102),
        }
    }

    /// El siguiente número de la misma vía.
    pub fn following(self) -> TrainNumber {
        TrainNumber(self.0 + 2)
    }
}

impl fmt::Display for TrainNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Cuántos trenes terminados se recuerdan (IMP-16).
pub const DEPARTED_KEPT: usize = 64;

/// Anota que `number` ha terminado y devuelve el que deja de recordarse, si ya no cabe.
pub fn remember_departed(
    departed: &mut VecDeque<TrainNumber>,
    number: TrainNumber,
) -> Option<TrainNumber> {
    departed.push_back(number);
    if departed.len() > DEPARTED_KEPT {
        departed.pop_front()
    } else {
        None
    }
}

/// El identificador completo de un tren: `CAR 105`.
pub fn label(kind: TrainKind, number: TrainNumber) -> String {
    format!("{} {number}", kind.spec().prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trn_01_odd_numbers_go_down_and_even_numbers_come_back() {
        assert_eq!(TrainNumber::first(Track::V1), TrainNumber(101));
        assert_eq!(TrainNumber::first(Track::V2).following(), TrainNumber(104));
        assert_eq!(label(TrainKind::Coal, TrainNumber(105)), "CAR 105");
    }
}
