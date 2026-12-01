//! Preserve signed wire credentials across authentication that consumes them.
use super::{capacity, observation};
use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::{HeaderMap, Method, StatusCode},
    middleware::Next,
    response::Response,
};
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, TryAcquireError};

#[derive(Clone)]
struct WireHeaders(HeaderMap);

#[derive(Clone)]
pub(super) struct RefusedBody(pub(super) bool);

#[derive(Clone)]
struct BufferedBodyBudget(Arc<OwnedSemaphorePermit>);

pub(super) fn take_body_budget(
    relay: &super::Relay,
    request: &mut Request,
    limit: usize,
) -> Result<Arc<OwnedSemaphorePermit>, TryAcquireError> {
    if let Some(BufferedBodyBudget(permit)) = request.extensions_mut().remove() {
        return Ok(permit);
    }
    relay
        .body_intake(request.uri().path(), request.method())
        .clone()
        .try_acquire_many_owned(limit as u32)
        .map(Arc::new)
}

pub(super) async fn file_preview_identity(mut request: Request, next: Next) -> Response {
    if !request.headers().contains_key(super::PROOF) {
        request
            .extensions_mut()
            .insert(crate::auth::relay::ReuseFilePreviewIdentity);
    }
    next.run(request).await
}

pub(super) async fn capture(mut request: Request, next: Next) -> Response {
    // Request-bound read authentication deliberately removes ambient credentials
    // before the handler. A peer must verify the original proof independently;
    // never serialize or trust source-pod authentication extensions.
    let mut headers = HeaderMap::new();
    for (name, value) in request.headers() {
        if super::authentication::forwarded(name.as_str()) {
            headers.append(name, value.clone());
        }
    }
    request.extensions_mut().insert(WireHeaders(headers));
    next.run(request).await
}

pub(super) fn headers(request: &Request) -> &HeaderMap {
    request
        .extensions()
        .get::<WireHeaders>()
        .map_or_else(|| request.headers(), |wire| &wire.0)
}

impl super::Relay {
    pub(crate) async fn classify_audit_hop(
        &self,
        mut request: Request,
    ) -> Result<(Request, bool), StatusCode> {
        let mut proofs = request.headers().get_all(super::PROOF).iter();
        let Some(proof) = proofs
            .next()
            .filter(|_| proofs.next().is_none())
            .filter(|value| value.len() <= 4096)
            .cloned()
        else {
            return Ok((request, false));
        };
        let path = request.uri().path();
        let method = request.method();
        let is_observation = self.observation.get().is_some() && observation::eligible(&request);
        let body_limit = if is_observation && *method == Method::GET {
            0
        } else {
            super::http::body_limit(path)
        };
        let intake = self.body_intake(path, method);
        let Ok(mut budget) = intake.clone().try_acquire_many_owned(body_limit as u32) else {
            let observer = capacity::class(path, method) == capacity::Class::Observer
                || (!capacity::mixed_run(path, method) && is_observation);
            // No signature has been verified. Keep auditing this as a public
            // arrival and have relay routing return the typed capacity response.
            request.extensions_mut().insert(RefusedBody(observer));
            return Ok((request, false));
        };
        let (mut parts, body) = request.into_parts();
        let bytes = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            to_bytes(body, body_limit),
        )
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?;
        let signed = proof.to_str().is_ok_and(|proof| {
            self.authentication
                .verify_signature(proof, &parts.method, &parts.uri, &parts.headers, &bytes)
                .is_ok()
        });
        // Audit and authentication can suspend before routing takes custody.
        // The bytes stay charged during that wait, regardless of signature validity.
        let buffered = budget
            .split(bytes.len())
            .expect("body is bounded by the permit");
        parts
            .extensions
            .insert(BufferedBodyBudget(Arc::new(buffered)));
        Ok((Request::from_parts(parts, Body::from(bytes)), signed))
    }
}
