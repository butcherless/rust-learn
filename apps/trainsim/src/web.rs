//! El adaptador web (IMP-11): `GET /` sirve la página, `GET /eventos` empuja el panel cada 250 ms
//! de media de tiempo real, con dispersión (TMP-10), como Server-Sent Events, `GET /estado` lo da una vez, `GET /trains` y `GET /trains/{number}` dan los viajes (IMP-14) y
//! `POST /ordenes` recibe las órdenes del operador. La
//! página solo pinta lo que calcula [`crate::view`] y envía órdenes; no decide nada.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{Json, Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::Stream;
use jiff::SignedDuration;
use serde::Deserialize;
use thiserror::Error;
use tokio::net::TcpListener;

use crate::domain::jitter::{self, PANEL, RECONNECT};
use crate::domain::line::{CantonId, Track};
use crate::domain::log::LogEntry;
use crate::domain::post::{OperatorCommand, TrafficInterval};
use crate::domain::radio::Order;
use crate::domain::rolling_stock::{Grade, TrainKind};
use crate::domain::train_id::TrainNumber;
use crate::runtime::clock::TimeFactor;
use crate::runtime::{Handles, Stopped};
use crate::view::{Panel, Trip, panel, trips};

/// El periodo medio de refresco del panel, en tiempo real (especificación, Parámetros).
pub const PANEL_PERIOD: Duration = Duration::from_millis(250);

const INDEX: &str = include_str!("../web/index.html");

/// Una orden de la página. Los nombres son los del JSON que envía; serde rechaza una vía, un
/// tipo, un mensaje, una pendiente, un intervalo o un factor que no existan.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(tag = "orden", rename_all = "snake_case", deny_unknown_fields)]
pub enum WebOrder {
    Expedir {
        via: Track,
        tipo: TrainKind,
    },
    Insertar {
        via: Track,
        canton: CantonId,
        tipo: TrainKind,
    },
    Bloqueo {
        via: Track,
        canton: CantonId,
    },
    Zs1 {
        via: Track,
        canton: CantonId,
    },
    Radio {
        tren: TrainNumber,
        mensaje: Order,
    },
    Pendiente {
        valor: Grade,
    },
    Trafico {
        activo: bool,
        minutos: TrafficInterval,
    },
    Factor {
        valor: TimeFactor,
    },
    Pausa {
        activa: bool,
    },
    Apartar {
        tren: TrainNumber,
    },
    Reanudar {
        tren: TrainNumber,
    },
}

/// A quién va una orden: al puesto o al reloj.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Post(OperatorCommand),
    Factor(TimeFactor),
    Pause(bool),
}

impl IntoResponse for Stopped {
    fn into_response(self) -> Response {
        (StatusCode::SERVICE_UNAVAILABLE, self.to_string()).into_response()
    }
}

/// Se pide el viaje de un tren que no está en la línea.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("el tren {0} no está en la línea")]
pub struct UnknownTrain(pub TrainNumber);

impl IntoResponse for UnknownTrain {
    fn into_response(self) -> Response {
        (StatusCode::NOT_FOUND, self.to_string()).into_response()
    }
}

/// A quién va una orden de la página, y con qué.
pub fn target(order: WebOrder) -> Target {
    match order {
        WebOrder::Expedir { via, tipo } => Target::Post(OperatorCommand::Dispatch {
            track: via,
            kind: tipo,
        }),
        WebOrder::Insertar { via, canton, tipo } => Target::Post(OperatorCommand::Insert {
            track: via,
            canton,
            kind: tipo,
        }),
        WebOrder::Bloqueo { via, canton } => {
            Target::Post(OperatorCommand::ToggleBlock { track: via, canton })
        }
        WebOrder::Zs1 { via, canton } => Target::Post(OperatorCommand::ToggleZs1 {
            track: via,
            protects: canton,
        }),
        WebOrder::Radio { tren, mensaje } => Target::Post(OperatorCommand::Radio {
            number: tren,
            order: mensaje,
        }),
        WebOrder::Pendiente { valor } => Target::Post(OperatorCommand::SetGrade { grade: valor }),
        WebOrder::Trafico { activo, minutos } => Target::Post(OperatorCommand::SetTraffic {
            enabled: activo,
            interval: minutos,
        }),
        WebOrder::Factor { valor } => Target::Factor(valor),
        WebOrder::Pausa { activa } => Target::Pause(activa),
        WebOrder::Apartar { tren } => Target::Post(OperatorCommand::TakeSiding { number: tren }),
        WebOrder::Reanudar { tren } => Target::Post(OperatorCommand::LeaveSiding { number: tren }),
    }
}

/// El panel en este instante.
pub fn snapshot(handles: &Handles) -> Panel {
    let ctc = Arc::clone(&handles.watches.ctc.borrow());
    let world = Arc::clone(&handles.watches.world.borrow());
    let post = Arc::clone(&handles.watches.post.borrow());
    let clock = handles.clock.clock();
    panel(
        &handles.line,
        &ctc,
        &world,
        &post,
        clock.now(),
        clock.factor(),
        clock.paused(),
    )
}

/// Los viajes de los trenes en este instante.
pub fn journeys(handles: &Handles) -> Vec<Trip> {
    let ctc = Arc::clone(&handles.watches.ctc.borrow());
    let world = Arc::clone(&handles.watches.world.borrow());
    trips(&handles.line, &ctc, &world, handles.now())
}

/// Aplica una orden: las del reloj aquí, las demás en el puesto.
pub fn apply(handles: &Handles, order: WebOrder) -> Result<(), Stopped> {
    match target(order) {
        Target::Post(command) => handles.command(command),
        Target::Factor(factor) => {
            handles.clock.set_factor(factor);
            handles.note(LogEntry::info(
                handles.now(),
                format!("Factor de tiempo {factor}"),
            ))
        }
        Target::Pause(paused) => {
            handles.clock.set_paused(paused);
            let text = if paused {
                "Simulación en pausa"
            } else {
                "Simulación reanudada"
            };
            handles.note(LogEntry::info(handles.now(), text))
        }
    }
}

async fn index() -> Html<&'static str> {
    Html(INDEX)
}

async fn state(State(handles): State<Arc<Handles>>) -> axum::Json<Panel> {
    axum::Json(snapshot(&handles))
}

async fn trains(State(handles): State<Arc<Handles>>) -> axum::Json<Vec<Trip>> {
    axum::Json(journeys(&handles))
}

async fn train(
    State(handles): State<Arc<Handles>>,
    Path(number): Path<u32>,
) -> Result<axum::Json<Trip>, UnknownTrain> {
    let number = TrainNumber(number);
    journeys(&handles)
        .into_iter()
        .find(|trip| trip.number == number)
        .map(axum::Json)
        .ok_or(UnknownTrain(number))
}

async fn orders(
    State(handles): State<Arc<Handles>>,
    Json(order): Json<WebOrder>,
) -> Result<StatusCode, Stopped> {
    apply(&handles, order).map(|()| StatusCode::NO_CONTENT)
}

/// Empuja el panel mientras la página escuche. Un cliente lento solo retrasa su propio flujo: el
/// siguiente envío lleva el panel más reciente. El periodo y la espera para reconectar llevan
/// dispersión (TMP-10), para que los navegadores no pidan todos a la vez tras un reinicio.
async fn events(
    State(handles): State<Arc<Handles>>,
) -> Sse<impl Stream<Item = Result<Event, axum::Error>>> {
    let (rng, reconnect) = jitter::between(handles.connection_jitter(), RECONNECT);
    let first = Event::default().retry(real(reconnect));
    // El primer panel sale al momento; el estado del flujo lleva la espera hasta el siguiente.
    Sse::new(futures_util::stream::unfold(
        (rng, Duration::ZERO, Some(first), handles),
        |(rng, wait, first, handles)| async move {
            tokio::time::sleep(wait).await;
            let event = first.unwrap_or_default().json_data(snapshot(&handles));
            let (rng, next) = jitter::between(rng, PANEL);
            Some((event, (rng, real(next), None, handles)))
        },
    ))
}

/// Una espera sorteada como duración de tiempo real.
fn real(wait: SignedDuration) -> Duration {
    Duration::try_from(wait).unwrap_or(PANEL_PERIOD)
}

pub fn router(handles: Arc<Handles>) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/estado", get(state))
        .route("/trains", get(trains))
        .route("/trains/{number}", get(train))
        .route("/ordenes", post(orders))
        .route("/eventos", get(events))
        .with_state(handles)
}

/// Sirve el puesto hasta que termine `shutdown`.
pub async fn serve(
    listener: TcpListener,
    handles: Arc<Handles>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    axum::serve(listener, router(handles))
        .with_graceful_shutdown(shutdown)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::train::DriverParams;
    use crate::fixtures;
    use crate::runtime::{Config, start};
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use tower::ServiceExt;

    fn handles() -> Arc<Handles> {
        Arc::new(start(Config {
            line: fixtures::shared_line(),
            start: fixtures::start(),
            factor: TimeFactor::One,
            seed: 1,
            traffic: false,
            params: DriverParams::default(),
        }))
    }

    async fn send(handles: &Arc<Handles>, body: &str) -> (StatusCode, String) {
        let response = router(Arc::clone(handles))
            .oneshot(
                Request::post("/ordenes")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .expect("petición válida"),
            )
            .await
            .expect("el router responde");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        (status, String::from_utf8_lossy(&bytes).to_string())
    }

    #[test]
    fn web_orders_go_to_the_post_or_the_clock() {
        let cases = [
            (
                r#"{"orden":"expedir","via":1,"tipo":"alvia"}"#,
                Target::Post(OperatorCommand::Dispatch {
                    track: Track::V1,
                    kind: TrainKind::Alvia,
                }),
            ),
            (
                r#"{"orden":"insertar","via":2,"canton":9,"tipo":"coal"}"#,
                Target::Post(OperatorCommand::Insert {
                    track: Track::V2,
                    canton: CantonId(9),
                    kind: TrainKind::Coal,
                }),
            ),
            (
                r#"{"orden":"bloqueo","via":1,"canton":3}"#,
                Target::Post(OperatorCommand::ToggleBlock {
                    track: Track::V1,
                    canton: CantonId(3),
                }),
            ),
            (
                r#"{"orden":"zs1","via":2,"canton":4}"#,
                Target::Post(OperatorCommand::ToggleZs1 {
                    track: Track::V2,
                    protects: CantonId(4),
                }),
            ),
            (
                r#"{"orden":"radio","tren":101,"mensaje":"parar"}"#,
                Target::Post(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::Stop,
                }),
            ),
            (
                r#"{"orden":"radio","tren":101,"mensaje":"continuar"}"#,
                Target::Post(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::Proceed,
                }),
            ),
            (
                r#"{"orden":"radio","tren":101,"mensaje":"orden_escrita"}"#,
                Target::Post(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::WrittenOrder,
                }),
            ),
            (
                r#"{"orden":"radio","tren":101,"mensaje":"retirar"}"#,
                Target::Post(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::Withdraw,
                }),
            ),
            (
                r#"{"orden":"pendiente","valor":2.5}"#,
                Target::Post(OperatorCommand::SetGrade {
                    grade: Grade::TwoAndHalf,
                }),
            ),
            (
                r#"{"orden":"trafico","activo":true,"minutos":10}"#,
                Target::Post(OperatorCommand::SetTraffic {
                    enabled: true,
                    interval: TrafficInterval::Ten,
                }),
            ),
            (
                r#"{"orden":"factor","valor":10}"#,
                Target::Factor(TimeFactor::Ten),
            ),
            (r#"{"orden":"pausa","activa":true}"#, Target::Pause(true)),
            (
                r#"{"orden":"apartar","tren":101}"#,
                Target::Post(OperatorCommand::TakeSiding {
                    number: TrainNumber(101),
                }),
            ),
            (
                r#"{"orden":"reanudar","tren":101}"#,
                Target::Post(OperatorCommand::LeaveSiding {
                    number: TrainNumber(101),
                }),
            ),
        ];
        cases.into_iter().for_each(|(json, expected)| {
            let order: WebOrder = serde_json::from_str(json).expect(json);
            assert_eq!(target(order), expected, "{json}");
        });
    }

    #[test]
    fn serde_rejects_what_does_not_exist() {
        [
            (
                r#"{"orden":"expedir","via":3,"tipo":"alvia"}"#,
                "la vía 3 no existe",
            ),
            (r#"{"orden":"expedir","via":1,"tipo":"ave"}"#, "`ave`"),
            // Las órdenes del apartadero no se pueden dar a mano por radio.
            (
                r#"{"orden":"radio","tren":1,"mensaje":"LeaveSiding"}"#,
                "`LeaveSiding`",
            ),
            (
                r#"{"orden":"radio","tren":1,"mensaje":"saltar"}"#,
                "`saltar`",
            ),
            (
                r#"{"orden":"pendiente","valor":7}"#,
                "la pendiente de 7 ‰ no está entre las que se pueden elegir",
            ),
            (
                r#"{"orden":"trafico","activo":true,"minutos":15}"#,
                "el intervalo de 15 min no está entre los que se pueden elegir",
            ),
            (
                r#"{"orden":"factor","valor":3}"#,
                "el factor de tiempo «3» no es 1, 2, 5, 10 ni 50",
            ),
        ]
        .into_iter()
        .for_each(|(json, text)| {
            let error = serde_json::from_str::<WebOrder>(json)
                .map(|order| format!("{order:?}"))
                .expect_err(json);
            assert!(error.to_string().contains(text), "{json}: {error}");
        });
    }

    #[tokio::test]
    async fn imp_11_the_page_and_the_state_are_served() {
        let handles = handles();
        let response = router(Arc::clone(&handles))
            .oneshot(
                Request::get("/")
                    .body(Body::empty())
                    .expect("petición válida"),
            )
            .await
            .expect("el router responde");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        assert!(String::from_utf8_lossy(&bytes).contains("<title>Puesto de mando</title>"));
        let response = router(Arc::clone(&handles))
            .oneshot(
                Request::get("/estado")
                    .body(Body::empty())
                    .expect("petición válida"),
            )
            .await
            .expect("el router responde");
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        let json: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON válido");
        assert_eq!(
            json["header"]["title"],
            "Puesto de mando · Madrid – Sevilla"
        );
        assert_eq!(json["rows"].as_array().map(Vec::len), Some(17));
    }

    #[tokio::test]
    async fn imp_11_orders_reach_the_post_and_the_clock() {
        let handles = handles();
        let cases = [
            (
                r#"{"orden":"expedir","via":1,"tipo":"regional"}"#,
                StatusCode::NO_CONTENT,
                "",
            ),
            (
                r#"{"orden":"factor","valor":10}"#,
                StatusCode::NO_CONTENT,
                "",
            ),
            (
                r#"{"orden":"factor","valor":3}"#,
                StatusCode::UNPROCESSABLE_ENTITY,
                "el factor de tiempo «3» no es 1, 2, 5, 10 ni 50",
            ),
            (
                r#"{"orden":"pausa","activa":true}"#,
                StatusCode::NO_CONTENT,
                "",
            ),
            (
                r#"{"orden":"pausa","activa":false}"#,
                StatusCode::NO_CONTENT,
                "",
            ),
            (
                r#"{"orden":"expedir","via":7,"tipo":"regional"}"#,
                StatusCode::UNPROCESSABLE_ENTITY,
                "la vía 7 no existe",
            ),
        ];
        for (body, status, text) in cases {
            let (got, answer) = send(&handles, body).await;
            assert_eq!(got, status, "{body}: {answer}");
            assert!(answer.contains(text), "{body}: {answer}");
        }
        let (status, _) = send(&handles, r#"{"orden":"volar"}"#).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        // Espera a que el puesto anote la última orden y el CTC vea el tren, sin dormir.
        let settled = async {
            let mut post = handles.watches.post.clone();
            let mut ctc = handles.watches.ctc.clone();
            post.wait_for(|p| p.log().any(|e| e.text == "Simulación reanudada"))
                .await
                .map(|_| ())?;
            ctc.wait_for(|c| !c.trains.is_empty()).await.map(|_| ())
        };
        tokio::time::timeout(Duration::from_secs(10), settled)
            .await
            .expect("el puesto atiende las órdenes")
            .expect("los actores siguen vivos");
        let panel = snapshot(&handles);
        assert_eq!(panel.header.factor, TimeFactor::Ten);
        assert!(!panel.header.paused);
        assert_eq!(panel.indicators.trains, 1);
        let log: Vec<&str> = panel.log.iter().map(|l| l.text.as_str()).collect();
        assert!(log.contains(&"Factor de tiempo ×10"), "{log:?}");
        assert!(log.contains(&"Simulación en pausa"));
        assert!(log.contains(&"Simulación reanudada"));
    }

    async fn fetch(handles: &Arc<Handles>, path: &str) -> (StatusCode, String) {
        let response = router(Arc::clone(handles))
            .oneshot(
                Request::get(path)
                    .body(Body::empty())
                    .expect("petición válida"),
            )
            .await
            .expect("el router responde");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        (status, String::from_utf8_lossy(&bytes).to_string())
    }

    #[tokio::test(start_paused = true)]
    async fn imp_14_the_trips_are_served_one_by_one_or_all_together() {
        let handles = handles();
        assert_eq!(
            fetch(&handles, "/trains").await,
            (StatusCode::OK, String::from("[]"))
        );
        send(&handles, r#"{"orden":"expedir","via":1,"tipo":"alvia"}"#).await;
        tokio::time::sleep(Duration::from_secs(120)).await;
        let (status, body) = fetch(&handles, "/trains/101").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let one: serde_json::Value = serde_json::from_str(&body).expect("JSON válido");
        // El contrato del JSON.
        assert_eq!(one["number"], 101);
        assert_eq!(one["kind"], "alvia");
        assert_eq!(one["track"], 1);
        assert_eq!(one["destination"]["code"], "SSJ");
        assert_eq!(one["visited"][0]["id"], 0);
        assert_eq!(one["visited"][0]["name"], "MPA–ARJ C01");
        [
            "label",
            "time",
            "age",
            "status",
            "kmh",
            "pk",
            "travelled_m",
            "remaining_m",
            "current",
            "pending",
            "eta",
            "eta_s",
        ]
        .into_iter()
        .for_each(|field| assert!(!one[field].is_null(), "{field}: {body}"));
        let (_, all) = fetch(&handles, "/trains").await;
        let all: serde_json::Value = serde_json::from_str(&all).expect("JSON válido");
        assert_eq!(all.as_array().map(Vec::len), Some(1));
        assert_eq!(
            fetch(&handles, "/trains/999").await,
            (
                StatusCode::NOT_FOUND,
                String::from("el tren 999 no está en la línea")
            )
        );
        assert_eq!(
            fetch(&handles, "/trains/ave").await.0,
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn a_stopped_simulation_answers_unavailable() {
        assert_eq!(
            Stopped.into_response().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(Stopped.to_string(), "la simulación ha terminado");
    }

    #[tokio::test]
    async fn the_server_stops_when_asked() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("puerto libre");
        assert!(serve(listener, handles(), async {}).await.is_ok());
    }

    #[tokio::test]
    async fn imp_11_the_events_push_the_panel() {
        use futures_util::StreamExt;
        let response = router(handles())
            .oneshot(
                Request::get("/eventos")
                    .body(Body::empty())
                    .expect("petición válida"),
            )
            .await
            .expect("el router responde");
        assert_eq!(
            response.headers().get("content-type").map(|v| v.as_bytes()),
            Some(&b"text/event-stream"[..])
        );
        let mut body = response.into_body().into_data_stream();
        let mut next = async || {
            let chunk = body
                .next()
                .await
                .expect("hay evento")
                .expect("evento legible");
            String::from_utf8_lossy(&chunk).to_string()
        };
        let first = next().await;
        // El primer evento lleva además la espera para reconectar (TMP-10).
        let (retry, first) = first.split_once('\n').expect("dos campos");
        let retry: u64 = retry
            .strip_prefix("retry: ")
            .and_then(|ms| ms.parse().ok())
            .expect("una espera en ms");
        assert!((2_000..5_000).contains(&retry), "{retry}");
        let json = first
            .strip_prefix("data: ")
            .and_then(|s| s.strip_suffix("\n\n"))
            .expect("un evento de datos");
        let json: serde_json::Value = serde_json::from_str(json).expect("JSON válido");
        assert_eq!(json["indicators"]["trains"], 0);
        assert!(next().await.starts_with("data: {"));
    }
}
