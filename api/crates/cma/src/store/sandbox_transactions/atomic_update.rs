//! Guard the numbered image update and its retained rollback leg.

use super::{read_sandbox, sandbox_replacement_fields, signed, ApplyError, MongoSandboxStore};
use cma_core_store::guarded::GuardedWriteError;
use cma_core_store::sandbox_transactions::image_update_permits::{
    read_target, ImageUpdateRecords, ImageUpdateRollback,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson;
use serde::{Deserialize, Serialize};

mod admission;
pub(in crate::store) use cma_core_store::sandbox_transactions::image_update_admission::receiver_epoch;
pub(crate) use cma_core_store::sandbox_transactions::image_update_batch::ImageUpdateBatchDispatch;
#[cfg(test)]
mod late_target_tests;
#[cfg(test)]
mod manual_ingress;
#[cfg(test)]
mod mongo_fixture;
pub(in crate::store) mod pause_handoff;
#[cfg(test)]
mod worker_fixture;
pub(crate) use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
pub(crate) use cma_core_store::sandbox_transactions::image_update_permits::{
    ImageUpdatePermit, ImageUpdateTarget, ImageUpdateTargetFinality,
};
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

/// The Sandbox decoder and the image rule for the Core Store.
pub(crate) struct ImageUpdateRows;

impl ImageUpdateRecords for ImageUpdateRows {
    fn decode_sandbox(&self, row: &bson::Document) -> Result<Sandbox, SandboxStoreError> {
        read_sandbox(row)
    }

    fn immutable_image(&self, image: &str) -> bool {
        crate::agent_lifecycle::valid_immutable_image(image)
    }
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

impl MongoSandboxStore {
    pub(in crate::store) async fn matches_open_image_update(
        &self,
        sandbox: &Sandbox,
        target: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.core().matches_open_image_update(sandbox, target).await
    }
}
