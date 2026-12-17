//! Immutable wire documents; construction and serialization happen once per process.

use std::sync::LazyLock;

use axum::{
    body::Bytes,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use sha2::{Digest, Sha256};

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

struct CachedDocument {
    bytes: Bytes,
    etag: HeaderValue,
}

impl CachedDocument {
    fn new(document: &impl Serialize) -> Self {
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

    fn response(&self, headers: &HeaderMap) -> Response {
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
fn if_none_match(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let mut values = headers.get_all(header::IF_NONE_MATCH).iter();
    let Some(first) = values.next() else {
        return false;
    };
    let second = values.next();
    if second.is_none() && trim_ows(first.as_bytes()) == b"*" {
        return true;
    }

    let expected_opaque_tag = etag
        .as_bytes()
        .strip_prefix(b"W/")
        .unwrap_or(etag.as_bytes());
    let mut matched = false;
    for value in std::iter::once(first).chain(second).chain(values) {
        let Some(value_matched) = parse_entity_tag_list(value.as_bytes(), expected_opaque_tag)
        else {
            return false;
        };
        matched |= value_matched;
    }
    matched
}

fn parse_entity_tag_list(mut input: &[u8], expected_opaque_tag: &[u8]) -> Option<bool> {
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

/// Parses one RFC 9110 §8.8.3 `entity-tag = [ %s"W/" ] DQUOTE *etagc DQUOTE`
/// and returns `(opaque-tag, remainder)`.
fn parse_entity_tag(input: &[u8]) -> Option<(&[u8], &[u8])> {
    let opaque_start = input.strip_prefix(b"W/").unwrap_or(input);
    let body = opaque_start.strip_prefix(b"\"")?;
    for (index, &byte) in body.iter().enumerate() {
        if byte == b'"' {
            return Some((&opaque_start[..index + 2], &body[index + 1..]));
        }
        if !is_etagc(byte) {
            return None;
        }
    }
    None
}

fn is_etagc(byte: u8) -> bool {
    byte == 0x21 || (0x23..=0x7E).contains(&byte) || byte >= 0x80
}

fn trim_ows_start(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if matches!(first, b' ' | b'\t') {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn trim_ows(mut bytes: &[u8]) -> &[u8] {
    bytes = trim_ows_start(bytes);
    while let Some((&last, rest)) = bytes.split_last() {
        if matches!(last, b' ' | b'\t') {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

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
