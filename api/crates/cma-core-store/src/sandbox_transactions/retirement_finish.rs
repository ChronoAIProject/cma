//! The writes that seal a retirement after its inventory.

use layer2_core::sandbox::lifecycle::SandboxStatus;
use layer2_core::sandbox::Sandbox;
use layer2_core::SubjectId;
use mongodb::bson::Document;

/// The parent write that waits for the seal, so that both become one update.
pub struct DeferredParentWrite {
    pub owner: SubjectId,
    pub previous_status: SandboxStatus,
    pub admission_guard: Document,
    pub current_fence: Option<u64>,
    pub previous_seq: i64,
    pub set_fields: Document,
    pub unset_fields: Document,
    pub retiring_sandbox: Sandbox,
}
