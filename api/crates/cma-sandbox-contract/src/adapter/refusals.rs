//! Default refusals for optional adapter abilities.
use super::{unsupported, AdapterError, CapacityRecoveryRequest, CapacityRecoveryResult, ConversationUpdate, SandboxAdapterTypes};
use cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryError;
use tokio::sync::mpsc;

// formal: no decision — Construct the original unsupported receipt refusal.
pub(super) fn provision_receipts() -> AdapterError {
    unsupported("original provider incarnation receipts are unavailable")
}

// formal: no decision — Construct the original unsupported attachment refusal.
pub(super) fn agent_attachments() -> AdapterError {
    unsupported("agent attachments are unavailable on this runtime")
}

// formal: no decision — Construct the original unsupported notice refusal.
pub(super) fn open_agent_notices() -> AdapterError {
    AdapterError::Unsupported("pre-Ready Open notices are unavailable".into())
}

/// Validate the retained request, then refuse without any reconnect fallback.
// formal: core — Validate the exact original request before the fixed unsupported result. | cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryRequest::validate
pub(super) fn capacity_recovery<F: SandboxAdapterTypes>(
    request: &CapacityRecoveryRequest,
    updates: mpsc::Sender<ConversationUpdate>,
) -> CapacityRecoveryResult<F::CapacityRecoveryConnection> {
    request.validate()?;
    let _ = updates;
    Err(CapacityRecoveryError::Unsupported)
}
