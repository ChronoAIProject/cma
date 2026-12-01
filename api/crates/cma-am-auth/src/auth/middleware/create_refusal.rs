use std::sync::Arc;

use axum::{
    extract::Request,
    http::{header, HeaderValue, Method},
    response::Response,
};
use layer1_public::rest::create_refusal::{CREATE_PATHS, HEADER, NOT_ADMITTED};

use crate::auth::AuthState;

impl AuthState {
    /// Enable attempt-scoped evidence at the authentication boundary.
    pub fn with_create_refusal_evidence(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure auth before sharing")
            .create_refusal_evidence_enabled = enabled;
        self
    }
}

/// Called only when the resolver error prevents the request from reaching Next.
pub(super) fn authentication_store_failure(auth: &AuthState, request: &Request) -> Response {
    let mut response = super::store_failure();
    if auth.create_refusal_evidence_enabled
        && request.method() == Method::POST
        && CREATE_PATHS.contains(&request.uri().path())
    {
        response
            .headers_mut()
            .insert(HEADER, HeaderValue::from_static(NOT_ADMITTED));
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

#[cfg(test)]
mod tests;
