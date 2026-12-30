use axum::http::{header::AUTHORIZATION, HeaderMap};

use crate::{bearer::unique_bearer_suffix, AuthError};

// formal: blocked — HTTP HeaderMap and HeaderValue decoding are outside Verus. unique_bearer_suffix checks the occurrence count, scheme and exact token bytes. | authority::bearer_header_bounds
pub(crate) fn from_headers(
    headers: &HeaderMap,
    require_key_prefix: bool,
) -> Result<&str, AuthError> {
    let count = headers.get_all(AUTHORIZATION).iter().count();
    headers
        .get(AUTHORIZATION)
        .and_then(|header| header.to_str().ok())
        .and_then(|header| unique_bearer_suffix(count, header.as_bytes(), require_key_prefix))
        .and_then(|token| std::str::from_utf8(token).ok())
        .ok_or(AuthError::Unauthenticated)
}
