//! Composition of the resource, conversation and tool contracts.

#[cfg(not(test))]
pub use cma_api_rest::rest::*;

pub mod openapi;
pub mod openapi_cache;

use axum::{http::HeaderMap, response::Response, routing::get, Router};

async fn openapi_document(headers: HeaderMap) -> Response {
    openapi_cache::document(&headers)
}

async fn agent_manager_openapi_document(headers: HeaderMap) -> Response {
    openapi_cache::agent_manager_document(&headers)
}

/// Public router for health-independent discovery infrastructure.
pub fn router() -> Router {
    crate::rest::discovery_router()
        .route("/openapi.json", get(openapi_document))
        .route(
            "/agent-manager/openapi.json",
            get(agent_manager_openapi_document),
        )
}
