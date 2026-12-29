//! Default refusals for optional adapter abilities.
use super::validation::unsupported;
use crate::agent_capacity_recovery::{
    CapacityRecoveryConnection, CapacityRecoveryError, CapacityRecoveryRequest,
    CapacityRecoveryResult,
};
use crate::{AdapterError, ConversationUpdate};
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
pub(super) fn capacity_recovery(
    request: &CapacityRecoveryRequest,
    updates: mpsc::Sender<ConversationUpdate>,
) -> CapacityRecoveryResult<CapacityRecoveryConnection> {
    request.validate()?;
    let _ = updates;
    Err(CapacityRecoveryError::Unsupported)
}
