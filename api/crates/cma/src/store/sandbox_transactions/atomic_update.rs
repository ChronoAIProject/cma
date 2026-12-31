//! Guard the numbered image update and its retained rollback leg.

use super::{read_sandbox, sandbox_replacement_fields, signed, ApplyError, MongoSandboxStore};
use crate::agent_lifecycle::valid_immutable_image;
use cma_core_store::guarded::GuardedWriteError;
use cma_core_store::sandbox_transactions::image_update_permits::{
    read_target, ImageUpdateReads, ImageUpdateRollback,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson;

mod request;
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
use cma_core_store::sandbox_transactions::image_update_request::rfc3339_from_millis;
pub(in crate::store) use cma_core_store::sandbox_transactions::image_update_request::{
    ActiveImageUpdate, PausedImageUpdate,
};
mod publication;
pub(crate) use publication::{ImageUpdatePublication, ImageUpdateReopenChanges};
#[cfg(test)]
mod settled;
mod terminal;
pub(super) use terminal::prepare_rollback_marker;

/// The functions that read the row of an image update in the Core Store.
pub(crate) const IMAGE_UPDATE_READS: ImageUpdateReads = ImageUpdateReads {
    decode_sandbox: read_sandbox,
    immutable_image: valid_immutable_image,
};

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
