use std::sync::Arc;

use axum::{
    extract::Request,
    http::{header, HeaderValue, Method},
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
// formal: open — Stamp refusal evidence only on the configured POST creation routes. | create_refusal_evidence
pub(super) fn decorate(auth: &AuthState, request: &Request, response: &mut Response) {
    let routes = auth.http_projection.routes();
    if auth.create_refusal_evidence_enabled
        && request.method() == Method::POST
        && routes.create_paths.contains(&request.uri().path())
    {
        response.headers_mut().insert(
            routes.create_refusal_header,
            HeaderValue::from_static(routes.create_refusal_value),
        );
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
}

#[cfg(test)]
mod tests;
