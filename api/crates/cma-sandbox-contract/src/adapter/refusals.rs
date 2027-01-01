//! Default refusals for optional adapter abilities.
use super::{unsupported, AdapterError, CapacityRecoveryRequest, CapacityRecoveryResult, ConversationUpdate, SandboxAdapterTypes};
use cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryError;
use tokio::sync::mpsc;

pub(super) fn provision_receipts() -> AdapterError {
    unsupported("original provider incarnation receipts are unavailable")
}

pub(super) fn agent_attachments() -> AdapterError {
    unsupported("agent attachments are unavailable on this runtime")
}

pub(super) fn open_agent_notices() -> AdapterError {
    AdapterError::Unsupported("pre-Ready Open notices are unavailable".into())
}

/// Validate the retained request, then refuse without any reconnect fallback.
pub(super) fn capacity_recovery<F: SandboxAdapterTypes>(
    request: &CapacityRecoveryRequest,
    updates: mpsc::Sender<ConversationUpdate>,
) -> CapacityRecoveryResult<F::CapacityRecoveryConnection> {
    request.validate()?;
    let _ = updates;
    Err(CapacityRecoveryError::Unsupported)
}
