//! Guard the numbered image update and its retained rollback leg.

use super::{read_sandbox, sandbox_replacement_fields, signed, ApplyError, MongoSandboxStore};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use cma_core_store::sandbox_transactions::image_update_permit::{
    image_target_read_matches, same_rollback_leg, target_finality_matches, ImageTargetCustody,
    ImageTargetIdentity, RollbackLeg, TargetFinality,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::RuntimeTransitionPermit;
use mongodb::bson;
use serde::{Deserialize, Serialize};

mod admission;
mod admission_write;
pub(in crate::store) use admission_write::receiver_epoch;
mod dispatch;
pub(crate) use dispatch::ImageUpdateBatchDispatch;
mod followup;
pub(in crate::store) use followup::ImageUpdateFollowup;
mod ingress;
#[cfg(test)]
mod late_target_tests;
#[cfg(test)]
mod manual_ingress;
#[cfg(test)]
mod mongo_fixture;
pub(in crate::store) mod pause_handoff;
mod permits;
#[cfg(test)]
mod worker_fixture;
pub(crate) use permits::{ImageUpdateEffect, ImageUpdatePermit};
mod publication;
pub(crate) use publication::{ImageUpdatePublication, ImageUpdateReopenChanges};
mod recovery;
pub(in crate::store) use recovery::recovery_quiescence_filter;
#[cfg(test)]
mod settled;
mod terminal;
pub(super) use terminal::prepare_rollback_marker;

pub(in crate::store) struct PausedImageUpdate<'a> {
    pub(in crate::store) request_id: &'a str,
    pub(in crate::store) first_leg_id: &'a str,
    pub(in crate::store) target_image: &'a str,
    pub(in crate::store) owner_member: &'a str,
    pub(in crate::store) owner_epoch: u64,
    pub(in crate::store) admitted_at_ms: i64,
    pub(in crate::store) at: &'a str,
    pub(in crate::store) evidence: Option<&'a Sandbox>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::store) struct ImageUpdateIntent {
    pub(in crate::store) request_id: String,
    pub(in crate::store) target_image: String,
    pub(in crate::store) original_image: String,
    pub(in crate::store) first_leg_id: String,
    pub(in crate::store) first_leg_fence: i64,
}

pub(in crate::store) struct ActiveImageUpdate<'a> {
    pub(in crate::store) request_id: &'a str,
    pub(in crate::store) operation_id: &'a str,
    pub(in crate::store) target_image: &'a str,
    pub(in crate::store) owner_member: &'a str,
    pub(in crate::store) owner_epoch: u64,
    pub(in crate::store) admitted_at_ms: i64,
    pub(in crate::store) at: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageUpdateTarget {
    pub(crate) request_id: String,
    pub(crate) operation_id: String,
    pub(crate) origin_fence: u64,
    pub(crate) target_image: String,
    pub(crate) original: RuntimeBinding,
    pub(crate) generation: u64,
}

impl ImageUpdateTarget {
    fn original_provider_generation(&self, sandbox: &Sandbox) -> Result<u64, ApplyError> {
        if let Some(state) = &sandbox.lifecycle.unpublished_recovery {
            state.validate_for(sandbox).map_err(|_| conflict())?;
            if state.operation_id != self.operation_id
                || sandbox.lifecycle.suspended_runtime.as_deref() != Some(&self.original)
            {
                return Err(conflict());
            }
            Ok(state.provider_source_generation())
        } else {
            self.original.provision_generation.ok_or_else(conflict)
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageUpdateRollback {
    pub(crate) target_finality: ImageUpdateTargetFinality,
    pub(crate) generation: u64,
    pub(crate) deadline_at_ms: i64,
}

impl PartialEq for ImageUpdateRollback {
    fn eq(&self, other: &Self) -> bool {
        self.matches_reservation(Some(other))
    }
}

impl Eq for ImageUpdateRollback {}

impl ImageUpdateRollback {
    pub(crate) fn matches_reservation(&self, current: Option<&Self>) -> bool {
        same_rollback_leg(current.map(Self::observation), self.observation())
    }

    fn observation(&self) -> RollbackLeg<'_> {
        RollbackLeg {
            finality: self.target_finality.observation(),
            generation: self.generation,
            deadline: self.deadline_at_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageUpdateTargetFinality {
    pub(crate) operation_id: String,
    pub(crate) origin_fence: u64,
    pub(crate) runtime_id: String,
    pub(crate) target_generation: u64,
    pub(crate) suspended_generation: u64,
    pub(crate) closed_launch: Option<RuntimeTransitionPermit>,
}

impl ImageUpdateTargetFinality {
    fn observation(&self) -> TargetFinality<'_> {
        TargetFinality {
            target: ImageTargetIdentity {
                operation: &self.operation_id,
                origin_fence: self.origin_fence,
                runtime: &self.runtime_id,
                target_generation: self.target_generation,
            },
            suspended_generation: self.suspended_generation,
            launch: self.closed_launch.as_ref().map(permits::closed_launch_observation),
        }
    }

    fn matches(&self, target: &ImageUpdateTarget, original_provider_generation: u64) -> bool {
        target_finality_matches(
            ImageTargetIdentity {
                operation: &target.operation_id,
                origin_fence: target.origin_fence,
                runtime: &target.original.runtime_id,
                target_generation: target.generation,
            },
            self.observation().target,
            self.suspended_generation,
            original_provider_generation,
            self.closed_launch.is_some(),
        )
    }
}

fn read_target(
    row: &bson::Document,
    ctx: &OperationContext,
) -> Result<ImageUpdateTarget, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid admitted image update target".into());
    let target: ImageUpdateTarget = bson::deserialize_from_document(
        row.get_document("op_image_update_target")
            .map_err(|_| invalid())?
            .clone(),
    )
    .map_err(|_| invalid())?;
    if !image_target_read_matches(
        ImageTargetCustody {
            operation: &ctx.lease.op_id,
            origin_fence: ctx.lease.originating_fence(),
            generation: ctx.runtime_generation,
        },
        ImageTargetCustody {
            operation: &target.operation_id,
            origin_fence: target.origin_fence,
            generation: target.generation,
        },
        &target.original.runtime_version,
        row.get_str("rollback_image").ok(),
    ) || !crate::agent_lifecycle::valid_immutable_image(&target.target_image)
    {
        return Err(invalid());
    }
    Ok(target)
}

fn rfc3339_from_millis(now_ms: i64) -> Result<String, ApplyError> {
    let duration = u64::try_from(now_ms)
        .ok()
        .map(std::time::Duration::from_millis)
        .ok_or_else(conflict)?;
    std::time::SystemTime::UNIX_EPOCH
        .checked_add(duration)
        .map(layer2_core::rfc3339_at)
        .ok_or_else(conflict)
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}

fn guarded(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => corrupt(message),
    }
}
