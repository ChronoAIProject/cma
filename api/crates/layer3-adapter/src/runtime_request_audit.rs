//! Bounded requester-side audit telemetry for outbound runtime mutations.
use crate::hosted::HostedMutation;
use crate::wire::v4::MutationProvenance;

/// Tracing target shared by the serving startup marker and outbound attempt records.
pub const TARGET: &str = "cma::runtime_request_audit";

/// Literal ASCII startup coverage line emitted once by each serving AM container.
pub const STARTUP_MARKER: &str = "runtime_request_audit_started";

/// Emit an unconditional, root-scoped outbound audit record for Workspace
/// removal dispatches immediately before transport execution.
pub(crate) fn record_mutation_attempt(mutation: &HostedMutation, provenance: &MutationProvenance) {
    if let HostedMutation::RemoveWorkspace(remove) = mutation {
        record_remove_workspace_attempt(
            &remove.request.workspace_id,
            Some(provenance.runtime.sandbox_id.as_str()),
            Some(remove.request.rt_op_id.as_str()),
        );
    }
}

/// Emit the identifier-only outbound Workspace removal attempt record.
/// Omits optional identifiers when unavailable and never logs headers,
/// credentials, tokens, URLs, bodies, Workspace names, or error text.
pub fn record_remove_workspace_attempt(
    workspace_id: &str,
    sandbox_id: Option<&str>,
    rt_op_id: Option<&str>,
) {
    let sandbox_id = sandbox_id
        .filter(|id| !id.is_empty())
        .map(tracing::field::display);
    let rt_op_id = rt_op_id
        .filter(|id| !id.is_empty())
        .map(tracing::field::display);
    tracing::info!(
        target: TARGET,
        parent: None,
        workspace_id = %workspace_id,
        sandbox_id,
        rt_op_id,
        "runtime_request_attempt POST /runtime/workspaces/remove"
    );
}
