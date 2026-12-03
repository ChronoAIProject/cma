use crate::store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::bson::{self, Document};

use super::super::{corrupt, ReviveBatchDispatch};

pub(super) fn can_recover(sandbox: &Sandbox) -> bool {
    sandbox.status == SandboxStatus::Paused
        && sandbox.runtime.is_none()
        && sandbox.in_flight_operation().is_none()
        && sandbox.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::ReviveSandbox
                && lease.phase == OpExecPhase::FencingRollback
                && lease
                    .op_id
                    .strip_prefix(&format!("runtime-loss:{}:", sandbox.id))
                    .is_some_and(|revision| {
                        revision
                            .parse::<u64>()
                            .is_ok_and(|revision| revision < sandbox.revision)
                    })
        })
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
