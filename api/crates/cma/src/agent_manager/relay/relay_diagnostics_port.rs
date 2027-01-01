//! Supply the serving request context and verified peer observation to relay diagnostics.
use axum::{extract::Request, http::HeaderMap};
use cma_conversation_service::{
    relay_diagnostic_policy::peer_write_operation,
    relay_diagnostics::{parse_peer_live_request_id, record_peer_write},
};
use layer2_core::diagnostic_context::DiagnosticContext;

pub(super) use cma_conversation_service::relay_diagnostics::{
    peer_live_forbidden, peer_live_refusal, peer_live_request_hash, record_peer_live_response,
    AuthorityCheck, RecoveryTrigger, Refusal, RelayDiagnostic,
};

pub(super) fn peer_live_request_id(headers: &HeaderMap) -> Option<uuid::Uuid> {
    layer1_public::rest::request_id_from_headers(headers).and_then(parse_peer_live_request_id)
}

pub(super) fn from_request(request: &Request) -> Option<RelayDiagnostic> {
    RelayDiagnostic::from_request(request, peer_live_request_id, || {
        DiagnosticContext::current().request_hash
    })
}

pub(super) fn peer_write_entered(request: &Request, epoch: u64) {
    let Some(operation) = peer_write_operation(
        request
            .extensions()
            .get::<super::http::VerifiedPeer>()
            .is_some(),
        request.method().as_str(),
        request.uri().path().as_bytes(),
    ) else {
        return;
    };
    let Some(request_id) = layer1_public::rest::request_id_from_headers(request.headers()) else {
        return;
    };
    if parse_peer_live_request_id(request_id).is_some() {
        record_peer_write(operation, request_id, epoch);
    }
}

#[cfg(test)]
#[path = "relay_diagnostics/tests.rs"]
mod tests;
