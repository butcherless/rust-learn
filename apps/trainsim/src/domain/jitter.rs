//! La dispersión de los temporizadores (TMP-10): los márgenes y [`between`], que sortea una
//! espera dentro de uno. [`stream`] da a cada emisor su propia secuencia a partir de la semilla.

use jiff::SignedDuration;

use super::rng::SplitMix64;

/// El margen `[mínimo, máximo)` de una espera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread {
    pub min: SignedDuration,
    pub max: SignedDuration,
}

/// El periodo del bucle de control de un tren, en tiempo simulado.
pub const TRAIN_LOOP: Spread = Spread {
    min: SignedDuration::from_millis(180),
    max: SignedDuration::from_millis(220),
};

/// El plazo para repetir una orden de radio sin acuse, en tiempo simulado (COM-08).
pub const RADIO_RETRY: Spread = Spread {
    min: SignedDuration::from_secs(10),
    max: SignedDuration::from_secs(13),
};

/// El periodo del panel de un navegador, en tiempo real.
pub const PANEL: Spread = Spread {
    min: SignedDuration::from_millis(225),
    max: SignedDuration::from_millis(275),
};

/// Lo que espera un navegador para reconectar, en tiempo real.
pub const RECONNECT: Spread = Spread {
    min: SignedDuration::from_secs(2),
    max: SignedDuration::from_secs(5),
};

/// La secuencia del emisor `id`: dos emisores con la misma semilla no comparten valores.
pub fn stream(seed: u64, id: u64) -> SplitMix64 {
    // Una pasada por el generador separa las semillas: sumar su constante solo desplazaría la
    // secuencia.
    let (_, mixed) = SplitMix64::new(id).next();
    SplitMix64::new(seed ^ mixed)
}

/// Una espera uniforme dentro del margen, y el generador avanzado.
pub fn between(rng: SplitMix64, spread: Spread) -> (SplitMix64, SignedDuration) {
    let (rng, unit) = rng.unit();
    let width = (spread.max - spread.min).as_secs_f64().max(0.0);
    let extra = SignedDuration::try_from_secs_f64(width * unit).unwrap_or(SignedDuration::ZERO);
    (rng, spread.min.saturating_add(extra))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Las primeras `n` esperas de una secuencia.
    fn waits(rng: SplitMix64, spread: Spread, n: usize) -> Vec<SignedDuration> {
        std::iter::successors(Some(between(rng, spread)), |(rng, _)| {
            Some(between(*rng, spread))
        })
        .take(n)
        .map(|(_, wait)| wait)
        .collect()
    }

    #[test]
    fn tmp_10_the_waits_stay_inside_their_spread_and_fill_it() {
        [
            ("tren", TRAIN_LOOP),
            ("radio", RADIO_RETRY),
            ("panel", PANEL),
            ("reconexión", RECONNECT),
        ]
        .into_iter()
        .for_each(|(name, spread)| {
            let waits = waits(stream(7, 1), spread, 1_000);
            assert!(
                waits.iter().all(|&w| w >= spread.min && w < spread.max),
                "{name}"
            );
            let tenth = (spread.max - spread.min) / 10;
            assert!(waits.iter().any(|&w| w < spread.min + tenth), "{name}");
            assert!(waits.iter().any(|&w| w >= spread.max - tenth), "{name}");
        });
    }

    #[test]
    fn tmp_10_each_sender_has_its_own_reproducible_sequence() {
        let first = waits(stream(7, 101), TRAIN_LOOP, 20);
        assert_eq!(first, waits(stream(7, 101), TRAIN_LOOP, 20));
        assert_ne!(first, waits(stream(7, 103), TRAIN_LOOP, 20));
        assert_ne!(first, waits(stream(8, 101), TRAIN_LOOP, 20));
    }
}
