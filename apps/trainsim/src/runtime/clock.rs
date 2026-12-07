//! El reloj de la simulación (IMP-02, IMP-03, TMP-06): la hora simulada es
//! `t₀ + factor · (ahora − t₀)` sobre el reloj de tokio, así que en los tests la controlan
//! `tokio::time::pause` y `advance`. Al cambiar el factor o pausar, t₀ se reancla y la hora no
//! salta. Todos los actores comparten el mismo reloj.

use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use tokio::sync::watch;
use tokio::time::Instant;

/// Los factores de tiempo que se pueden elegir (×1 es tiempo real).
pub const FACTORS: [f64; 5] = [1.0, 2.0, 5.0, 10.0, 50.0];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    real: Instant,
    sim: Timestamp,
    factor: f64,
    paused: bool,
}

impl Anchor {
    fn speed(&self) -> f64 {
        if self.paused { 0.0 } else { self.factor }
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
pub fn clock(start: Timestamp, factor: f64) -> (ClockControl, Clock) {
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

    pub fn factor(&self) -> f64 {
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

    pub fn set_factor(&self, factor: f64) {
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

    #[tokio::test(start_paused = true)]
    async fn imp_02_simulated_time_runs_at_the_factor_and_never_jumps() {
        let (control, mut clock) = clock(start(), 1.0);
        tokio::time::advance(Duration::from_secs(10)).await;
        assert!((secs(&clock) - 10.0).abs() < 1e-6);
        control.set_factor(10.0);
        assert!((secs(&clock) - 10.0).abs() < 1e-6, "no salta al cambiar");
        assert_eq!(clock.factor(), 10.0);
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
        let (control, mut clock) = clock(start(), 1.0);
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
