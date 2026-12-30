//! Audit successful owner decisions without retaining the deciding credential.
use super::GuildSharePerson;
use axum::{
    extract::{MatchedPath, Request},
    middleware::Next,
    response::Response,
};
use layer2_core::sandbox::agent_io::ApprovalOrigin;
use sha2::{Digest, Sha256};

// formal: core — Run Axum middleware, then use the task-local origin and proved audit plan before calling the SHA-256 library and tracing. | request_rules::management_audit
pub(super) async fn run(request: Request, next: Next) -> Response {
    let safe = request.method().is_safe();
    if safe {
        return next.run(request).await;
    }
    let method = request.method().clone();
    let route = request.extensions().get::<MatchedPath>().cloned();
    let signed = request.extensions().get::<GuildSharePerson>().is_some();
    let response = next.run(request).await;
    let success = response.status().is_success();
    let origin = if success {
        ApprovalOrigin::current()
    } else {
        None
    };
    let (agent_key, key_id) = match origin {
        Some(ApprovalOrigin::AgentKey { id, .. }) => (true, id),
        _ => (false, None),
    };
    if let Some((approver, key_id)) =
        crate::management_audit(safe, success, agent_key, signed, key_id)
    {
        let key_id_sha256 = key_id.map(|id| format!("{:x}", Sha256::digest(id.as_bytes())));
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
