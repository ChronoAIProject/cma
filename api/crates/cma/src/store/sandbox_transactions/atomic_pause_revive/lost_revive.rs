use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::bson::{self, doc, Document};
use mongodb::options::ReadConcern;

use super::super::{corrupt, db_unavailable, ReviveBatchDispatch};

pub(super) fn can_recover(sandbox: &Sandbox) -> bool {
    sandbox.status == SandboxStatus::Paused
        && sandbox.runtime.is_none()
        && sandbox.in_flight_operation().is_none()
        && sandbox.operation_lease().is_some_and(|lease| {
            lease.phase == OpExecPhase::FencingRollback && automatic_revive(sandbox, lease)
        })
}

fn automatic_revive(sandbox: &Sandbox, lease: &ActiveOpLease) -> bool {
    lease.op_kind == MajorOpKind::ReviveSandbox
        && lease.op_id.rsplit_once(':').is_some_and(|(_, revision)| {
            revision.parse::<u64>().is_ok_and(|revision| {
                revision <= sandbox.revision
                    && lease.op_id == sandbox.runtime_loss_operation_id(revision)
            })
        })
}

impl MongoSandboxStore {
    pub(crate) async fn dispatched_revive_rollback_due(
        &self,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
    ) -> Result<bool, SandboxStoreError> {
        if sandbox.status != SandboxStatus::Reviving
            || sandbox.runtime.is_some()
            || sandbox.in_flight_operation() != Some(lease)
            || !automatic_revive(sandbox, lease)
        {
            return Ok(false);
        }
        let revision =
            signed(sandbox.revision, "Sandbox revision").map_err(SandboxStoreError::Corrupt)?;
        let fence = signed(lease.op_fence, "Sandbox fence").map_err(SandboxStoreError::Corrupt)?;
        Ok(self
            .sandboxes
            .find_one(doc! {
                "_id": sandbox.id.as_str(),
                "revision": revision,
                "status": SandboxStatus::Reviving.as_str(),
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_fence": fence,
                "op_revive_dispatch": { "$type": "object" },
                "$or": [
                    doc! { "op_lease.phase": "fencing_rollback" },
                    doc! { "op_lease.phase": "executing", "$expr": {
                        "$lte": ["$op_lease.deadline_at_ms", { "$toLong": "$$NOW" }]
                    }},
                ],
            })
            .projection(doc! { "_id": 1 })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(db_unavailable)?
            .is_some())
    }
}

/// The terminal Op 7 write records the abandoned dispatch and advances the
/// suspended binding to the attempted generation only after proving no compute
/// survives there. The Resume permit still identifies the earlier predecessor.
pub(super) fn settled_dispatch(sandbox: &Sandbox, row: &Document) -> Result<bool, ApplyError> {
    if row.get_str("op_committed_phase").ok() != Some("fencing_rollback")
        || row.get_str("op_revive_rollback_sha256").is_err()
    {
        return Ok(false);
    }
    let (Some(stopped), Some(home), Some(dispatch), Some(permit)) = (
        sandbox.lifecycle.suspended_runtime.as_deref(),
        sandbox.retained_home_recovery(),
        row.get("op_revive_dispatch"),
        row.get("op_runtime_transition_permit"),
    ) else {
        return Ok(false);
    };
    let decode = |error: bson::error::Error| corrupt(error.to_string());
    let dispatch: ReviveBatchDispatch =
        bson::deserialize_from_bson(dispatch.clone()).map_err(decode)?;
    let permit: RuntimeTransitionPermit =
        bson::deserialize_from_bson(permit.clone()).map_err(decode)?;
    let generation = sandbox.lifecycle.runtime_generation_high_water;
    Ok(stopped.provision_generation == Some(generation)
        && stopped.boot_id.is_none()
        && home.source_generation == generation
        && home.home_identity == dispatch.home_identity
        && !dispatch.boot_id.is_empty()
        && stopped.runtime_id == dispatch.runtime_id
        && permit.runtime.0 == dispatch.runtime_id
        && permit.action == RuntimeTransitionAction::Resume
        && permit.generation < generation)
}
