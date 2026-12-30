//! Audit successful owner decisions without retaining the deciding credential.
use super::GuildSharePerson;
use axum::{
    extract::{MatchedPath, Request},
    middleware::Next,
    response::Response,
};
use layer2_core::sandbox::agent_io::ApprovalOrigin;
use sha2::{Digest, Sha256};

pub(super) async fn run(request: Request, next: Next) -> Response {
    if request.method().is_safe() {
        return next.run(request).await;
    }
    let method = request.method().clone();
    let route = request.extensions().get::<MatchedPath>().cloned();
    let signed = request.extensions().get::<GuildSharePerson>().is_some();
    let response = next.run(request).await;
    if response.status().is_success() {
        let (approver, key_id_sha256) = match ApprovalOrigin::current() {
            Some(ApprovalOrigin::AgentKey { id, .. }) => (
                "agent_key",
                id.map(|id| format!("{:x}", Sha256::digest(id.as_bytes()))),
            ),
            _ if signed => ("signed_person", None),
            _ => ("owner", None),
        };
        tracing::info!(
            parent: None,
            event = "owner_management_decision",
            method = method.as_str(),
            route = route.as_ref().map(MatchedPath::as_str),
            approver,
            key_id_sha256,
            "Guild share or Bot request accepted"
        );
    }
    response
}
