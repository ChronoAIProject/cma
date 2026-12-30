//! Immutable wire documents; construction and serialization happen once per process.

use std::sync::LazyLock;

use axum::{http::HeaderMap, response::Response};

use crate::cached_document::CachedDocument;

type BuildDocument = fn() -> CachedDocument;

/// Cache the full and focused documents separately in the same application.
pub struct OpenApiCache {
    document: LazyLock<CachedDocument, BuildDocument>,
    agent_manager: LazyLock<CachedDocument, BuildDocument>,
}

impl OpenApiCache {
    pub const fn new(document: BuildDocument, agent_manager: BuildDocument) -> Self {
        Self {
            document: LazyLock::new(document),
            agent_manager: LazyLock::new(agent_manager),
        }
    }

    pub(super) fn document(&self, headers: &HeaderMap) -> Response {
        self.document.response(headers)
    }

    pub(super) fn agent_manager_document(&self, headers: &HeaderMap) -> Response {
        self.agent_manager.response(headers)
    }

    /// Initialize both documents on a blocking thread before accepting requests.
    /// A panic must fail startup: a poisoned cache cannot safely serve requests.
    pub fn warm(&self) {
        LazyLock::force(&self.document);
        LazyLock::force(&self.agent_manager);
    }
}
