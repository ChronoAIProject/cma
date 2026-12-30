use axum::http::{header, HeaderMap, HeaderName, HeaderValue};
use cma_runtime::upstream_policy::{
    keep_upstream_response_header, plan_upstream_request_header, UpstreamRequestHeader,
};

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

// formal: blocked — http::HeaderMap applies upstream_policy::plan_upstream_request_header to the output fields. | upstream_policy::upstream_request_headers_omit_authority_and_force_identity_at_end
pub(crate) fn copy_request_headers(source: &HeaderMap, target: &mut HeaderMap) {
    for (name, value) in source {
        if matches!(
            plan_upstream_request_header(Some(name.as_str().as_bytes())),
            UpstreamRequestHeader::Copy
        ) {
            target.insert(name, value.clone());
        }
    }
    if let UpstreamRequestHeader::FinalEncoding { name, value } = plan_upstream_request_header(None)
    {
        target.insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
}

// formal: blocked — http::HeaderMap applies upstream_policy::keep_upstream_response_header to the output fields. | upstream_policy::upstream_response_headers_do_not_forward_content_length_or_hop_fields
pub(crate) fn copy_response_headers(source: &HeaderMap, target: &mut HeaderMap) {
    for (name, value) in source {
        let name_bytes = name.as_str().as_bytes();
        if keep_upstream_response_header(name_bytes) {
            target.insert(name, value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_copy_forwards_only_admitted_fields_and_forces_identity() {
        let mut request = HeaderMap::new();
        request.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
        request.insert(header::AUTHORIZATION, HeaderValue::from_static("fixture"));
        request.insert(
            HeaderName::from_static("x-cma-github-source-authority"),
            HeaderValue::from_static("fixture-route"),
        );
        request.insert(
            HeaderName::from_static("x-ordinary"),
            HeaderValue::from_static("kept"),
        );
        let mut forwarded = HeaderMap::new();
        forwarded.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("deflate"));
        copy_request_headers(&request, &mut forwarded);
        assert_eq!(forwarded.len(), 2);
        assert_eq!(forwarded[header::ACCEPT_ENCODING], "identity");
        assert_eq!(forwarded["x-ordinary"], "kept");

        let mut response = HeaderMap::new();
        response.insert(header::CONTENT_LENGTH, HeaderValue::from_static("100"));
        response.insert(header::CONNECTION, HeaderValue::from_static("close"));
        response.insert(header::ETAG, HeaderValue::from_static("fixture"));
        let mut forwarded = HeaderMap::new();
        copy_response_headers(&response, &mut forwarded);
        assert_eq!(forwarded.len(), 1);
        assert_eq!(forwarded[header::ETAG], "fixture");
    }
}
