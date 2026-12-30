use crate::HttpProblem;
use axum::{
    extract::{OriginalUri, Request},
    http::{header, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{any, get},
    Json, Router,
};

pub const REST_LINKS: HeaderValue = HeaderValue::from_static(
    "<https://spec.chrono-ai.fun/cma/1.0/conf/rest-core>; rel=\"profile\", <https://spec.chrono-ai.fun/cma/1.0/conf/responses-chat>; rel=\"profile\", </openapi.json>; rel=\"service-desc\"",
);

pub async fn rest_links(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().append(header::LINK, REST_LINKS);
    response
}

const CAPABILITY: &str = "/api/v1/ui/image-manager-retirement";

pub fn mount(app: Router) -> Router {
    Router::new()
        .route(
            CAPABILITY,
            get(|OriginalUri(uri): OriginalUri| async move {
                // Older edge and browser builds still read this capability.
                let response = if crate::retired_image_edge_probe(uri.query()) {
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
        .route_layer(axum::middleware::from_fn(rest_links))
        .merge(app)
}

async fn not_found() -> Response {
    no_store(HttpProblem::NotFound.into_response())
}

fn no_store(response: Response) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

#[cfg(test)]
mod tests;
