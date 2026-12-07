//! El adaptador web (IMP-11): `GET /` sirve la página, `GET /eventos` empuja el panel cada 250 ms
//! de tiempo real como Server-Sent Events, `GET /estado` lo da una vez y `POST /ordenes` recibe las órdenes del operador. La
//! página solo pinta lo que calcula [`crate::view`] y envía órdenes; no decide nada.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{Json, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::Stream;
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio::time::MissedTickBehavior;

use crate::domain::line::{CantonId, Track};
use crate::domain::log::LogEntry;
use crate::domain::post::OperatorCommand;
use crate::domain::radio::Order;
use crate::domain::rolling_stock::TrainKind;
use crate::domain::train_id::TrainNumber;
use crate::runtime::Handles;
use crate::runtime::clock::FACTORS;
use crate::view::{Panel, kind_from_code, panel};

/// El periodo de refresco del panel, en tiempo real (especificación, Parámetros).
pub const PANEL_PERIOD: Duration = Duration::from_millis(250);

const INDEX: &str = include_str!("../web/index.html");

/// Una orden de la página. Los nombres son los del JSON que envía.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "orden", rename_all = "snake_case", deny_unknown_fields)]
pub enum WebOrder {
    Expedir {
        via: u8,
        tipo: String,
    },
    Insertar {
        via: u8,
        canton: usize,
        tipo: String,
    },
    Bloqueo {
        via: u8,
        canton: usize,
    },
    Zs1 {
        via: u8,
        canton: usize,
    },
    Radio {
        tren: u32,
        mensaje: String,
    },
    Pendiente {
        valor: f64,
    },
    Trafico {
        activo: bool,
        minutos: i64,
    },
    Factor {
        valor: f64,
    },
    Pausa {
        activa: bool,
    },
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum WebError {
    #[error("la vía {0} no existe")]
    Track(u8),
    #[error("el tipo de tren «{0}» no existe")]
    Kind(String),
    #[error("la orden de radio «{0}» no existe")]
    Radio(String),
    #[error("el factor de tiempo ×{0} no está permitido")]
    Factor(f64),
    #[error("la simulación ha terminado")]
    Stopped,
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        let status = match self {
            WebError::Stopped => StatusCode::SERVICE_UNAVAILABLE,
            WebError::Track(_) | WebError::Kind(_) | WebError::Radio(_) | WebError::Factor(_) => {
                StatusCode::BAD_REQUEST
            }
        };
        (status, self.to_string()).into_response()
    }
}

fn track(number: u8) -> Result<Track, WebError> {
    Track::ALL
        .into_iter()
        .find(|t| t.number() == number)
        .ok_or(WebError::Track(number))
}

fn kind(code: &str) -> Result<TrainKind, WebError> {
    kind_from_code(code).ok_or_else(|| WebError::Kind(code.to_string()))
}

fn radio_order(code: &str) -> Result<Order, WebError> {
    match code {
        "parar" => Ok(Order::Stop),
        "continuar" => Ok(Order::Proceed),
        "orden_escrita" => Ok(Order::WrittenOrder),
        "retirar" => Ok(Order::Withdraw),
        other => Err(WebError::Radio(other.to_string())),
    }
}

/// Lo que la página pide al puesto, o `None` si es una orden del reloj.
pub fn command(order: &WebOrder) -> Result<Option<OperatorCommand>, WebError> {
    Ok(match order {
        WebOrder::Expedir { via, tipo } => Some(OperatorCommand::Dispatch {
            track: track(*via)?,
            kind: kind(tipo)?,
        }),
        WebOrder::Insertar { via, canton, tipo } => Some(OperatorCommand::Insert {
            track: track(*via)?,
            canton: CantonId(*canton),
            kind: kind(tipo)?,
        }),
        WebOrder::Bloqueo { via, canton } => Some(OperatorCommand::ToggleBlock {
            track: track(*via)?,
            canton: CantonId(*canton),
        }),
        WebOrder::Zs1 { via, canton } => Some(OperatorCommand::ToggleZs1 {
            track: track(*via)?,
            protects: CantonId(*canton),
        }),
        WebOrder::Radio { tren, mensaje } => Some(OperatorCommand::Radio {
            number: TrainNumber(*tren),
            order: radio_order(mensaje)?,
        }),
        WebOrder::Pendiente { valor } => Some(OperatorCommand::SetGrade { grade: *valor }),
        WebOrder::Trafico { activo, minutos } => Some(OperatorCommand::SetTraffic {
            enabled: *activo,
            minutes: *minutos,
        }),
        WebOrder::Factor { .. } | WebOrder::Pausa { .. } => None,
    })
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

/// Aplica una orden: las del reloj aquí, las demás en el puesto.
pub fn apply(handles: &Handles, order: &WebOrder) -> Result<(), WebError> {
    let sent = match (order, command(order)?) {
        (_, Some(command)) => handles.command(command),
        (WebOrder::Factor { valor }, None) => {
            if !FACTORS.contains(valor) {
                return Err(WebError::Factor(*valor));
            }
            handles.clock.set_factor(*valor);
            handles.note(LogEntry::info(
                handles.now(),
                format!("Factor de tiempo ×{valor}"),
            ))
        }
        (WebOrder::Pausa { activa }, None) => {
            handles.clock.set_paused(*activa);
            let text = if *activa {
                "Simulación en pausa"
            } else {
                "Simulación reanudada"
            };
            handles.note(LogEntry::info(handles.now(), text))
        }
        (
            WebOrder::Expedir { .. }
            | WebOrder::Insertar { .. }
            | WebOrder::Bloqueo { .. }
            | WebOrder::Zs1 { .. }
            | WebOrder::Radio { .. }
            | WebOrder::Pendiente { .. }
            | WebOrder::Trafico { .. },
            None,
        ) => true,
    };
    if sent { Ok(()) } else { Err(WebError::Stopped) }
}

async fn index() -> Html<&'static str> {
    Html(INDEX)
}

async fn state(State(handles): State<Arc<Handles>>) -> axum::Json<Panel> {
    axum::Json(snapshot(&handles))
}

async fn orders(
    State(handles): State<Arc<Handles>>,
    Json(order): Json<WebOrder>,
) -> Result<StatusCode, WebError> {
    apply(&handles, &order).map(|()| StatusCode::NO_CONTENT)
}

/// Empuja el panel mientras la página escuche. Un cliente lento solo retrasa su propio flujo: si
/// se pierden ticks, el siguiente envía el panel más reciente.
async fn events(
    State(handles): State<Arc<Handles>>,
) -> Sse<impl Stream<Item = Result<Event, axum::Error>>> {
    let mut tick = tokio::time::interval(PANEL_PERIOD);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    Sse::new(futures_util::stream::unfold(
        (tick, handles),
        |(mut tick, handles)| async move {
            tick.tick().await;
            let event = Event::default().json_data(snapshot(&handles));
            Some((event, (tick, handles)))
        },
    ))
}

pub fn router(handles: Arc<Handles>) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/estado", get(state))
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
    use crate::domain::line::Line;
    use crate::domain::train::DriverParams;
    use crate::runtime::{Config, start};
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use tower::ServiceExt;

    fn handles() -> Arc<Handles> {
        Arc::new(start(Config {
            line: Arc::new(
                Line::madrid_sevilla().expect("la línea de la especificación es válida"),
            ),
            start: "2026-12-07T05:00:00Z".parse().expect("hora válida"),
            factor: 1.0,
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
    fn web_orders_map_to_operator_commands() {
        let cases = [
            (
                r#"{"orden":"expedir","via":1,"tipo":"alvia"}"#,
                Some(OperatorCommand::Dispatch {
                    track: Track::V1,
                    kind: TrainKind::Alvia,
                }),
            ),
            (
                r#"{"orden":"insertar","via":2,"canton":9,"tipo":"coal"}"#,
                Some(OperatorCommand::Insert {
                    track: Track::V2,
                    canton: CantonId(9),
                    kind: TrainKind::Coal,
                }),
            ),
            (
                r#"{"orden":"bloqueo","via":1,"canton":3}"#,
                Some(OperatorCommand::ToggleBlock {
                    track: Track::V1,
                    canton: CantonId(3),
                }),
            ),
            (
                r#"{"orden":"zs1","via":2,"canton":4}"#,
                Some(OperatorCommand::ToggleZs1 {
                    track: Track::V2,
                    protects: CantonId(4),
                }),
            ),
            (
                r#"{"orden":"radio","tren":101,"mensaje":"parar"}"#,
                Some(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::Stop,
                }),
            ),
            (
                r#"{"orden":"radio","tren":101,"mensaje":"continuar"}"#,
                Some(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::Proceed,
                }),
            ),
            (
                r#"{"orden":"radio","tren":101,"mensaje":"orden_escrita"}"#,
                Some(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::WrittenOrder,
                }),
            ),
            (
                r#"{"orden":"radio","tren":101,"mensaje":"retirar"}"#,
                Some(OperatorCommand::Radio {
                    number: TrainNumber(101),
                    order: Order::Withdraw,
                }),
            ),
            (
                r#"{"orden":"pendiente","valor":2.5}"#,
                Some(OperatorCommand::SetGrade { grade: 2.5 }),
            ),
            (
                r#"{"orden":"trafico","activo":true,"minutos":10}"#,
                Some(OperatorCommand::SetTraffic {
                    enabled: true,
                    minutes: 10,
                }),
            ),
            (r#"{"orden":"factor","valor":10}"#, None),
            (r#"{"orden":"pausa","activa":true}"#, None),
        ];
        cases.into_iter().for_each(|(json, expected)| {
            let order: WebOrder = serde_json::from_str(json).expect(json);
            assert_eq!(command(&order), Ok(expected), "{json}");
        });
    }

    #[test]
    fn bad_codes_are_rejected() {
        let cases = [
            (
                r#"{"orden":"expedir","via":3,"tipo":"alvia"}"#,
                WebError::Track(3),
            ),
            (
                r#"{"orden":"expedir","via":1,"tipo":"ave"}"#,
                WebError::Kind(String::from("ave")),
            ),
            (
                r#"{"orden":"radio","tren":1,"mensaje":"saltar"}"#,
                WebError::Radio(String::from("saltar")),
            ),
        ];
        cases.into_iter().for_each(|(json, expected)| {
            let order: WebOrder = serde_json::from_str(json).expect(json);
            assert_eq!(command(&order), Err(expected), "{json}");
        });
        assert_eq!(
            WebError::Kind(String::from("ave")).to_string(),
            "el tipo de tren «ave» no existe"
        );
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
                StatusCode::BAD_REQUEST,
                "el factor de tiempo ×3 no está permitido",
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
                StatusCode::BAD_REQUEST,
                "la vía 7 no existe",
            ),
        ];
        for (body, status, text) in cases {
            assert_eq!(
                send(&handles, body).await,
                (status, text.to_string()),
                "{body}"
            );
        }
        let (status, _) = send(&handles, r#"{"orden":"volar"}"#).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let panel = snapshot(&handles);
        assert_eq!(panel.header.factor, 10.0);
        assert!(!panel.header.paused);
        assert_eq!(panel.indicators.trains, 1);
        let log: Vec<&str> = panel.log.iter().map(|l| l.text.as_str()).collect();
        assert!(log.contains(&"Factor de tiempo ×10"), "{log:?}");
        assert!(log.contains(&"Simulación en pausa"));
        assert!(log.contains(&"Simulación reanudada"));
    }

    #[test]
    fn a_stopped_simulation_answers_unavailable() {
        assert_eq!(
            WebError::Stopped.into_response().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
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
        let json = first
            .strip_prefix("data: ")
            .and_then(|s| s.strip_suffix("\n\n"))
            .expect("un evento de datos");
        let json: serde_json::Value = serde_json::from_str(json).expect("JSON válido");
        assert_eq!(json["indicators"]["trains"], 0);
        assert!(next().await.starts_with("data: {"));
    }
}
