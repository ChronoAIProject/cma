use axum::http::{HeaderMap, HeaderName, HeaderValue};

use crate::rules::HeaderRewrite;

/// Remove every previous occurrence and install the caller's canonical value, if any.
// formal: blocked — http HeaderMap performs the removal and insertion in the checked order. | header_rewrite_clears_duplicates_before_inserting_the_replacement
pub fn rewrite_header(headers: &mut HeaderMap, name: HeaderName, value: Option<HeaderValue>) {
    let rewrite = crate::rules::header_rewrite(value);
    headers.remove(&name);
    if let HeaderRewrite::Replace(value) = rewrite {
        headers.insert(name, value);
    }
}
