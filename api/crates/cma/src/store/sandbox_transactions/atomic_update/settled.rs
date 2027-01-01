//! Test-only readback of a settled image update receipt.
//!
//! The exact retry handoff that consumes this receipt is not wired into
//! production yet. Until it is, only the contracts read it.

use super::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use mongodb::bson::{self, doc};
use mongodb::options::ReadConcern;

#[derive(Debug, serde::Deserialize)]
pub(crate) struct SettledImageUpdate {
    pub(crate) operation_id: String,
    pub(crate) request_id: String,
    pub(crate) target_image: String,
    pub(crate) original_image: String,
    pub(crate) actual_image: String,
    pub(crate) runtime_id: String,
    pub(crate) boot_id: Option<String>,
    pub(crate) origin_fence: u64,
    pub(crate) write_fence: u64,
    pub(crate) generation: u64,
    pub(crate) target_deadline_at_ms: i64,
    pub(crate) rollback_deadline_at_ms: Option<i64>,
    pub(crate) rollback: bool,
    pub(crate) receipt_sha256: String,
}

impl SettledImageUpdate {
    pub(crate) fn retry_target(&self) -> Option<&str> {
        self.rollback.then_some(self.target_image.as_str())
    }
}

impl MongoSandboxStore {
    /// Return the terminal receipt qualified against this captured Sandbox.
    /// The persisted lease and B1 terminal fence keep older results from
    /// authorizing a retry while a successor owns the parent.
    pub(crate) async fn read_settled_image_update(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<SettledImageUpdate>, SandboxStoreError> {
        if !matches!(
            sandbox.status,
            SandboxStatus::Active | SandboxStatus::Paused
        ) || sandbox.pending_followup_update().is_some()
        {
            return Ok(None);
        }
        let Some(lease) = sandbox
            .operation_lease()
            .filter(|lease| lease.op_kind == MajorOpKind::UpdateSandboxImage)
        else {
            return Ok(None);
        };
        let signed = |value, field| super::signed(value, field).map_err(SandboxStoreError::Corrupt);
        let fence = signed(lease.op_fence, "settled update fence")?;
        let phase = match lease.phase {
            OpExecPhase::Executing => "executing",
            OpExecPhase::FencingRollback => "fencing_rollback",
        };
        let Some(row) = self.sandboxes.find_one(doc! {
            "_id": sandbox.id.as_str(),
            "owner": sandbox.owner.as_str(),
            "status": sandbox.status.as_str(),
            "revision": signed(sandbox.revision, "settled update revision")?,
            "op_lease.op_kind": "update_sandbox_image",
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_fence": fence,
            "op_committed_phase": phase,
            "op_terminal_result.op_fence": fence,
            "op_image_update_result.operation_id": &lease.op_id,
            "op_image_update_result.origin_fence": signed(lease.originating_fence(), "settled update origin fence")?,
            "op_image_update_result.write_fence": fence,
            "op_image_update_result.rollback": lease.phase == OpExecPhase::FencingRollback,
        })
        .projection(doc! { "op_image_update_result": 1 })
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        let invalid = || SandboxStoreError::Corrupt("invalid settled image update".into());
        let result: SettledImageUpdate = bson::deserialize_from_document(
            row.get_document("op_image_update_result")
                .map_err(|_| invalid())?
                .clone(),
        )
        .map_err(|_| invalid())?;
        let runtime = sandbox.retained_runtime_binding().ok_or_else(invalid)?;
        let expected_image = if result.rollback {
            &result.original_image
        } else {
            &result.target_image
        };
        if result.request_id.is_empty()
            || result.operation_id != lease.op_id
            || result.write_fence != lease.op_fence
            || result.origin_fence != lease.originating_fence()
            || !crate::agent_lifecycle::valid_immutable_image(&result.target_image)
            || !crate::agent_lifecycle::valid_immutable_image(&result.original_image)
            || &result.actual_image != expected_image
            || result.actual_image != runtime.runtime_version
            || result.runtime_id != runtime.runtime_id
            || result.boot_id != runtime.boot_id
            || result.generation != sandbox.lifecycle.runtime_generation_high_water
            || result.target_deadline_at_ms != lease.deadline_at_ms
            || result.rollback != result.rollback_deadline_at_ms.is_some()
            || !cma_core_store::rules::lower_hex_64(result.receipt_sha256.as_bytes())
        {
            return Err(invalid());
        }
        Ok(Some(result))
    }
}
