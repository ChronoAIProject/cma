use axum::http::{HeaderMap, HeaderName, HeaderValue};

use crate::rules::HeaderRewrite;

/// Remove every previous occurrence and install the caller's canonical value, if any.
// formal: core — Apply the checked rewrite to the original header name in the HTTP map. | rules::header_rewrite
pub fn rewrite_header(headers: &mut HeaderMap, name: HeaderName, value: Option<HeaderValue>) {
    let rewrite = crate::rules::header_rewrite(value);
    headers.remove(&name);
    if let HeaderRewrite::Replace(value) = rewrite {
        headers.insert(name, value);
    }
}
