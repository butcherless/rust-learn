//! La radio GSM-R entre el puesto de mando y los maquinistas (COM-08, COM-09).
//!
//! - [`Order`] y [`OrderMessage`]: las órdenes del puesto, con número de secuencia para el acuse
//!   y para descartar duplicados (TMP-04).
//! - [`Call`]: lo que dice el maquinista, acuses incluidos.
//! - [`Radio`] es la red: registra los números de tren, retrasa cada mensaje su latencia y
//!   rechaza las órdenes a trenes que no están registrados ([`Radio::send_order`],
//!   [`Radio::send_call`], [`Radio::due`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;

use super::line::CantonId;
use super::pzb::ForcedCause;
use super::train_id::TrainNumber;
use super::units::Meters;

/// Lo que tarda un mensaje de radio en llegar, en cada sentido (COM-08).
pub const LATENCY: SignedDuration = SignedDuration::from_secs(3);

/// Una orden del puesto de mando a un maquinista; en el JSON de órdenes, `parar`, `continuar`,
/// `orden_escrita` o `retirar`. Las del apartadero solo las envía el puesto cuando el
/// enclavamiento las ha preparado (TRN-10, TRN-11), así que no se leen del JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Order {
    #[serde(rename = "parar")]
    Stop,
    #[serde(rename = "continuar")]
    Proceed,
    #[serde(rename = "orden_escrita")]
    WrittenOrder,
    #[serde(rename = "retirar")]
    Withdraw,
    #[serde(skip_deserializing)]
    TakeSiding(CantonId),
    #[serde(skip_deserializing)]
    LeaveSiding,
}

/// Como se anota en el registro: `orden de parada`.
impl fmt::Display for Order {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Order::Stop => "orden de parada",
            Order::Proceed => "autorización de marcha",
            Order::WrittenOrder => "orden escrita",
            Order::Withdraw => "orden de retirada",
            Order::TakeSiding(_) => "orden de apartarse",
            Order::LeaveSiding => "orden de salir del apartadero",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrderMessage {
    pub seq: u64,
    pub order: Order,
}

/// Lo que el maquinista dice por radio al puesto.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Call {
    /// Repite la orden recibida: es el acuse.
    Ack {
        seq: u64,
        order: Order,
    },
    /// Ha tenido una Zwangsbremsung.
    Forced {
        cause: ForcedCause,
        canton: Option<CantonId>,
    },
    /// Pide una orden escrita tras rebasar un Hp 0.
    RequestWrittenOrder {
        canton: Option<CantonId>,
    },
    /// Lleva demasiado tiempo detenido ante un Hp 0.
    WaitingAtSignal {
        canton: Option<CantonId>,
    },
    Arrived {
        station: &'static str,
    },
    /// Está detenido en el apartadero que se le asignó (TRN-10).
    InSiding {
        canton: CantonId,
    },
    /// Ha dejado la línea tras la orden de retirada (COM-10).
    Left {
        pk: Meters,
    },
}

/// Un mensaje en vuelo o entregado.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Delivery {
    ToTrain {
        number: TrainNumber,
        message: OrderMessage,
    },
    ToPost {
        number: TrainNumber,
        call: Call,
    },
}

/// La red de radio: quién está registrado y qué mensajes van en camino.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Radio {
    registered: BTreeSet<TrainNumber>,
    /// Los mensajes por hora de entrega; en la misma hora, en orden de envío.
    in_flight: BTreeMap<(Timestamp, u64), Delivery>,
    sent: u64,
}

impl Radio {
    pub fn new() -> Radio {
        Radio::default()
    }

    /// El tren se registra con su número al empezar su ciclo de vida (COM-08).
    pub fn register(mut self, number: TrainNumber) -> Radio {
        self.registered.insert(number);
        self
    }

    /// Y se da de baja al terminarlo; lo que ya va en camino hacia él se pierde con él.
    pub fn deregister(mut self, number: TrainNumber) -> Radio {
        self.registered.remove(&number);
        self.in_flight
            .retain(|_, d| !matches!(d, Delivery::ToTrain { number: n, .. } if *n == number));
        self
    }

    pub fn is_registered(&self, number: TrainNumber) -> bool {
        self.registered.contains(&number)
    }

    fn enqueue(mut self, delivery: Delivery, now: Timestamp) -> Radio {
        let at = now.checked_add(LATENCY).unwrap_or(now);
        self.sent += 1;
        self.in_flight.insert((at, self.sent), delivery);
        self
    }

    /// Envía una orden; `Err` si el tren no está registrado y la red la rechaza.
    pub fn send_order(
        self,
        number: TrainNumber,
        message: OrderMessage,
        now: Timestamp,
    ) -> Result<Radio, Radio> {
        if self.is_registered(number) {
            Ok(self.enqueue(Delivery::ToTrain { number, message }, now))
        } else {
            Err(self)
        }
    }

    pub fn send_call(self, number: TrainNumber, call: Call, now: Timestamp) -> Radio {
        self.enqueue(Delivery::ToPost { number, call }, now)
    }

    /// Los mensajes que llegan a su destino en `now` o antes, en orden.
    pub fn due(mut self, now: Timestamp) -> (Radio, Vec<Delivery>) {
        let later = self.in_flight.split_off(&(now, u64::MAX));
        let due = std::mem::replace(&mut self.in_flight, later);
        (self, due.into_values().collect())
    }

    /// Cuándo llega el próximo mensaje, para que el actor duerma hasta entonces.
    pub fn next_due(&self) -> Option<Timestamp> {
        self.in_flight.keys().next().map(|&(at, _)| at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(seconds: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH
            .checked_add(SignedDuration::from_secs(seconds))
            .expect("hora válida")
    }

    const STOP: OrderMessage = OrderMessage {
        seq: 1,
        order: Order::Stop,
    };

    #[test]
    fn com_08_orders_only_reach_registered_trains_after_the_latency() {
        let n = TrainNumber(103);
        assert!(Radio::new().send_order(n, STOP, t(0)).is_err());
        let radio = Radio::new().register(n);
        let Ok(radio) = radio.send_order(n, STOP, t(0)) else {
            panic!("el tren está registrado");
        };
        assert_eq!(radio.next_due(), Some(t(3)));
        let (radio, early) = radio.due(t(2));
        assert!(early.is_empty());
        let (radio, due) = radio.due(t(3));
        assert_eq!(
            due,
            vec![Delivery::ToTrain {
                number: n,
                message: STOP
            }]
        );
        assert_eq!(radio.next_due(), None);
    }

    #[test]
    fn com_08_messages_arrive_in_the_order_they_were_sent() {
        let n = TrainNumber(104);
        let radio = Radio::new()
            .register(n)
            .send_call(n, Call::Arrived { station: "MPA" }, t(0))
            .send_call(n, Call::Left { pk: 1.0 }, t(0))
            .send_call(
                n,
                Call::Ack {
                    seq: 1,
                    order: Order::Stop,
                },
                t(1),
            );
        let (_, due) = radio.due(t(10));
        assert_eq!(
            due,
            vec![
                Delivery::ToPost {
                    number: n,
                    call: Call::Arrived { station: "MPA" }
                },
                Delivery::ToPost {
                    number: n,
                    call: Call::Left { pk: 1.0 }
                },
                Delivery::ToPost {
                    number: n,
                    call: Call::Ack {
                        seq: 1,
                        order: Order::Stop
                    }
                },
            ]
        );
    }

    #[test]
    fn com_08_deregistering_drops_what_was_on_its_way_to_the_train() {
        let n = TrainNumber(105);
        let Ok(radio) = Radio::new().register(n).send_order(n, STOP, t(0)) else {
            panic!("el tren está registrado");
        };
        let radio = radio.deregister(n);
        assert!(!radio.is_registered(n));
        assert_eq!(radio.next_due(), None);
        assert_eq!(
            [
                Order::Stop,
                Order::Proceed,
                Order::WrittenOrder,
                Order::Withdraw
            ]
            .map(|o| o.to_string()),
            [
                "orden de parada",
                "autorización de marcha",
                "orden escrita",
                "orden de retirada"
            ]
        );
    }
}
