use std::sync::Arc;

use axum::{
    extract::Request,
    http::{header, HeaderValue},
    response::Response,
};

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
// formal: core — Apply the selected evidence and cache-control headers to the HTTP response in order. | rules::creation_refusal_headers
pub(super) fn decorate(auth: &AuthState, request: &Request, response: &mut Response) {
    let routes = auth.http_projection.routes();
    if let Some(headers) = crate::rules::creation_refusal_headers(
        auth.create_refusal_evidence_enabled,
        request.method().as_str(),
        request.uri().path(),
        routes.create_paths,
        routes.create_refusal_header,
        routes.create_refusal_value,
    ) {
        response.headers_mut().insert(
            headers.evidence_name,
            HeaderValue::from_static(headers.evidence_value),
        );
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(headers.cache_control),
        );
    }
}

#[cfg(test)]
mod tests;
