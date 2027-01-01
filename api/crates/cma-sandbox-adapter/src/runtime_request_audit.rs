//! Bounded requester-side audit telemetry for outbound runtime mutations.
use crate::hosted::live::HostedMutation;
use crate::wire::v4::MutationProvenance;

pub use cma_sandbox_contract::runtime_request_audit::{
    record_remove_workspace_attempt, STARTUP_MARKER, TARGET,
};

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
