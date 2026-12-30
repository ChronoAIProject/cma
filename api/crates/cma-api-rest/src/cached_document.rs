//! Immutable JSON documents and their HTTP validators.

use axum::{
    body::Bytes,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub use crate::parse_entity_tag_list;

use crate::{cache_response, validator_fields};

pub struct CachedDocument {
    bytes: Bytes,
    etag: HeaderValue,
}

impl CachedDocument {
    pub fn new(document: &impl Serialize) -> Self {
        let mut document = serde_json::to_value(document).expect("public OpenAPI serializes");
        document.sort_all_objects();
        let bytes = serde_json::to_vec(&document).expect("public OpenAPI serializes");
        let etag = format!("\"{:x}\"", Sha256::digest(&bytes))
            .parse()
            .expect("a quoted SHA-256 is a valid ETag");
        Self {
            bytes: bytes.into(),
            etag,
        }
    }

    /// Bytes of the canonical representation.
    // formal: no decision — Borrow the stored representation.
    pub fn bytes(&self) -> &Bytes {
        &self.bytes
    }

    /// Entity tag of the canonical representation.
    // formal: no decision — Borrow the stored entity tag.
    pub fn etag(&self) -> &HeaderValue {
        &self.etag
    }

    // formal: core — Axum response construction and HeaderMap writes apply the cache plan. | entity_tag::cache_response
    pub fn response(&self, headers: &HeaderMap) -> Response {
        let matched = if_none_match(headers, &self.etag);
        let plan = cache_response(matched, &self.bytes, self.etag.as_bytes());
        let mut response = match plan.body {
            Some(bytes) => self.bytes.slice_ref(bytes).into_response(),
            None => StatusCode::NOT_MODIFIED.into_response(),
        };
        *response.status_mut() = StatusCode::from_u16(plan.status).expect("fixed cache status");
        let headers = response.headers_mut();
        if let Some(content_type) = plan.content_type {
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        }
        headers.insert(header::ETAG, self.etag.clone());
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(plan.cache_control),
        );
        response
    }
}

/// Evaluates `If-None-Match` using RFC 9110 §13.1.2 / §8.8.3.2 weak comparison.
/// Returns `false` (serve full representation) when the header is absent,
/// malformed, or does not match `etag`.
// formal: core — Gather all HeaderMap values in wire order. | entity_tag::validator_fields
pub fn if_none_match(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let fields: Vec<_> = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .map(HeaderValue::as_bytes)
        .collect();
    validator_fields(&fields, etag.as_bytes())
}
