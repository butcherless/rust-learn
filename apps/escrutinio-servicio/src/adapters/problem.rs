//! El cuerpo de las respuestas de error de la API: Problem Details (RFC 9457), con el tipo de
//! contenido [`PROBLEM_JSON`].

use axum::Json;
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa::ToSchema;

/// El tipo de contenido de un [`Problem`].
pub const PROBLEM_JSON: &str = "application/problem+json";

/// Un error de la API (Problem Details, RFC 9457).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Problem {
    /// El tipo de problema: `about:blank`, el que no añade nada al código de estado.
    #[serde(rename = "type")]
    kind: &'static str,
    /// El nombre estándar del código de estado.
    title: &'static str,
    /// El código de estado.
    status: u16,
    /// Qué ha pasado.
    detail: &'static str,
}

impl Problem {
    /// El problema de ese código y ese detalle.
    pub fn new(status: StatusCode, detail: &'static str) -> Self {
        Self {
            kind: "about:blank",
            title: status.canonical_reason().unwrap_or_default(),
            status: status.as_u16(),
            detail,
        }
    }
}

/// La respuesta de error con ese código y ese detalle.
pub fn problem(status: StatusCode, detail: &'static str) -> Response {
    let body = Problem::new(status, detail);
    // La cabecera va después de `Json`, que pondría `application/json`.
    (status, [(CONTENT_TYPE, PROBLEM_JSON)], Json(body)).into_response()
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;

    use super::*;

    #[tokio::test]
    async fn answers_with_the_members_of_rfc_9457() {
        let response = problem(StatusCode::SERVICE_UNAVAILABLE, "algo falla");
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let content_types: Vec<_> = response.headers().get_all(CONTENT_TYPE).iter().collect();
        assert_eq!(content_types, ["application/problem+json"]);
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap_or_default();
        assert_eq!(
            String::from_utf8_lossy(&body),
            r#"{"type":"about:blank","title":"Service Unavailable","status":503,"detail":"algo falla"}"#
        );
    }
}
