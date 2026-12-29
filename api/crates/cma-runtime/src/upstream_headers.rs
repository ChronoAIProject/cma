use axum::http::{header, HeaderMap, HeaderValue};

// formal: blocked — Read the normalized Content-Encoding field from the HTTP header map. | proxy_content_encoding_contract
pub(crate) fn encoded(headers: &HeaderMap) -> bool {
    cma_runtime::enforcement::proxy_content_encoded(
        headers
            .get(header::CONTENT_ENCODING)
            .map(HeaderValue::as_bytes),
    )
}

pub(crate) fn headers_contain(headers: &HeaderMap, credential: &[u8]) -> bool {
    headers.iter().any(|(name, value)| {
        crate::upstream_guard::contains(name.as_str().as_bytes(), credential)
            || crate::upstream_guard::contains(value.as_bytes(), credential)
    })
}

pub(crate) fn copy_request_headers(source: &HeaderMap, target: &mut HeaderMap) {
    for (name, value) in source {
        if !owned_header(name.as_str())
            && name.as_str() != super::github_scope::SOURCE_AUTHORITY_HEADER
        {
            target.insert(name, value.clone());
        }
    }
    target.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
}

pub(crate) fn copy_response_headers(source: &HeaderMap, target: &mut HeaderMap) {
    for (name, value) in source {
        if !hop_header(name.as_str()) && name != header::CONTENT_LENGTH {
            target.insert(name, value.clone());
        }
    }
}

// formal: blocked — Project the HTTP library's normalized field name. | proxy_header_contract
fn owned_header(name: &str) -> bool {
    cma_runtime::enforcement::proxy_header(name.as_bytes()).0
}

// formal: blocked — Project the HTTP library's normalized field name. | proxy_header_contract
fn hop_header(name: &str) -> bool {
    cma_runtime::enforcement::proxy_header(name.as_bytes()).1
}
