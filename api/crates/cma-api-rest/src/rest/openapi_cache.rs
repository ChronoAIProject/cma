//! Immutable wire documents; construction and serialization happen once per process.

use std::sync::LazyLock;

use axum::{http::HeaderMap, response::Response};

use crate::{cached_document::CachedDocument, openapi_cache_rules::openapi_warm_slots};

type BuildDocument = fn() -> CachedDocument;

/// Cache the full and focused documents separately in the same application.
pub struct OpenApiCache {
    document: LazyLock<CachedDocument, BuildDocument>,
    agent_manager: LazyLock<CachedDocument, BuildDocument>,
}

impl OpenApiCache {
    // formal: no decision — Assign each supplied builder to its own lazy document slot.
    pub const fn new(document: BuildDocument, agent_manager: BuildDocument) -> Self {
        Self {
            document: LazyLock::new(document),
            agent_manager: LazyLock::new(agent_manager),
        }
    }

    // formal: core — Force the full LazyLock and serve it with the original header map. | entity_tag::cache_response
    pub(super) fn document(&self, headers: &HeaderMap) -> Response {
        self.document.response(headers)
    }

    // formal: core — Force the focused LazyLock and serve it with the original header map. | entity_tag::cache_response
    pub(super) fn agent_manager_document(&self, headers: &HeaderMap) -> Response {
        self.agent_manager.response(headers)
    }

    /// Initialize both documents on a blocking thread before accepting requests.
    /// A panic must fail startup: a poisoned cache cannot safely serve requests.
    // formal: core — Force the full and focused lazy slots in their original order. | openapi_cache_rules::openapi_warm_slots
    pub fn warm(&self) {
        let (first, second) = openapi_warm_slots(&self.document, &self.agent_manager);
        LazyLock::force(first);
        LazyLock::force(second);
    }
}
