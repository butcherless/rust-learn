//! La API para la TUI y la web (requisitos de escrutinio, «Servicio»): `GET /snapshots` devuelve en
//! JSON las 52 circunscripciones, en el orden de la tabla, y el total de España, con todo calculado.
//! `GET /` sirve la web (RN-15): una página estática que pide ese JSON cada 10 s.
//!
//! La interfaz de `GET /snapshots` es `api/openapi.json`: se genera de las anotaciones de este módulo
//! y de los tipos del contrato, y los tests la validan y comprueban que está al día.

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

use crate::application::{SnapshotSource, snapshots as consult};

/// El texto de la respuesta 503 cuando no se pueden leer los snapshots.
pub const UNAVAILABLE: &str = "no se pueden leer los snapshots";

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
    api::<S>()
        .0
        .route("/", get(|| async { Html(PAGE) }))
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
        (status = 200, description = "El escrutinio en este momento", body = Snapshots),
        (status = 503, description = "No se pueden leer los datos", body = String,
         content_type = "text/plain"),
    )
)]
async fn snapshots<S: SnapshotSource + Send + Sync + 'static>(
    State(source): State<Arc<S>>,
) -> Response {
    match consult(&*source).await {
        Ok(snapshots) => Json(snapshots).into_response(),
        Err(error) => {
            eprintln!("error: {UNAVAILABLE}: {error}");
            (StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use roas::v3_1::spec::Spec;
    use roas::validation::Validate;
    use tower::ServiceExt;

    use super::*;
    use crate::application::fakes::FakeSnapshots;
    use crate::domain::snapshot::fixtures::totals;

    async fn get(source: FakeSnapshots, uri: &str) -> (StatusCode, String) {
        let response = router(Arc::new(source))
            .oneshot(Request::get(uri).body(Body::empty()).unwrap_or_default())
            .await
            .unwrap_or_else(|never| match never {});
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap_or_default();
        (status, String::from_utf8_lossy(&body).into_owned())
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
             ACTUALIZAR_OPENAPI=1 cargo test -p escrutinio-servicio openapi"
        );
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
    async fn answers_503_when_postgres_fails_and_404_elsewhere() {
        assert_eq!(UNAVAILABLE, "no se pueden leer los snapshots");
        assert_eq!(
            get(FakeSnapshots(Err(())), "/snapshots").await,
            (StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE.to_owned())
        );
        assert_eq!(
            get(FakeSnapshots(Ok(vec![])), "/otra").await.0,
            StatusCode::NOT_FOUND
        );
    }
}
