//! Bind verified authentication attribution to the public HTTP observer.

use super::request::{self, Attribution};
use axum::{extract::Request, middleware::Next, response::Response};

pub(crate) use layer1_public::rest::telemetry::http::ContextRuntimePolicy;

// formal: no decision — Supply the authentication attribution and protocol reader to REST.
pub(crate) async fn observe(request: Request, next: Next) -> Response {
    layer1_public::rest::telemetry::http::observe(
        request,
        next,
        Attribution::default(),
        Attribution::consumer,
        request::protocol,
    )
    .await
}

#[cfg(test)]
#[path = "http/tests.rs"]
mod tests;
