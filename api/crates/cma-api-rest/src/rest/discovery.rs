//! HTTP routes for the cached public interface documents.

use axum::{extract::State, http::HeaderMap, response::Response, routing::get, Router};

use super::{discovery_router, openapi_cache::OpenApiCache};

async fn openapi_document(
    State(cache): State<&'static OpenApiCache>,
    headers: HeaderMap,
) -> Response {
    cache.document(&headers)
}

async fn agent_manager_openapi_document(
    State(cache): State<&'static OpenApiCache>,
    headers: HeaderMap,
) -> Response {
    cache.agent_manager_document(&headers)
}

/// Mount the public discovery routes with the application's document cache.
pub fn discovery_documents(cache: &'static OpenApiCache) -> Router {
    discovery_router().merge(
        Router::new()
            .route("/openapi.json", get(openapi_document))
            .route(
                "/agent-manager/openapi.json",
                get(agent_manager_openapi_document),
            )
            .with_state(cache),
    )
}
