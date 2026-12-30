//! Composition of the resource, conversation and tool contracts.

#[cfg(not(test))]
pub use cma_api_rest::rest::*;

#[path = "rest/openapi.rs"]
pub mod openapi;
pub mod openapi_cache {
    use super::openapi;
    use cma_api_rest::{cached_document::CachedDocument, rest::OpenApiCache};

    pub(super) static CACHE: OpenApiCache = OpenApiCache::new(
        || {
            #[cfg(test)]
            super::openapi_cache_tests::DOCUMENT_BUILDS
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            CachedDocument::new(&openapi::document())
        },
        || {
            #[cfg(test)]
            super::openapi_cache_tests::AGENT_MANAGER_BUILDS
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            CachedDocument::new(&openapi::agent_manager_document())
        },
    );

    /// Initialize both composed OpenAPI documents before accepting requests.
    pub fn warm() {
        CACHE.warm();
    }
}

#[cfg(test)]
#[path = "rest/openapi_cache/tests.rs"]
mod openapi_cache_tests;

/// Public router for health-independent discovery infrastructure.
pub fn router() -> axum::Router {
    cma_api_rest::rest::discovery_documents(&openapi_cache::CACHE)
}
