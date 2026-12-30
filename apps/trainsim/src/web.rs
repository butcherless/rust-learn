//! El adaptador web (IMP-11): `GET /` sirve la página, `GET /map` el mapa de la línea (IMP-20), `GET /events` empuja el panel cada 250 ms
//! de media de tiempo real, con dispersión (TMP-10), como Server-Sent Events, `GET /state` lo da una vez, `GET /trains` y `GET /trains/{number}` dan los viajes (IMP-14) y
//! `POST /orders` recibe las órdenes del operador. La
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
use futures_util::{Stream, StreamExt};
use jiff::SignedDuration;
use serde::Deserialize;
use thiserror::Error;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::domain::jitter::{self, PANEL, RECONNECT};
use crate::domain::line::{CantonId, Track};
use crate::domain::log::LogEntry;
use crate::domain::post::{OperatorCommand, TrafficInterval};
use crate::domain::radio::Order;
use crate::domain::rolling_stock::{Grade, TrainKind};
use crate::domain::slope::Slope;
use crate::domain::train_id::TrainNumber;
use crate::runtime::clock::TimeFactor;
use crate::runtime::{Handles, Stopped};
use crate::view::{Panel, Trip, panel, trips};

/// El periodo medio de refresco del panel, en tiempo real (especificación, Parámetros).
pub const PANEL_PERIOD: Duration = Duration::from_millis(250);

/// Lo más que se espera, al cerrar, a las peticiones en curso (IMP-15).
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

const INDEX: &str = include_str!("../web/index.html");
const MAP: &str = include_str!("../web/map.html");

/// Una orden de la página. Los nombres son los del JSON que envía; serde rechaza una vía, un
/// tipo, un mensaje, una pendiente, un intervalo o un factor que no existan.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(tag = "order", rename_all = "snake_case", deny_unknown_fields)]
pub enum WebOrder {
    Dispatch {
        track: Track,
        kind: TrainKind,
    },
    Insert {
        track: Track,
        canton: CantonId,
        kind: TrainKind,
    },
    Block {
        track: Track,
        canton: CantonId,
    },
    Zs1 {
        track: Track,
        canton: CantonId,
    },
    Radio {
        train: TrainNumber,
        message: Order,
    },
    Grade {
        value: Grade,
    },
    Slope {
        section: usize,
        value: Slope,
    },
    Traffic {
        enabled: bool,
        minutes: TrafficInterval,
    },
    Factor {
        value: TimeFactor,
    },
    Pause {
        paused: bool,
    },
    TakeSiding {
        train: TrainNumber,
    },
    LeaveSiding {
        train: TrainNumber,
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
        WebOrder::Dispatch { track, kind } => {
            Target::Post(OperatorCommand::Dispatch { track, kind })
        }
        WebOrder::Insert {
            track,
            canton,
            kind,
        } => Target::Post(OperatorCommand::Insert {
            track,
            canton,
            kind,
        }),
        WebOrder::Block { track, canton } => {
            Target::Post(OperatorCommand::ToggleBlock { track, canton })
        }
        WebOrder::Zs1 { track, canton } => Target::Post(OperatorCommand::ToggleZs1 {
            track,
            protects: canton,
        }),
        WebOrder::Radio { train, message } => Target::Post(OperatorCommand::Radio {
            number: train,
            order: message,
        }),
        WebOrder::Grade { value } => Target::Post(OperatorCommand::SetGrade { grade: value }),
        WebOrder::Slope { section, value } => Target::Post(OperatorCommand::SetSlope {
            section,
            slope: value,
        }),
        WebOrder::Traffic { enabled, minutes } => Target::Post(OperatorCommand::SetTraffic {
            enabled,
            interval: minutes,
        }),
        WebOrder::Factor { value } => Target::Factor(value),
        WebOrder::Pause { paused } => Target::Pause(paused),
        WebOrder::TakeSiding { train } => {
            Target::Post(OperatorCommand::TakeSiding { number: train })
        }
        WebOrder::LeaveSiding { train } => {
            Target::Post(OperatorCommand::LeaveSiding { number: train })
        }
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

async fn map() -> Html<&'static str> {
    Html(MAP)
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

/// Empuja el panel mientras la página escuche y hasta que se cierre el servidor. Un cliente lento solo retrasa su propio flujo: el
/// siguiente envío lleva el panel más reciente. El periodo y la espera para reconectar llevan
/// dispersión (TMP-10), para que los navegadores no pidan todos a la vez tras un reinicio.
async fn events(
    State(handles): State<Arc<Handles>>,
    closing: CancellationToken,
) -> Sse<impl Stream<Item = Result<Event, axum::Error>>> {
    let (rng, reconnect) = jitter::between(handles.connection_jitter(), RECONNECT);
    let first = Event::default().retry(real(reconnect));
    // El primer panel sale al momento; el estado del flujo lleva la espera hasta el siguiente.
    let panels = futures_util::stream::unfold(
        (rng, Duration::ZERO, Some(first), handles),
        |(rng, wait, first, handles)| async move {
            tokio::time::sleep(wait).await;
            let event = first.unwrap_or_default().json_data(snapshot(&handles));
            let (rng, next) = jitter::between(rng, PANEL);
            Some((event, (rng, real(next), None, handles)))
        },
    );
    Sse::new(panels.take_until(closing.cancelled_owned()))
}

/// Una espera sorteada como duración de tiempo real.
fn real(wait: SignedDuration) -> Duration {
    Duration::try_from(wait).unwrap_or(PANEL_PERIOD)
}

/// Las rutas del puesto; cuando se cancela `closing`, los flujos de eventos terminan.
pub fn router(handles: Arc<Handles>, closing: CancellationToken) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/map", get(map))
        .route("/state", get(state))
        .route("/trains", get(trains))
        .route("/trains/{number}", get(train))
        .route("/orders", post(orders))
        .route(
            "/events",
            get(move |state: State<Arc<Handles>>| events(state, closing.clone())),
        )
        .with_state(handles)
}

/// Sirve el puesto hasta que termine `shutdown` y lo cierra por orden (IMP-15): deja de aceptar
/// conexiones, cierra los flujos de eventos, espera a las peticiones en curso hasta
/// [`SHUTDOWN_GRACE`] y detiene la simulación. Si la espera se agota, las conexiones que sigan
/// abiertas se cortan al acabar el runtime.
pub async fn serve(
    listener: TcpListener,
    handles: Arc<Handles>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let closing = CancellationToken::new();
    let server = axum::serve(listener, router(Arc::clone(&handles), closing.clone()))
        .with_graceful_shutdown({
            let closing = closing.clone();
            async move {
                shutdown.await;
                closing.cancel();
            }
        })
        .into_future();
    let grace_expired = async {
        closing.cancelled().await;
        tokio::time::sleep(SHUTDOWN_GRACE).await;
    };
    let served = tokio::select! {
        served = server => served,
        () = grace_expired => Ok(()),
    };
    handles.shutdown().await;
    served
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::train::DriverParams;
    use crate::fixtures;
    use crate::runtime::{Config, start};
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use std::net::SocketAddr;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use tokio::sync::oneshot;
    use tokio::task::JoinHandle;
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
        let response = router(Arc::clone(handles), CancellationToken::new())
            .oneshot(
                Request::post("/orders")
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
                r#"{"order":"dispatch","track":1,"kind":"alvia"}"#,
                Target::Post(OperatorCommand::Dispatch {
                    track: Track::V1,
                    kind: TrainKind::Alvia,
                }),
            ),
            (
                r#"{"order":"insert","track":2,"canton":9,"kind":"coal"}"#,
                Target::Post(OperatorCommand::Insert {
                    track: Track::V2,
                    canton: CantonId(9),
                    kind: TrainKind::Coal,
                }),
            ),
            (
                r#"{"order":"block","track":1,"canton":3}"#,
                Target::Post(OperatorCommand::ToggleBlock {
                    track: Track::V1,
                    canton: CantonId(3),
                }),
            ),
            (
                r#"{"order":"zs1","track":2,"canton":4}"#,
                Target::Post(OperatorCommand::ToggleZs1 {
                    track: Track::V2,
                    protects: CantonId(4),
                }),
            ),
            (
                r#"{"order":"radio","train":101,"message":"stop"}"#,
                Target::Post(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::Stop,
                }),
            ),
            (
                r#"{"order":"radio","train":101,"message":"proceed"}"#,
                Target::Post(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::Proceed,
                }),
            ),
            (
                r#"{"order":"radio","train":101,"message":"written_order"}"#,
                Target::Post(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::WrittenOrder,
                }),
            ),
            (
                r#"{"order":"radio","train":101,"message":"withdraw"}"#,
                Target::Post(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::Withdraw,
                }),
            ),
            (
                r#"{"order":"grade","value":2.5}"#,
                Target::Post(OperatorCommand::SetGrade {
                    grade: Grade::TwoAndHalf,
                }),
            ),
            (
                r#"{"order":"slope","section":3,"value":-25}"#,
                Target::Post(OperatorCommand::SetSlope {
                    section: 3,
                    slope: Slope::try_from(-25).expect("una rampa que se puede elegir"),
                }),
            ),
            (
                r#"{"order":"traffic","enabled":true,"minutes":10}"#,
                Target::Post(OperatorCommand::SetTraffic {
                    enabled: true,
                    interval: TrafficInterval::Ten,
                }),
            ),
            (
                r#"{"order":"factor","value":10}"#,
                Target::Factor(TimeFactor::Ten),
            ),
            (r#"{"order":"pause","paused":true}"#, Target::Pause(true)),
            (
                r#"{"order":"take_siding","train":101}"#,
                Target::Post(OperatorCommand::TakeSiding {
                    number: TrainNumber(101),
                }),
            ),
            (
                r#"{"order":"leave_siding","train":101}"#,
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
                r#"{"order":"dispatch","track":3,"kind":"alvia"}"#,
                "la vía 3 no existe",
            ),
            (r#"{"order":"dispatch","track":1,"kind":"ave"}"#, "`ave`"),
            // Las órdenes del apartadero no se pueden dar a mano por radio.
            (
                r#"{"order":"radio","train":1,"message":"leave_siding"}"#,
                "`leave_siding`",
            ),
            (r#"{"order":"radio","train":1,"message":"jump"}"#, "`jump`"),
            (
                r#"{"order":"grade","value":7}"#,
                "la pendiente de 7 ‰ no está entre las que se pueden elegir",
            ),
            (
                r#"{"order":"slope","section":0,"value":26}"#,
                "la rampa de 26 ‰ no está entre las que se pueden elegir",
            ),
            (
                r#"{"order":"traffic","enabled":true,"minutes":15}"#,
                "el intervalo de 15 min no está entre los que se pueden elegir",
            ),
            (
                r#"{"order":"factor","value":3}"#,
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
    async fn imp_11_imp_20_the_pages_and_the_state_are_served() {
        let handles = handles();
        let pages = [
            ("/", "<title>Puesto de mando</title>"),
            ("/map", "<title>Mapa de la línea</title>"),
        ];
        for (path, title) in pages {
            let response = router(Arc::clone(&handles), CancellationToken::new())
                .oneshot(
                    Request::get(path)
                        .body(Body::empty())
                        .expect("petición válida"),
                )
                .await
                .expect("el router responde");
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let bytes = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("cuerpo legible");
            assert!(String::from_utf8_lossy(&bytes).contains(title), "{path}");
        }
        let response = router(Arc::clone(&handles), CancellationToken::new())
            .oneshot(
                Request::get("/state")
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
                r#"{"order":"dispatch","track":1,"kind":"regional"}"#,
                StatusCode::NO_CONTENT,
                "",
            ),
            (
                r#"{"order":"factor","value":10}"#,
                StatusCode::NO_CONTENT,
                "",
            ),
            (
                r#"{"order":"factor","value":3}"#,
                StatusCode::UNPROCESSABLE_ENTITY,
                "el factor de tiempo «3» no es 1, 2, 5, 10 ni 50",
            ),
            (
                r#"{"order":"pause","paused":true}"#,
                StatusCode::NO_CONTENT,
                "",
            ),
            (
                r#"{"order":"pause","paused":false}"#,
                StatusCode::NO_CONTENT,
                "",
            ),
            (
                r#"{"order":"dispatch","track":7,"kind":"regional"}"#,
                StatusCode::UNPROCESSABLE_ENTITY,
                "la vía 7 no existe",
            ),
        ];
        for (body, status, text) in cases {
            let (got, answer) = send(&handles, body).await;
            assert_eq!(got, status, "{body}: {answer}");
            assert!(answer.contains(text), "{body}: {answer}");
        }
        let (status, _) = send(&handles, r#"{"order":"fly"}"#).await;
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
        let response = router(Arc::clone(handles), CancellationToken::new())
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
        send(&handles, r#"{"order":"dispatch","track":1,"kind":"alvia"}"#).await;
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

    /// Un servidor en un puerto libre, y cómo pararlo.
    async fn running(
        handles: Arc<Handles>,
    ) -> (
        SocketAddr,
        oneshot::Sender<()>,
        JoinHandle<std::io::Result<()>>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("puerto libre");
        let address = listener.local_addr().expect("dirección local");
        let (stop, stopped) = oneshot::channel::<()>();
        let server = tokio::spawn(serve(listener, handles, async {
            stopped.await.ok();
        }));
        (address, stop, server)
    }

    /// Una conexión que envía `request` y no la cierra.
    async fn client(address: SocketAddr, request: &str) -> TcpStream {
        let mut stream = TcpStream::connect(address).await.expect("conexión");
        stream
            .write_all(request.as_bytes())
            .await
            .expect("petición enviada");
        stream
    }

    /// Una página escuchando los eventos, ya con el primer panel en camino.
    async fn page(address: SocketAddr) -> TcpStream {
        let mut stream = client(address, "GET /events HTTP/1.1\r\nhost: localhost\r\n\r\n").await;
        let mut answer = [0; 64];
        assert!(stream.read(&mut answer).await.is_ok_and(|n| n > 0));
        stream
    }

    /// Con el servidor en marcha: los cuatro actores, el servidor y la tarea con la que axum
    /// espera la señal de cierre.
    const SERVING: usize = 6;

    fn alive() -> usize {
        tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks()
    }

    /// Espera, hasta 5 s, a que queden `expected` tareas.
    async fn settles_to(expected: usize) {
        let reached = tokio::time::timeout(Duration::from_secs(5), async {
            while alive() != expected {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(reached.is_ok(), "quedan {} tareas, no {expected}", alive());
    }

    #[tokio::test]
    async fn imp_16_a_page_that_leaves_frees_its_connection() {
        let handles = handles();
        let (address, stop, server) = running(Arc::clone(&handles)).await;
        settles_to(SERVING).await;
        let references = Arc::strong_count(&handles);
        let mut pages = Vec::new();
        for _ in 0..20 {
            pages.push(page(address).await);
        }
        assert!(
            alive() >= SERVING + 20,
            "una tarea por conexión: {}",
            alive()
        );
        drop(pages);
        settles_to(SERVING).await;
        assert_eq!(Arc::strong_count(&handles), references);
        stop.send(()).expect("el servidor sigue en marcha");
        assert!(matches!(server.await, Ok(Ok(()))));
    }

    #[tokio::test]
    async fn imp_15_closing_ends_the_pages_and_every_task() {
        let handles = handles();
        let (address, stop, server) = running(Arc::clone(&handles)).await;
        assert_eq!(
            handles.command(OperatorCommand::Dispatch {
                track: Track::V1,
                kind: TrainKind::Alvia,
            }),
            Ok(())
        );
        // Y el tren.
        settles_to(SERVING + 1).await;
        let mut pages = [page(address).await, page(address).await];

        stop.send(()).expect("el servidor sigue en marcha");
        let ended = tokio::time::timeout(SHUTDOWN_GRACE / 2, server).await;
        assert!(
            matches!(ended, Ok(Ok(Ok(())))),
            "no cierra sin agotar la espera: {ended:?}"
        );
        // Cada página recibe el final de su flujo, no un corte.
        for stream in &mut pages {
            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).await.expect("cierre limpio");
            assert!(rest.ends_with(b"0\r\n\r\n"), "falta el último trozo");
        }
        settles_to(0).await;
        assert_eq!(Arc::strong_count(&handles), 1);
        assert_eq!(
            handles.command(OperatorCommand::Dispatch {
                track: Track::V1,
                kind: TrainKind::Alvia,
            }),
            Err(Stopped)
        );
        assert!(
            TcpListener::bind(address).await.is_ok(),
            "el puerto queda libre"
        );
    }

    #[tokio::test]
    async fn imp_15_a_client_that_never_finishes_does_not_block_the_exit() {
        let handles = handles();
        let (address, stop, server) = running(Arc::clone(&handles)).await;
        // Una orden a medias: anuncia 100 bytes de cuerpo y envía uno.
        let _stuck = client(
            address,
            "POST /orders HTTP/1.1\r\nhost: localhost\r\ncontent-type: application/json\r\n\
             content-length: 100\r\n\r\n{",
        )
        .await;
        // La conexión ya tiene su tarea.
        settles_to(SERVING + 1).await;
        // Con el reloj en pausa, la espera máxima pasa sin esperarla de verdad.
        tokio::time::pause();
        let before = tokio::time::Instant::now();
        stop.send(()).expect("el servidor sigue en marcha");
        assert!(matches!(server.await, Ok(Ok(()))));
        assert!(before.elapsed() >= SHUTDOWN_GRACE);
        // La conexión atascada sigue: axum no deja cancelarla, y cae al acabar el runtime.
        assert_eq!(alive(), 1);
        assert_eq!(
            handles.note(LogEntry::info(handles.now(), "tarde")),
            Err(Stopped)
        );
    }

    #[tokio::test]
    async fn imp_11_the_events_push_the_panel() {
        use futures_util::StreamExt;
        let response = router(handles(), CancellationToken::new())
            .oneshot(
                Request::get("/events")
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
