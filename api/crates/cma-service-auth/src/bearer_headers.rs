use axum::http::{header::AUTHORIZATION, HeaderMap};

use crate::{bearer::unique_bearer_suffix, AuthError};

// formal: core — Check the exact Authorization count and token bytes. | HTTP boundary | HeaderMap supplies the observed fields and Rust decodes only the admitted suffix. | bearer::unique_bearer_suffix
pub(crate) fn from_headers(
    headers: &HeaderMap,
    require_key_prefix: bool,
) -> Result<&str, AuthError> {
    let count = headers.get_all(AUTHORIZATION).iter().count();
    let header = headers
        .get(AUTHORIZATION)
        .and_then(|header| header.to_str().ok())
        .ok_or(AuthError::Unauthenticated)?;
    let token = unique_bearer_suffix(count, header.as_bytes(), require_key_prefix)
        .ok_or(AuthError::Unauthenticated)?;
    std::str::from_utf8(token).map_err(|_| AuthError::Unauthenticated)
}
