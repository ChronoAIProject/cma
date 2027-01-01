//! Bounded requester-side audit telemetry for outbound runtime mutations.
use crate::hosted::live::HostedMutation;
use crate::hosted_provider_endpoint_policy::workspace_removal_audit;
use crate::wire::v4::MutationProvenance;

pub use cma_sandbox_contract::runtime_request_audit::{
    STARTUP_MARKER, TARGET, record_remove_workspace_attempt,
};

/// Emit an unconditional, root-scoped outbound audit record for Workspace
/// removal dispatches immediately before transport execution.
// formal: blocked — Emit the original identifier-only event for a Workspace removal. | tracing and concrete Wire mutation projection | Delegate the exact route decision and use the original removal and supplied provenance fields. | hosted::live::provider_transport::tests::observability::audit_records_only_the_actual_workspace_removal
pub(crate) fn record_mutation_attempt(mutation: &HostedMutation, provenance: &MutationProvenance) {
    let removal = if workspace_removal_audit(mutation.route()) {
        let HostedMutation::RemoveWorkspace(remove) = mutation else {
            unreachable!("qualified Workspace removal route has its original request");
        };
        Some((remove.request.workspace_id.as_str(), remove.request.rt_op_id.as_str()))
    } else {
        None
    };
    cma_sandbox_contract::runtime_request_audit::record_mutation_attempt(
        removal,
        provenance.runtime.sandbox_id.as_str(),
    );
}
