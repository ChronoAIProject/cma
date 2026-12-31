use axum::http::{header::AUTHORIZATION, HeaderMap};

use crate::{bearer::accepts_bearer_header, AuthError};

// formal: blocked — Read the unique Authorization header and decode the literal Bearer scheme. | authority::bearer_header_bounds
pub(crate) fn from_headers(
    headers: &HeaderMap,
    require_key_prefix: bool,
) -> Result<&str, AuthError> {
    if headers.get_all(AUTHORIZATION).iter().count() != 1 {
        return Err(AuthError::Unauthenticated);
    }
    headers
        .get(AUTHORIZATION)
        .and_then(|header| header.to_str().ok())
        .filter(|header| accepts_bearer_header(header.as_bytes(), require_key_prefix))
        .and_then(|header| header.get(7..))
        .ok_or(AuthError::Unauthenticated)
}
