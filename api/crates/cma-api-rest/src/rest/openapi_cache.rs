//! Immutable wire documents; construction and serialization happen once per process.

use std::sync::LazyLock;

use axum::{http::HeaderMap, response::Response};
use cma_api_rest::cached_document::CachedDocument;

#[cfg(test)]
use {
    axum::{
        body::Bytes,
        http::{header, HeaderValue, StatusCode},
    },
    cma_api_rest::cached_document::{if_none_match, parse_entity_tag_list},
    serde::Serialize,
    sha2::{Digest, Sha256},
};

use super::openapi;

static DOCUMENT: LazyLock<CachedDocument> = LazyLock::new(|| {
    #[cfg(test)]
    tests::DOCUMENT_BUILDS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    CachedDocument::new(&openapi::document())
});
static AGENT_MANAGER_DOCUMENT: LazyLock<CachedDocument> = LazyLock::new(|| {
    #[cfg(test)]
    tests::AGENT_MANAGER_BUILDS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    CachedDocument::new(&openapi::agent_manager_document())
});

pub(super) fn document(headers: &HeaderMap) -> Response {
    DOCUMENT.response(headers)
}

pub(super) fn agent_manager_document(headers: &HeaderMap) -> Response {
    AGENT_MANAGER_DOCUMENT.response(headers)
}

/// Initialize both documents on a blocking thread before accepting requests.
/// A panic must fail startup: a poisoned cache cannot safely serve requests.
pub fn warm() {
    LazyLock::force(&DOCUMENT);
    LazyLock::force(&AGENT_MANAGER_DOCUMENT);
}

#[cfg(test)]
mod gzip_proxy;
#[cfg(test)]
mod tests;
