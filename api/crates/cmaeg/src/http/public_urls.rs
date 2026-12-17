//! Canonical navigation into the configured console OAuth authority.
use axum::Router;

pub(crate) fn router(state: &super::ManagementState) -> Router {
    cmaeg_http::http::public_urls::router(&state.public_api_url, state.console_public_url.clone())
}
