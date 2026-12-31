//! Keep approved access pending while an owner has stopped the runtime.

use std::future::Future;

use cma_sandbox_domain::status::SandboxStatus;
use layer2_core::sandbox::agent_access::AgentAccessError;

use crate::quiet_access_rules::{quiet_access_probe_lease, quiet_access_ready_grant};

/// Schedule an in-place scope grant for the retained access lease.
// formal: blocked — Await provider readiness and the scoped store write | blocked | quiet_access_probe_lease and quiet_access_ready_grant | quiet_access_grant_requires_active_sandbox_and_ready_connections
pub async fn schedule<'a, L, R>(
    lease: Option<&'a L>,
    status: SandboxStatus,
    connections_ready: impl Future<Output = Result<bool, AgentAccessError>>,
    grant_services: impl AsyncFnOnce(&'a L) -> Result<R, AgentAccessError>,
) -> Result<(), AgentAccessError> {
    // Approval remains valid while paused or in transition, but is not consent
    // to undo an owner's pause. The current Active runtime receives the new
    // credential in place, even during an active Agent turn.
    if let Some(lease) = quiet_access_probe_lease(lease, status, AgentAccessError::Conflict)? {
        if let Some(lease) = quiet_access_ready_grant(lease, connections_ready.await)? {
            grant_services(lease).await?;
        }
    }
    Ok(())
}
