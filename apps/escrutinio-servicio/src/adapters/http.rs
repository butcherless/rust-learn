//! La API para la TUI y la web (requisitos de escrutinio, «Servicio»): `GET /snapshots` devuelve en
//! JSON las 52 circunscripciones, en el orden de la tabla, y el total de España, con todo calculado.
//! `GET /` sirve la web (RN-15): una página estática que pide ese JSON cada 10 s.
//!
//! La interfaz de `GET /snapshots` es `api/openapi.json`: se genera de las anotaciones de este módulo
//! y de los tipos del contrato, y los tests la validan y comprueban que está al día.
//! `GET /openapi.json` sirve ese mismo documento, el del código en ejecución.

use std::error::Error;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use escrutinio_contrato::Snapshots;
use utoipa::OpenApi;
use utoipa::openapi::OpenApi as Document;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::adapters::problem::{PROBLEM_JSON, Problem, problem};
use crate::adapters::{chain, examples};
use crate::application::{SnapshotSource, StorageError, snapshots as consult};

/// El detalle de las respuestas 503 y 500, cuando no se pueden leer los snapshots.
pub const UNREADABLE: &str = "no se pueden leer los snapshots";

/// El detalle de la respuesta 404.
pub const NO_ROUTE: &str = "no existe la ruta";

/// El detalle de la respuesta 405.
pub const READ_ONLY: &str = "la ruta solo admite GET y HEAD";

/// La web: una sola página con su JavaScript, sin dependencias.
pub const PAGE: &str = include_str!("../../web/index.html");

/// Los datos generales del documento OpenAPI; las operaciones las añade [`api`].
#[derive(OpenApi)]
#[openapi(info(
    title = "escrutinio-servicio",
    description = "El escrutinio por circunscripción y el total de España."
))]
struct ApiDoc;

/// Las operaciones de la API, cada una con su ruta y su descripción OpenAPI.
fn api<S: SnapshotSource + Send + Sync + 'static>() -> (Router<Arc<S>>, Document) {
    // `routes!` no admite `snapshots::<S>`: `S` se infiere del tipo que devuelve la función.
    let (router, mut document) = OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(snapshots))
        .split_for_parts();
    // El proyecto no tiene licencia: sin esto, utoipa escribe una con el nombre vacío.
    document.info.license = None;
    (router, document)
}

pub fn router<S: SnapshotSource + Send + Sync + 'static>(source: Arc<S>) -> Router {
    let (router, document) = api::<S>();
    router
        .route("/", get(|| async { Html(PAGE) }))
        .route("/openapi.json", get(|| async move { Json(document) }))
        .fallback(|| async { problem(StatusCode::NOT_FOUND, NO_ROUTE) })
        // Después de las rutas: solo vale para las que ya están. axum añade `Allow`.
        .method_not_allowed_fallback(|| async {
            problem(StatusCode::METHOD_NOT_ALLOWED, READ_ONLY)
        })
        .with_state(source)
}

/// Consultar el escrutinio
///
/// Las 52 circunscripciones, siempre y en el orden de la tabla, y el total de España, con todo
/// calculado.
#[utoipa::path(
    get,
    path = "/snapshots",
    responses(
        (status = 200, body = Snapshots,
         description = "El escrutinio en este momento. El ejemplo, con solo Ceuta escrutada, deja \
                        dos de las 52 circunscripciones.",
         example = json!(examples::snapshots())),
        (status = 500, description = "Falló la lectura de los datos", body = Problem,
         content_type = PROBLEM_JSON,
         example = json!(examples::unreadable(StatusCode::INTERNAL_SERVER_ERROR))),
        (status = 503, description = "No se puede acceder a los datos", body = Problem,
         content_type = PROBLEM_JSON,
         example = json!(examples::unreadable(StatusCode::SERVICE_UNAVAILABLE))),
    )
)]
async fn snapshots<S: SnapshotSource + Send + Sync + 'static>(
    State(source): State<Arc<S>>,
) -> Response {
    match consult(&*source).await {
        Ok(snapshots) => Json(snapshots).into_response(),
        Err(error) => {
            eprintln!("error: {UNREADABLE}: {}", chain(&error));
            problem(status(&error), UNREADABLE)
        }
    }
}

/// El código de cada error de la aplicación: en esta capa el código es el resultado.
fn status<E: Error>(error: &StorageError<E>) -> StatusCode {
    match error {
        StorageError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        StorageError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use axum::body::{Body, to_bytes};
    use axum::http::header::{ALLOW, CONTENT_TYPE};
    use axum::http::{HeaderName, Method, Request};
    use roas::v3_1::spec::Spec;
    use roas::validation::Validate;
    use tower::ServiceExt;

    use super::*;
    use crate::application::fakes::{Down, FakeSnapshots};
    use crate::domain::snapshot::fixtures::totals;

    async fn send(source: FakeSnapshots, method: Method, uri: &str) -> Response {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .expect("request");
        router(Arc::new(source))
            .oneshot(request)
            .await
            .unwrap_or_else(|never| match never {})
    }

    async fn body_of(response: Response) -> String {
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap_or_default();
        String::from_utf8_lossy(&body).into_owned()
    }

    fn header(response: &Response, name: HeaderName) -> Option<&str> {
        response.headers().get(name)?.to_str().ok()
    }

    async fn get(source: FakeSnapshots, uri: &str) -> (StatusCode, String) {
        let response = send(source, Method::GET, uri).await;
        (response.status(), body_of(response).await)
    }

    fn with_stations() -> FakeSnapshots {
        FakeSnapshots(Ok(vec![totals("51", 96, 0)]))
    }

    fn without_stations() -> FakeSnapshots {
        FakeSnapshots(Ok(vec![]))
    }

    fn unreachable_store() -> FakeSnapshots {
        FakeSnapshots(Err(StorageError::Unavailable(Down)))
    }

    fn broken_store() -> FakeSnapshots {
        FakeSnapshots(Err(StorageError::Internal(Down)))
    }

    /// El documento OpenAPI del código, tal como se guarda en `api/openapi.json`.
    fn openapi_of_the_code() -> String {
        api::<FakeSnapshots>()
            .1
            .to_pretty_json()
            .expect("openapi json")
            + "\n"
    }

    /// Los errores de un documento según la especificación OpenAPI 3.1, cada uno con su ruta.
    fn validate(document: &str) -> Result<(), String> {
        let spec: Spec = serde_json::from_str(document).map_err(|error| error.to_string())?;
        spec.validate(Default::default(), None)
            .map_err(|error| error.to_string())
    }

    /// Valida el documento antes de compararlo o escribirlo: nunca se guarda uno inválido. Si no
    /// coincide con `api/openapi.json`, se regenera con `ACTUALIZAR_OPENAPI=1`.
    #[test]
    fn the_openapi_file_is_valid_and_the_one_of_the_code() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/api/openapi.json");
        let generated = openapi_of_the_code();
        if let Err(errors) = validate(&generated) {
            panic!("el OpenAPI no es válido, corrige el código:\n{errors}");
        }
        if std::env::var_os("ACTUALIZAR_OPENAPI").is_some() {
            std::fs::write(path, &generated).expect("write openapi.json");
        }
        let committed = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            committed == generated,
            "api/openapi.json no está al día: \
             ACTUALIZAR_OPENAPI=1 cargo test --manifest-path apps/escrutinio-servicio/Cargo.toml openapi"
        );
    }

    #[test]
    fn every_response_of_the_openapi_has_an_example() {
        let document: serde_json::Value =
            serde_json::from_str(&openapi_of_the_code()).expect("JSON document");
        let responses = document["paths"]
            .as_object()
            .expect("paths")
            .iter()
            .flat_map(|(path, item)| {
                let operations = item.as_object().expect("path item").values();
                operations.flat_map(move |operation| {
                    let responses = operation["responses"].as_object().expect("responses");
                    responses.iter().map(move |(status, response)| {
                        let content = response["content"].as_object().expect("content");
                        let example = content.values().all(|media| !media["example"].is_null());
                        (format!("{path} {status}"), example)
                    })
                })
            });
        responses.for_each(|(response, example)| assert!(example, "{response}"));
    }

    /// Sin esto, un validador que lo aceptara todo pasaría desapercibido.
    #[test]
    fn the_openapi_validation_reports_a_broken_reference() {
        let broken = openapi_of_the_code()
            .replace("#/components/schemas/Pulse", "#/components/schemas/Otro");
        let errors = validate(&broken).expect_err("a reference to a missing schema");
        assert!(
            errors.contains("`#/components/schemas/Otro` not found"),
            "{errors}"
        );
    }

    #[tokio::test]
    async fn serves_the_52_districts_and_the_total_already_calculated() {
        let (status, body) = get(FakeSnapshots(Ok(vec![totals("51", 96, 0)])), "/snapshots").await;
        assert_eq!(status, StatusCode::OK);
        let snapshots: Snapshots = serde_json::from_str(&body).expect("snapshots json");
        assert_eq!(snapshots.provinces.len(), 52);
        let ceuta = snapshots.provinces.iter().find(|p| p.province == "51");
        assert_eq!(
            ceuta.map(|p| (p.stations, p.possible, p.rejected, p.complete)),
            Some((96, 96, 0, true))
        );
        assert_eq!(
            (
                snapshots.total.stations,
                snapshots.total.possible,
                snapshots.total.complete
            ),
            (96, 60_314, false)
        );
        // Los nombres de los campos son el contrato con la TUI.
        assert!(
            body.starts_with(
                r#"{"provinces":[{"province":"15","name":"A Coruña","stations":0,"possible":"#
            ),
            "{body}"
        );
        assert!(body.ends_with(r#""total":{"stations":96,"possible":60314,"rejected":0,"complete":false,"voters":5088,"electorate":35141198,"estimated":24598816,"pulse":"steady"}}"#), "{body}");
    }

    #[tokio::test]
    async fn serves_all_the_districts_with_zeros_before_any_station() {
        let (status, body) = get(FakeSnapshots(Ok(vec![])), "/snapshots").await;
        assert_eq!(status, StatusCode::OK);
        let snapshots: Snapshots = serde_json::from_str(&body).expect("snapshots json");
        assert_eq!(snapshots.provinces.len(), 52);
        assert!(
            snapshots
                .provinces
                .iter()
                .all(|p| p.stations == 0 && !p.complete)
        );
    }

    #[tokio::test]
    async fn serves_the_web_page_that_polls_the_snapshots() {
        let (status, body) = get(FakeSnapshots(Ok(vec![])), "/").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, PAGE);
        assert!(body.starts_with("<!doctype html>"));
        // Pide el contrato y lo repite cada `cada` segundos (10 por defecto).
        assert!(body.contains(r#"fetch("/snapshots""#));
        assert!(body.contains(r#"get("cada")) || 10"#));
    }

    #[tokio::test]
    async fn serves_the_openapi_of_the_running_code() {
        let response = send(without_stations(), Method::GET, "/openapi.json").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(header(&response, CONTENT_TYPE), Some("application/json"));
        let served: serde_json::Value =
            serde_json::from_str(&body_of(response).await).expect("served JSON");
        let of_the_code: serde_json::Value =
            serde_json::from_str(&openapi_of_the_code()).expect("generated JSON");
        assert_eq!(served, of_the_code);
    }

    /// El código que corresponde a cada petición según el estándar HTTP (RFC 9110).
    #[tokio::test]
    async fn answers_with_the_status_codes_of_the_http_standard() {
        use Method as M;
        use StatusCode as S;
        #[rustfmt::skip]
        let cases = [
            ("hay datos", with_stations(), M::GET, "/snapshots", S::OK),
            ("sin mesas hay ceros que devolver: no es 204", without_stations(), M::GET, "/snapshots", S::OK),
            ("HEAD responde como GET, sin cuerpo", with_stations(), M::HEAD, "/snapshots", S::OK),
            ("no se accede a los datos, quizá por poco tiempo: no es 500", unreachable_store(), M::GET, "/snapshots", S::SERVICE_UNAVAILABLE),
            ("falla la lectura y reintentar no lo arregla: no es 503", broken_store(), M::GET, "/snapshots", S::INTERNAL_SERVER_ERROR),
            ("la web", without_stations(), M::GET, "/", S::OK),
            ("el OpenAPI, aunque no se acceda a los datos", unreachable_store(), M::GET, "/openapi.json", S::OK),
            ("no hay tal ruta", without_stations(), M::GET, "/otra", S::NOT_FOUND),
            ("solo se lee: no es 404", without_stations(), M::POST, "/snapshots", S::METHOD_NOT_ALLOWED),
            ("solo se lee", without_stations(), M::PUT, "/snapshots", S::METHOD_NOT_ALLOWED),
            ("solo se lee", without_stations(), M::PATCH, "/snapshots", S::METHOD_NOT_ALLOWED),
            ("solo se lee", without_stations(), M::DELETE, "/snapshots", S::METHOD_NOT_ALLOWED),
            ("la web solo se lee", without_stations(), M::POST, "/", S::METHOD_NOT_ALLOWED),
            ("el OpenAPI solo se lee", without_stations(), M::POST, "/openapi.json", S::METHOD_NOT_ALLOWED),
        ];
        for (name, source, method, uri, expected) in cases {
            let case = format!("{method} {uri}: {name}");
            let is_head = method == Method::HEAD;
            let response = send(source, method, uri).await;
            assert_eq!(response.status(), expected, "{case}");
            let is_error = expected.is_client_error() || expected.is_server_error();
            // Todo error es un Problem Details (RFC 9457).
            if is_error {
                let content_type = header(&response, CONTENT_TYPE);
                assert_eq!(content_type, Some(PROBLEM_JSON), "{case}");
            }
            // Un 405 tiene que decir en `Allow` qué métodos se admiten.
            if expected == StatusCode::METHOD_NOT_ALLOWED {
                assert_eq!(header(&response, ALLOW), Some("GET,HEAD"), "{case}");
            }
            let body = body_of(response).await;
            if is_head {
                assert_eq!(body, "", "{case}");
            }
            if is_error {
                let problem: serde_json::Value = serde_json::from_str(&body).expect("problem json");
                assert_eq!(problem["status"], expected.as_u16(), "{case}");
            }
        }
    }

    /// El documento declara cada código, con su tipo de contenido, que devuelve `GET /snapshots`, y
    /// ninguno más.
    #[tokio::test]
    async fn the_openapi_declares_the_status_codes_of_get_snapshots() {
        let mut answered = BTreeSet::new();
        let sources = [
            with_stations(),
            without_stations(),
            unreachable_store(),
            broken_store(),
        ];
        for source in sources {
            let response = send(source, Method::GET, "/snapshots").await;
            let media_type = header(&response, CONTENT_TYPE)
                .and_then(|value| value.split(';').next())
                .unwrap_or_default()
                .to_owned();
            answered.insert((response.status().as_str().to_owned(), media_type));
        }
        let document: serde_json::Value =
            serde_json::from_str(&openapi_of_the_code()).expect("openapi json");
        let declared: BTreeSet<(String, String)> =
            document["paths"]["/snapshots"]["get"]["responses"]
                .as_object()
                .into_iter()
                .flatten()
                .flat_map(|(status, response)| {
                    // Una respuesta declarada sin contenido también cuenta.
                    let media_types = response["content"].as_object().map_or_else(
                        || vec![String::new()],
                        |content| content.keys().cloned().collect(),
                    );
                    media_types
                        .into_iter()
                        .map(|media_type| (status.clone(), media_type))
                })
                .collect();
        assert_eq!(answered, declared, "(devueltos, declarados)");
    }

    /// El cuerpo completo de cada error: es el contrato con quien consume la API.
    #[tokio::test]
    async fn answers_each_error_with_its_problem_details() {
        assert_eq!(UNREADABLE, "no se pueden leer los snapshots");
        let cases = [
            (
                unreachable_store(),
                Method::GET,
                "/snapshots",
                r#"{"type":"about:blank","title":"Service Unavailable","status":503,"detail":"no se pueden leer los snapshots"}"#,
            ),
            (
                broken_store(),
                Method::GET,
                "/snapshots",
                r#"{"type":"about:blank","title":"Internal Server Error","status":500,"detail":"no se pueden leer los snapshots"}"#,
            ),
            (
                without_stations(),
                Method::GET,
                "/otra",
                r#"{"type":"about:blank","title":"Not Found","status":404,"detail":"no existe la ruta"}"#,
            ),
            (
                without_stations(),
                Method::POST,
                "/snapshots",
                r#"{"type":"about:blank","title":"Method Not Allowed","status":405,"detail":"la ruta solo admite GET y HEAD"}"#,
            ),
        ];
        for (source, method, uri, expected) in cases {
            let response = send(source, method, uri).await;
            assert_eq!(body_of(response).await, expected, "{uri}");
        }
    }
}
