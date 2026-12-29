//! Immutable JSON documents and their HTTP validators.

use axum::{
    body::Bytes,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{entity_tag_wildcard, parse_entity_tag, revalidate, trim_ows_start};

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

    // formal: open — Use the matching validator to choose 304 or 200 with its document.
    pub fn response(&self, headers: &HeaderMap) -> Response {
        let matched = if_none_match(headers, &self.etag);
        let mut response = if matched {
            StatusCode::NOT_MODIFIED.into_response()
        } else {
            self.bytes.clone().into_response()
        };
        let headers = response.headers_mut();
        if !matched {
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
        }
        headers.insert(header::ETAG, self.etag.clone());
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        response
    }
}

/// Evaluates `If-None-Match` using RFC 9110 §13.1.2 / §8.8.3.2 weak comparison.
/// Returns `false` (serve full representation) when the header is absent,
/// malformed, or does not match `etag`.
// formal: open — Extract the weak validator, recognize a lone wildcard, and apply list precedence.
pub fn if_none_match(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let mut values = headers.get_all(header::IF_NONE_MATCH).iter();
    let Some(first) = values.next() else {
        return false;
    };
    let second = values.next();
    if entity_tag_wildcard(first.as_bytes(), second.is_none()) {
        return true;
    }

    let expected_opaque_tag = etag
        .as_bytes()
        .strip_prefix(b"W/")
        .unwrap_or(etag.as_bytes());
    let matched =
        std::iter::once(first)
            .chain(second)
            .chain(values)
            .try_fold(false, |matched, value| {
                Some(parse_entity_tag_list(value.as_bytes(), expected_opaque_tag)? || matched)
            });
    revalidate(matched.is_none(), matched.unwrap_or_default())
}

// formal: open — Parse every list member and ignore empty elements, including after a match.
pub fn parse_entity_tag_list(mut input: &[u8], expected_opaque_tag: &[u8]) -> Option<bool> {
    let mut matched = false;
    loop {
        input = trim_ows_start(input);
        if input.is_empty() {
            return Some(matched);
        }
        if let Some(after_comma) = input.strip_prefix(b",") {
            input = after_comma;
            continue;
        }
        let (opaque_tag, rest) = parse_entity_tag(input)?;
        if opaque_tag == expected_opaque_tag {
            matched = true;
        }
        let rest = trim_ows_start(rest);
        if rest.is_empty() {
            return Some(matched);
        }
        input = rest.strip_prefix(b",")?;
    }
}
