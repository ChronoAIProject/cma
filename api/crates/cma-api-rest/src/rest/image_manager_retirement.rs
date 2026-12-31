use axum::{
    extract::{OriginalUri, Request},
    http::{header, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{any, get},
    Json, Router,
};
use crate::{image_manager_retirement_rules::retired_image_edge_probe, HttpProblem};

pub const REST_LINKS: HeaderValue = HeaderValue::from_static(
    "<https://spec.chrono-ai.fun/cma/1.0/conf/rest-core>; rel=\"profile\", <https://spec.chrono-ai.fun/cma/1.0/conf/responses-chat>; rel=\"profile\", </openapi.json>; rel=\"service-desc\"",
);

const CAPABILITY: &str = "/api/v1/ui/image-manager-retirement";

// formal: no decision — Append the fixed REST Link header after the inner response.
pub async fn rest_links(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().append(header::LINK, REST_LINKS);
    response
}

// formal: no decision — Attach the fixed retirement routes and Link middleware to the supplied router.
pub fn mount(app: Router) -> Router {
    Router::new()
        .route(CAPABILITY, get(retirement_capability))
        .route("/api/image-manager", any(not_found))
        .route("/api/image-manager/", any(not_found))
        .route("/api/image-manager/{*path}", any(not_found))
        .route("/image-manager/openapi.json", any(not_found))
        .route_layer(axum::middleware::from_fn(rest_links))
        .merge(app)
}

// formal: core — Preserve the existing capability response for browser and edge callers. | image_manager_retirement_rules::retired_image_edge_probe
async fn retirement_capability(OriginalUri(uri): OriginalUri) -> Response {
    let response = if retired_image_edge_probe(uri.query()) {
        StatusCode::FORBIDDEN.into_response()
    } else {
        Json(true).into_response()
    };
    no_store(response)
}

// formal: no decision — Render the fixed not-found response with the retirement cache policy.
async fn not_found() -> Response {
    no_store(HttpProblem::NotFound.into_response())
}

// formal: no decision — Attach the fixed no-store policy to the supplied response.
fn no_store(response: Response) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}
