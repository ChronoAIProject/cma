use axum::http::{header, HeaderMap, HeaderValue};
use cma_runtime::enforcement::{exact_bytes, proxy_header};

// formal: blocked — Read Content-Encoding from the HTTP HeaderMap before the checked encoding rule. | proxy_content_encoding_contract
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

// formal: blocked — Read and write the HTTP HeaderMap using the checked request and exact-byte selectors. | proxy_header_contract
pub(crate) fn copy_request_headers(source: &HeaderMap, target: &mut HeaderMap) {
    for (name, value) in source {
        let name_bytes = name.as_str().as_bytes();
        if !proxy_header(name_bytes).0
            && !exact_bytes(
                name_bytes,
                super::github_scope::SOURCE_AUTHORITY_HEADER.as_bytes(),
            )
        {
            target.insert(name, value.clone());
        }
    }
    target.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
}

// formal: blocked — Read and write the HTTP HeaderMap using the checked response and exact-byte selectors. | proxy_header_contract
pub(crate) fn copy_response_headers(source: &HeaderMap, target: &mut HeaderMap) {
    for (name, value) in source {
        let name_bytes = name.as_str().as_bytes();
        if !proxy_header(name_bytes).1
            && !exact_bytes(name_bytes, header::CONTENT_LENGTH.as_str().as_bytes())
        {
            target.insert(name, value.clone());
        }
    }
}
