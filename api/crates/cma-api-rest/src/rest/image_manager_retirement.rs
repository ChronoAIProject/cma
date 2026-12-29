use super::HttpProblem;
use axum::{
    extract::OriginalUri,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{any, get},
    Json, Router,
};

const CAPABILITY: &str = "/api/v1/ui/image-manager-retirement";

/// Keep the retirement capability and retired routes available to older clients.
pub fn router() -> Router {
    Router::new()
        .route(
            CAPABILITY,
            get(|OriginalUri(uri): OriginalUri| async move {
                // Older edge and browser builds still read this capability.
                let response = if uri.query() == Some("edge") {
                    StatusCode::FORBIDDEN.into_response()
                } else {
                    Json(true).into_response()
                };
                no_store(response)
            }),
        )
        .route("/api/image-manager", any(not_found))
        .route("/api/image-manager/", any(not_found))
        .route("/api/image-manager/{*path}", any(not_found))
        .route("/image-manager/openapi.json", any(not_found))
}

async fn not_found() -> Response {
    no_store(HttpProblem::NotFound.into_response())
}

fn no_store(response: Response) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}
