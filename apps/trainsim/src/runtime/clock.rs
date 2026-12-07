//! El reloj de la simulación (IMP-02, IMP-03, TMP-06): la hora simulada es
//! `t₀ + factor · (ahora − t₀)` sobre el reloj de tokio, así que en los tests la controlan
//! `tokio::time::pause` y `advance`. Al cambiar el factor o pausar, t₀ se reancla y la hora no
//! salta. Todos los actores comparten el mismo reloj.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::watch;
use tokio::time::Instant;

/// El factor de tiempo que se puede elegir (TMP-06); ×1 es tiempo real. En el JSON y en la línea
/// de órdenes, su número.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(into = "f64", try_from = "f64")]
pub enum TimeFactor {
    #[default]
    One,
    Two,
    Five,
    Ten,
    Fifty,
}

impl TimeFactor {
    pub const ALL: [TimeFactor; 5] = [
        TimeFactor::One,
        TimeFactor::Two,
        TimeFactor::Five,
        TimeFactor::Ten,
        TimeFactor::Fifty,
    ];

    pub fn value(self) -> f64 {
        match self {
            TimeFactor::One => 1.0,
            TimeFactor::Two => 2.0,
            TimeFactor::Five => 5.0,
            TimeFactor::Ten => 10.0,
            TimeFactor::Fifty => 50.0,
        }
    }
}

/// Un factor que no está entre los que se pueden elegir.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("el factor de tiempo «{0}» no es 1, 2, 5, 10 ni 50")]
pub struct UnknownFactor(pub String);

impl TryFrom<f64> for TimeFactor {
    type Error = UnknownFactor;

    fn try_from(value: f64) -> Result<TimeFactor, UnknownFactor> {
        TimeFactor::ALL
            .into_iter()
            .find(|f| f.value() == value)
            .ok_or_else(|| UnknownFactor(value.to_string()))
    }
}

impl From<TimeFactor> for f64 {
    fn from(factor: TimeFactor) -> f64 {
        factor.value()
    }
}

/// Lee el número de la línea de órdenes: `10`.
impl FromStr for TimeFactor {
    type Err = UnknownFactor;

    fn from_str(text: &str) -> Result<TimeFactor, UnknownFactor> {
        text.parse::<f64>()
            .ok()
            .and_then(|value| TimeFactor::try_from(value).ok())
            .ok_or_else(|| UnknownFactor(text.to_string()))
    }
}

/// `×10`.
impl fmt::Display for TimeFactor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "×{}", self.value())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    real: Instant,
    sim: Timestamp,
    factor: TimeFactor,
    paused: bool,
}

impl Anchor {
    fn speed(&self) -> f64 {
        if self.paused {
            0.0
        } else {
            self.factor.value()
        }
    }

    fn at(&self, real: Instant) -> Timestamp {
        let elapsed = real.saturating_duration_since(self.real).as_secs_f64() * self.speed();
        SignedDuration::try_from_secs_f64(elapsed)
            .ok()
            .and_then(|d| self.sim.checked_add(d).ok())
            .unwrap_or(self.sim)
    }
}

/// Lee la hora simulada y duerme en tiempo simulado.
#[derive(Clone, Debug)]
pub struct Clock {
    rx: watch::Receiver<Anchor>,
}

/// Cambia el factor de tiempo o pausa, para todos los relojes.
#[derive(Debug)]
pub struct ClockControl {
    tx: watch::Sender<Anchor>,
}

/// Un reloj que empieza en `start` con el factor `factor`.
pub fn clock(start: Timestamp, factor: TimeFactor) -> (ClockControl, Clock) {
    let (tx, rx) = watch::channel(Anchor {
        real: Instant::now(),
        sim: start,
        factor,
        paused: false,
    });
    (ClockControl { tx }, Clock { rx })
}

impl Clock {
    pub fn now(&self) -> Timestamp {
        self.rx.borrow().at(Instant::now())
    }

    pub fn factor(&self) -> TimeFactor {
        self.rx.borrow().factor
    }

    pub fn paused(&self) -> bool {
        self.rx.borrow().paused
    }

    /// Duerme `sim` de tiempo simulado, o hasta que cambie el factor; en pausa, hasta que se
    /// reanude. Quien llama vuelve a leer la hora al despertar.
    pub async fn sleep(&mut self, sim: Duration) {
        let anchor = *self.rx.borrow_and_update();
        let speed = anchor.speed();
        if speed <= 0.0 {
            if self.rx.changed().await.is_err() {
                tokio::time::sleep(sim).await;
            }
            return;
        }
        tokio::select! {
            () = tokio::time::sleep(sim.div_f64(speed)) => {}
            _ = self.rx.changed() => {}
        }
    }

    /// Duerme hasta la hora simulada `at`.
    pub async fn sleep_until(&mut self, at: Timestamp) {
        let left = at.duration_since(self.now()).as_secs_f64();
        if left > 0.0 {
            self.sleep(Duration::from_secs_f64(left)).await;
        }
    }
}

impl ClockControl {
    pub fn clock(&self) -> Clock {
        Clock {
            rx: self.tx.subscribe(),
        }
    }

    fn rebase(&self, change: impl FnOnce(&mut Anchor)) {
        self.tx.send_modify(|anchor| {
            let now = Instant::now();
            anchor.sim = anchor.at(now);
            anchor.real = now;
            change(anchor);
        });
    }

    pub fn set_factor(&self, factor: TimeFactor) {
        self.rebase(|anchor| anchor.factor = factor);
    }

    pub fn set_paused(&self, paused: bool) {
        self.rebase(|anchor| anchor.paused = paused);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Timestamp {
        "2026-12-07T05:00:00Z".parse().expect("hora válida")
    }

    fn secs(clock: &Clock) -> f64 {
        clock.now().duration_since(start()).as_secs_f64()
    }

    #[test]
    fn tmp_06_time_factors_parse_from_their_number() {
        TimeFactor::ALL.into_iter().for_each(|f| {
            assert_eq!(f.value().to_string().parse(), Ok(f), "{f:?}");
            assert_eq!(TimeFactor::try_from(f.value()), Ok(f), "{f:?}");
        });
        ["3", "diez", ""].into_iter().for_each(|text| {
            assert_eq!(
                text.parse::<TimeFactor>(),
                Err(UnknownFactor(text.to_string())),
                "{text}"
            );
        });
        assert_eq!(
            UnknownFactor(String::from("3")).to_string(),
            "el factor de tiempo «3» no es 1, 2, 5, 10 ni 50"
        );
        assert_eq!(TimeFactor::Fifty.to_string(), "×50");
    }

    #[tokio::test(start_paused = true)]
    async fn imp_02_simulated_time_runs_at_the_factor_and_never_jumps() {
        let (control, mut clock) = clock(start(), TimeFactor::One);
        tokio::time::advance(Duration::from_secs(10)).await;
        assert!((secs(&clock) - 10.0).abs() < 1e-6);
        control.set_factor(TimeFactor::Ten);
        assert!((secs(&clock) - 10.0).abs() < 1e-6, "no salta al cambiar");
        assert_eq!(clock.factor(), TimeFactor::Ten);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!((secs(&clock) - 20.0).abs() < 1e-6);
        control.set_paused(true);
        assert!(clock.paused());
        tokio::time::advance(Duration::from_secs(100)).await;
        assert!((secs(&clock) - 20.0).abs() < 1e-6, "en pausa no avanza");
        control.set_paused(false);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(
            (secs(&clock) - 30.0).abs() < 1e-6,
            "vuelve al factor anterior"
        );
        let mut other = control.clock();
        other.sleep(Duration::from_secs(5)).await;
        assert!((secs(&clock) - 35.0).abs() < 1e-3, "{}", secs(&clock));
        clock.sleep_until(clock.now()).await;
    }

    #[tokio::test(start_paused = true)]
    async fn imp_03_a_paused_sleeper_wakes_when_the_clock_resumes() {
        let (control, mut clock) = clock(start(), TimeFactor::One);
        control.set_paused(true);
        let sleeper = tokio::spawn(async move {
            clock.sleep(Duration::from_secs(1)).await;
            clock.now()
        });
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(!sleeper.is_finished());
        control.set_paused(false);
        let woke = sleeper.await.expect("la tarea termina");
        assert!(woke.duration_since(start()).as_secs_f64() < 1e-6);
        let mut orphan = control.clock();
        drop(control);
        orphan.sleep(Duration::from_millis(200)).await;
    }
}
