//! La PZB 90 a bordo (PZB-01 a PZB-09): las influencias de los imanes, las vigilancias de 1000 y
//! 500 Hz, la restrictiva, la tecla de orden y la Zwangsbremsung.
//!
//! - [`Pzb::influence_1000`], [`Pzb::influence_500`] y [`Pzb::influence_2000`] son lo que pasa al
//!   cruzar un imán activo; el tren decide si lo está según el estado real de la señal (COM-06).
//! - [`Pzb::supervise`] avanza las vigilancias con el tiempo y la distancia de una iteración:
//!   tecla de vigilancia (PZB-02), fin o liberación de la de 1000 Hz (PZB-03), restrictiva
//!   (PZB-07), curvas superadas (PZB-06) y liberación tras 10 s detenido.
//! - [`Pzb::limit_kmh`] es la velocidad vigilada en cada momento.

use std::fmt;

use super::rolling_stock::Zugart;
use super::units::{Meters, Mps, kmh};

/// Plazo para pulsar la tecla de vigilancia tras una influencia de 1000 Hz (PZB-02).
pub const VIGILANCE_KEY_S: f64 = 4.0;
/// La vigilancia de 1000 Hz está activa 1250 m y es efectiva al menos 700 m (PZB-03).
pub const ACTIVE_1000: Meters = 1_250.0;
pub const EFFECTIVE_1000: Meters = 700.0;
/// El imán de 500 Hz está 250 m antes de la señal y su curva dura 153 m (PZB-04).
pub const MAGNET_500: Meters = 250.0;
pub const CURVE_500: Meters = 153.0;
/// La velocidad de conmutación y el tiempo por debajo de ella que activan la restrictiva
/// (PZB-07).
pub const SWITCH_KMH: f64 = 10.0;
pub const SWITCH_S: f64 = 15.0;
pub const RESTRICTIVE_1000_KMH: f64 = 45.0;
pub const RESTRICTIVE_500_KMH: f64 = 25.0;
/// Tiempo detenido antes de liberar una Zwangsbremsung de 1000 o 500 Hz (PZB-06).
pub const RELEASE_S: f64 = 10.0;
/// La velocidad vigilada tras la tecla de orden (PZB-08).
pub const BEFEHL_KMH: f64 = 40.0;
/// Por qué frenó la PZB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForcedCause {
    /// Superó la curva de 1000 Hz.
    Curve1000,
    /// Superó la curva de 500 Hz.
    Curve500,
    /// Rebasó una señal en Hp 0 sin Zs 1 (PZB-05).
    Magnet2000,
    /// No pulsó la tecla de vigilancia a tiempo (PZB-02).
    Vigilance,
    /// Superó los 40 km/h de la tecla de orden (PZB-08).
    Befehl,
    /// Superó la velocidad máxima de su Zugart (PZB-09).
    MaxSpeed,
    /// Superó la curva de frenado de urgencia del ETCS 2 (ETC-04).
    EtcsSpeed,
    /// Rebasó el final de su autorización de movimiento (ETC-05).
    EtcsAuthority,
}

impl ForcedCause {
    /// Si solo se libera con una orden escrita, tras detenerse: rebasar un Hp 0 (PZB-05) o el
    /// final de la autorización (ETC-05).
    pub fn needs_order(self) -> bool {
        match self {
            ForcedCause::Magnet2000 | ForcedCause::EtcsAuthority => true,
            ForcedCause::Curve1000
            | ForcedCause::Curve500
            | ForcedCause::Vigilance
            | ForcedCause::Befehl
            | ForcedCause::MaxSpeed
            | ForcedCause::EtcsSpeed => false,
        }
    }

    /// Cómo se llama el frenado: `Zwangsbremsung` en la PZB, el ETCS lo llama de urgencia.
    pub fn brake(self) -> &'static str {
        match self {
            ForcedCause::EtcsSpeed | ForcedCause::EtcsAuthority => "Frenado de emergencia",
            ForcedCause::Curve1000
            | ForcedCause::Curve500
            | ForcedCause::Magnet2000
            | ForcedCause::Vigilance
            | ForcedCause::Befehl
            | ForcedCause::MaxSpeed => "Zwangsbremsung",
        }
    }
}

/// La causa como se anota: `1000 Hz`, `falta de vigilancia`…
impl fmt::Display for ForcedCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ForcedCause::Curve1000 => "1000 Hz",
            ForcedCause::Curve500 => "500 Hz",
            ForcedCause::Magnet2000 => "2000 Hz",
            ForcedCause::Vigilance => "falta de vigilancia",
            ForcedCause::Befehl => "tecla de orden",
            ForcedCause::MaxSpeed => "velocidad máxima",
            ForcedCause::EtcsSpeed => "ETCS, exceso de velocidad",
            ForcedCause::EtcsAuthority => "ETCS, final de autorización rebasado",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor1000 {
    pub elapsed: f64,
    pub distance: Meters,
    pub acknowledged: bool,
    pub restrictive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor500 {
    pub distance: Meters,
    pub restrictive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Forced {
    pub cause: ForcedCause,
    pub stopped_for: f64,
}

/// Lo que pasa en una iteración de la PZB que el tren tiene que contar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PzbEvent {
    Forced {
        cause: ForcedCause,
        v_kmh: f64,
        limit_kmh: f64,
    },
    Released,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pzb {
    pub zugart: Zugart,
    pub m1000: Option<Monitor1000>,
    pub m500: Option<Monitor500>,
    pub befehl: bool,
    /// Segundos seguidos por debajo de la velocidad de conmutación con una vigilancia activa.
    pub slow_for: f64,
    pub forced: Option<Forced>,
}

impl Pzb {
    pub fn new(zugart: Zugart) -> Pzb {
        Pzb {
            zugart,
            m1000: None,
            m500: None,
            befehl: false,
            slow_for: 0.0,
            forced: None,
        }
    }

    /// La velocidad vigilada de 1000 Hz, en km/h: de `from` a `to` en `T` segundos y luego
    /// constante; 45 en restrictiva (PZB-01, PZB-07).
    pub fn limit_1000(&self) -> Option<f64> {
        let curve = self.zugart.curve_1000();
        self.m1000.map(|m| {
            if m.restrictive {
                RESTRICTIVE_1000_KMH
            } else if m.elapsed < curve.seconds {
                curve.from - (curve.from - curve.to) * m.elapsed / curve.seconds
            } else {
                curve.to
            }
        })
    }

    /// La velocidad vigilada de 500 Hz, en km/h: de `from` a `to` en 153 m y luego constante;
    /// 25 en restrictiva (PZB-04, PZB-07).
    pub fn limit_500(&self) -> Option<f64> {
        let curve = self.zugart.curve_500();
        self.m500.map(|m| {
            if m.restrictive {
                RESTRICTIVE_500_KMH
            } else if m.distance < CURVE_500 {
                curve.from - (curve.from - curve.to) * m.distance / CURVE_500
            } else {
                curve.to
            }
        })
    }

    /// La velocidad vigilada en este momento, en km/h, y qué la fija.
    pub fn limit(&self) -> (f64, ForcedCause) {
        [
            Some((self.zugart.vmax_kmh(), ForcedCause::MaxSpeed)),
            self.limit_1000().map(|l| (l, ForcedCause::Curve1000)),
            self.limit_500().map(|l| (l, ForcedCause::Curve500)),
            self.befehl.then_some((BEFEHL_KMH, ForcedCause::Befehl)),
        ]
        .into_iter()
        .flatten()
        .fold((f64::INFINITY, ForcedCause::MaxSpeed), |best, candidate| {
            if candidate.0 <= best.0 {
                candidate
            } else {
                best
            }
        })
    }

    pub fn limit_kmh(&self) -> f64 {
        self.limit().0
    }

    /// Hay una vigilancia de 1000 o 500 Hz en curso.
    pub fn monitoring(&self) -> bool {
        self.m1000.is_some() || self.m500.is_some()
    }

    /// Espera una orden escrita tras rebasar un Hp 0 (PZB-05).
    pub fn awaiting_order(&self) -> bool {
        self.forced.is_some_and(|f| f.cause.needs_order())
    }

    /// Imán de 1000 Hz activo: empieza una vigilancia nueva (PZB-01).
    pub fn influence_1000(self) -> Pzb {
        Pzb {
            m1000: Some(Monitor1000 {
                elapsed: 0.0,
                distance: 0.0,
                acknowledged: false,
                restrictive: false,
            }),
            ..self
        }
    }

    /// Imán de 500 Hz activo: vigilancia en distancia hasta la señal (PZB-04).
    pub fn influence_500(self) -> Pzb {
        Pzb {
            m500: Some(Monitor500 {
                distance: 0.0,
                restrictive: false,
            }),
            ..self
        }
    }

    /// La señal queda atrás: termina la vigilancia de 500 Hz (PZB-04).
    pub fn signal_passed(self) -> Pzb {
        Pzb { m500: None, ..self }
    }

    /// Tecla de orden al pasar un Hp 0 con Zs 1: sin Zwangsbremsung y con 40 km/h vigilados
    /// (PZB-08).
    pub fn befehl(self) -> Pzb {
        Pzb {
            befehl: true,
            ..self
        }
    }

    /// Termina la vigilancia de la tecla de orden, al acabar la marcha a la vista.
    pub fn end_befehl(self) -> Pzb {
        Pzb {
            befehl: false,
            ..self
        }
    }

    /// Imán de 2000 Hz activo sin tecla de orden: Zwangsbremsung e inmovilización (PZB-05).
    pub fn influence_2000(self, v: Mps) -> (Pzb, PzbEvent) {
        self.force(ForcedCause::Magnet2000, v, 0.0)
    }

    /// El ETCS 2 frena de urgencia: por exceso de velocidad se libera detenido 10 s, y por rebasar
    /// el final de la autorización pide una orden escrita (ETC-04, ETC-05).
    pub fn etcs_trip(self, cause: ForcedCause, v: Mps) -> (Pzb, PzbEvent) {
        self.force(cause, v, 0.0)
    }

    /// La orden escrita quita la inmovilización de 2000 Hz.
    pub fn written_order(self) -> Pzb {
        if self.awaiting_order() {
            Pzb {
                forced: None,
                ..self
            }
        } else {
            self
        }
    }

    fn force(self, cause: ForcedCause, v: Mps, limit_kmh: f64) -> (Pzb, PzbEvent) {
        (
            Pzb {
                forced: Some(Forced {
                    cause,
                    stopped_for: 0.0,
                }),
                ..self
            },
            PzbEvent::Forced {
                cause,
                v_kmh: kmh(v),
                limit_kmh,
            },
        )
    }

    /// Avanza las vigilancias una iteración de `dt` segundos y `ds` metros con la velocidad `v`
    /// al final. `next_clear` dice si el maquinista ve la siguiente señal fuera de Hp 0, lo que
    /// le permite liberarse de la de 1000 Hz desde los 700 m (PZB-03). `reaction` es lo que
    /// tarda en pulsar la tecla de vigilancia (PZB-02).
    pub fn supervise(
        self,
        v: Mps,
        dt: f64,
        ds: Meters,
        next_clear: bool,
        reaction: f64,
    ) -> (Pzb, Option<PzbEvent>) {
        let m1000 = self
            .m1000
            .map(|m| Monitor1000 {
                elapsed: m.elapsed + dt,
                distance: m.distance + ds,
                acknowledged: m.acknowledged || m.elapsed + dt >= reaction,
                ..m
            })
            .filter(|m| m.distance < ACTIVE_1000 && !(m.distance >= EFFECTIVE_1000 && next_clear));
        let m500 = self.m500.map(|m| Monitor500 {
            distance: m.distance + ds,
            ..m
        });
        let monitoring = m1000.is_some() || m500.is_some();
        let slow_for = if monitoring && kmh(v) < SWITCH_KMH {
            self.slow_for + dt
        } else {
            0.0
        };
        let restrictive = monitoring && (v == 0.0 || slow_for >= SWITCH_S);
        let next = Pzb {
            m1000: m1000.map(|m| Monitor1000 {
                restrictive: m.restrictive || restrictive,
                ..m
            }),
            m500: m500.map(|m| Monitor500 {
                restrictive: m.restrictive || restrictive,
                ..m
            }),
            slow_for,
            ..self
        };
        match next.forced {
            Some(_) => next.hold(v, dt),
            None if next
                .m1000
                .is_some_and(|m| !m.acknowledged && m.elapsed > VIGILANCE_KEY_S) =>
            {
                let (pzb, event) = next.force(ForcedCause::Vigilance, v, next.limit_kmh());
                (pzb, Some(event))
            }
            None => {
                let (limit, cause) = next.limit();
                if kmh(v) > limit {
                    let (pzb, event) = next.force(cause, v, limit);
                    (pzb, Some(event))
                } else {
                    (next, None)
                }
            }
        }
    }

    /// Mantiene o libera una Zwangsbremsung o un frenado de emergencia: se libera tras `RELEASE_S`
    /// segundos detenido, salvo si pide una orden escrita. El ETCS 2 solo usa esto de la PZB.
    pub fn hold(self, v: Mps, dt: f64) -> (Pzb, Option<PzbEvent>) {
        let Some(forced) = self.forced else {
            return (self, None);
        };
        let stopped_for = if v == 0.0 {
            forced.stopped_for + dt
        } else {
            0.0
        };
        if !forced.cause.needs_order() && stopped_for >= RELEASE_S {
            (
                Pzb {
                    forced: None,
                    ..self
                },
                Some(PzbEvent::Released),
            )
        } else {
            (
                Pzb {
                    forced: Some(Forced {
                        stopped_for,
                        ..forced
                    }),
                    ..self
                },
                None,
            )
        }
    }

    /// Lo que se ve en la tabla de trenes: la Zugart y la vigilancia que manda con su límite, o
    /// «ZB» durante una Zwangsbremsung.
    pub fn summary(&self) -> String {
        if self.forced.is_some() {
            return String::from("ZB");
        }
        let letter = self.zugart;
        match self.limit() {
            (limit, ForcedCause::Curve1000) => format!("{letter} 1000 Hz {limit:.0}"),
            (limit, ForcedCause::Curve500) => format!("{letter} 500 Hz {limit:.0}"),
            (limit, ForcedCause::Befehl) => format!("{letter} Befehl {limit:.0}"),
            (
                _,
                ForcedCause::MaxSpeed
                | ForcedCause::Magnet2000
                | ForcedCause::Vigilance
                | ForcedCause::EtcsSpeed
                | ForcedCause::EtcsAuthority,
            ) => letter.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::units::mps;

    fn o() -> Pzb {
        Pzb::new(Zugart::O)
    }

    /// Avanza `seconds` a velocidad constante en pasos de 0,2 s.
    fn run(pzb: Pzb, v_kmh: f64, seconds: f64, next_clear: bool) -> (Pzb, Vec<PzbEvent>) {
        let steps = (seconds / 0.2).round() as usize;
        let v = mps(v_kmh);
        (0..steps).fold((pzb, Vec::new()), |(pzb, mut events), _| {
            let (pzb, event) = pzb.supervise(v, 0.2, v * 0.2, next_clear, 1.5);
            events.extend(event);
            (pzb, events)
        })
    }

    #[test]
    fn pzb_01_the_1000_hz_curve_falls_linearly_and_then_holds() {
        let pzb = o().influence_1000();
        assert_eq!(pzb.limit_1000(), Some(165.0));
        let (pzb, events) = run(pzb, 80.0, 11.6, false);
        assert!(events.is_empty());
        assert!((pzb.limit_kmh() - 124.6).abs() < 0.2, "{}", pzb.limit_kmh());
        let m = Pzb::new(Zugart::M).influence_1000();
        let (m, _) = run(m, 60.0, 80.0, false);
        assert_eq!(m.limit_1000(), None, "60 km/h × 80 s > 1250 m");
        let u = Pzb::new(Zugart::U).influence_1000();
        let (u, _) = run(u, 30.0, 60.0, false);
        assert_eq!(u.limit_1000(), Some(55.0));
    }

    #[test]
    fn pzb_02_the_simulated_driver_presses_the_vigilance_key_in_time() {
        let (pzb, events) = run(o().influence_1000(), 100.0, 5.0, false);
        assert!(events.is_empty());
        assert!(pzb.m1000.is_some_and(|m| m.acknowledged));
        let late = o().influence_1000();
        let (late, event) = (0..25).fold((late, None), |(p, e), _| {
            let (p, ev) = p.supervise(mps(100.0), 0.2, 5.0, false, 6.0);
            (p, e.or(ev))
        });
        assert!(matches!(
            event,
            Some(PzbEvent::Forced {
                cause: ForcedCause::Vigilance,
                ..
            })
        ));
        assert_eq!(late.summary(), "ZB");
    }

    #[test]
    fn pzb_03_the_1000_hz_monitor_ends_at_1250_m_or_from_700_m_if_the_signal_clears() {
        let (pzb, _) = run(o().influence_1000(), 72.0, 30.0, false);
        assert!(pzb.m1000.is_some(), "600 m");
        let (pzb, _) = run(pzb, 72.0, 6.0, true);
        assert!(pzb.m1000.is_none(), "720 m con la señal libre");
        let (pzb, _) = run(o().influence_1000(), 72.0, 62.4, false);
        assert!(pzb.m1000.is_some(), "1248 m");
        let (pzb, _) = run(pzb, 72.0, 0.2, false);
        assert!(pzb.m1000.is_none(), "1252 m");
    }

    #[test]
    fn pzb_04_the_500_hz_curve_falls_over_153_m_and_ends_at_the_signal() {
        let pzb = o().influence_500();
        assert_eq!(pzb.limit_500(), Some(65.0));
        let (pzb, _) = run(pzb, 36.0, 7.6, false);
        assert!((pzb.limit_kmh() - 55.1).abs() < 0.2, "{}", pzb.limit_kmh());
        let (pzb, _) = run(pzb, 36.0, 10.0, false);
        assert_eq!(pzb.limit_500(), Some(45.0));
        assert_eq!(pzb.summary(), "O 500 Hz 45");
        assert_eq!(pzb.signal_passed().m500, None);
    }

    #[test]
    fn pzb_05_passing_hp0_brakes_and_waits_for_a_written_order() {
        let (pzb, event) = o().influence_2000(mps(30.0));
        assert!(pzb.awaiting_order());
        assert!(matches!(
            event,
            PzbEvent::Forced {
                cause: ForcedCause::Magnet2000,
                ..
            }
        ));
        let (pzb, events) = run(pzb, 0.0, 60.0, false);
        assert!(events.is_empty(), "no se libera sola");
        assert!(!pzb.written_order().awaiting_order());
        assert_eq!(o().written_order(), o());
    }

    #[test]
    fn pzb_06_exceeding_a_curve_brakes_and_is_released_after_ten_seconds_stopped() {
        let (pzb, events) = run(o().influence_500(), 70.0, 0.2, false);
        assert!(matches!(
            events.as_slice(),
            [PzbEvent::Forced {
                cause: ForcedCause::Curve500,
                ..
            }]
        ));
        let (pzb, events) = run(pzb, 0.0, 9.8, false);
        assert!(events.is_empty());
        assert!(pzb.forced.is_some_and(|f| f.stopped_for > 9.0));
        let (pzb, events) = run(pzb, 0.0, 0.4, false);
        assert_eq!(events, vec![PzbEvent::Released]);
        assert!(pzb.m500.is_some(), "sigue con las vigilancias activas");
    }

    #[test]
    fn pzb_07_stopping_or_running_slowly_makes_the_monitors_restrictive() {
        let (pzb, _) = run(o().influence_1000(), 0.0, 0.2, false);
        assert_eq!(pzb.limit_1000(), Some(45.0));
        let (pzb, _) = run(o().influence_500(), 8.0, 14.8, false);
        assert!(pzb.m500.is_some_and(|m| !m.restrictive));
        let (pzb, _) = run(pzb, 8.0, 0.4, false);
        assert_eq!(pzb.limit_500(), Some(25.0));
        let (pzb, _) = run(pzb, 30.0, 5.0, false);
        assert_eq!(pzb.limit_500(), Some(25.0), "aunque la señal mejore");
    }

    #[test]
    fn pzb_08_the_command_key_supervises_40_kmh() {
        let pzb = o().befehl();
        assert_eq!(pzb.limit(), (40.0, ForcedCause::Befehl));
        assert_eq!(pzb.summary(), "O Befehl 40");
        let (_, events) = run(pzb, 45.0, 0.2, false);
        assert!(matches!(
            events.as_slice(),
            [PzbEvent::Forced {
                cause: ForcedCause::Befehl,
                ..
            }]
        ));
        assert!(!pzb.end_befehl().befehl);
    }

    #[test]
    fn pzb_09_the_zugart_maximum_is_always_supervised() {
        assert_eq!(Pzb::new(Zugart::U).limit(), (105.0, ForcedCause::MaxSpeed));
        assert_eq!(Pzb::new(Zugart::U).summary(), "U");
        let (_, events) = run(Pzb::new(Zugart::M), 130.0, 0.2, false);
        assert!(matches!(
            events.as_slice(),
            [PzbEvent::Forced {
                cause: ForcedCause::MaxSpeed,
                ..
            }]
        ));
        assert_eq!(o().influence_1000().summary(), "O 1000 Hz 165");
    }

    #[test]
    fn each_cause_has_its_text() {
        assert_eq!(
            [
                ForcedCause::Curve1000,
                ForcedCause::Curve500,
                ForcedCause::Magnet2000,
                ForcedCause::Vigilance,
                ForcedCause::Befehl,
                ForcedCause::MaxSpeed,
            ]
            .map(|c| c.to_string()),
            [
                "1000 Hz",
                "500 Hz",
                "2000 Hz",
                "falta de vigilancia",
                "tecla de orden",
                "velocidad máxima"
            ]
        );
    }
}
