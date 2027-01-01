//! Accept a usable retained status only after its complete Wire identity checks.

use super::super::managed_context_policy::managed_status_ready;
use cma_runtime_wire::runtime_status::{RuntimeStatus, RuntimeStatusRequest};

// formal: blocked — Validate original Sandbox, generation, Home and boot through the runtime wire contract. | Typed runtime status | Combine valid identity with filesystem, credential and settled restore readiness. | managed_context_relocation::status_rejects_changed_native_identity_and_restore
pub fn ready_status(status: &RuntimeStatus, identity: &RuntimeStatusRequest) -> bool {
    managed_status_ready(
        status.validate_for(identity).is_ok(),
        status.agent_filesystem,
        status.credential_ready,
        status.restore_pending,
    )
}
