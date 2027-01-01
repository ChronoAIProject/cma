//! Guard the numbered image update and its retained rollback leg.

#[cfg(test)]
use super::signed;
use super::{
    append_in_transaction, read_sandbox, sandbox_replacement_fields, stage_notice, ApplyError,
    MongoSandboxStore,
};
use crate::agent_lifecycle::valid_immutable_image;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use cma_core_store::sandbox_transactions::image_update_permits::ImageUpdateReads;
#[cfg(test)]
use cma_core_store::sandbox_transactions::image_update_permits::ImageUpdateRollback;
use cma_core_store::sandbox_transactions::image_update_publication::PausedUpdate;
use cma_core_store::sandbox_transactions::image_update_terminal::UpdateStatusCalls;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox};

mod request;
pub(in crate::store) use cma_core_store::sandbox_transactions::image_update_admission::receiver_epoch;
pub(crate) use cma_core_store::sandbox_transactions::image_update_batch::ImageUpdateBatchDispatch;
#[cfg(test)]
mod late_target_tests;
#[cfg(test)]
mod manual_ingress;
#[cfg(test)]
mod mongo_fixture;
#[cfg(test)]
mod worker_fixture;
pub(crate) use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
pub(crate) use cma_core_store::sandbox_transactions::image_update_permits::{
    ImageUpdatePermit, ImageUpdateTarget, ImageUpdateTargetFinality,
};
pub(crate) use cma_core_store::sandbox_transactions::image_update_reopen::ImageUpdateReopenChanges;
#[cfg(test)]
use cma_core_store::sandbox_transactions::image_update_request::rfc3339_from_millis;
pub(in crate::store) use cma_core_store::sandbox_transactions::image_update_request::{
    ActiveImageUpdate, PausedImageUpdate,
};
#[cfg(test)]
mod settled;

/// The functions that read the row of an image update in the Core Store.
pub(crate) const IMAGE_UPDATE_READS: ImageUpdateReads = ImageUpdateReads {
    decode_sandbox: read_sandbox,
    immutable_image: valid_immutable_image,
};

/// A publication whose credential is in the custody of this store.
pub(crate) type ImageUpdatePublication<'a> =
    cma_core_store::sandbox_transactions::image_update_reopen::ImageUpdatePublication<
        'a,
        crate::store::MongoSandboxCredentialStore,
    >;

/// Record an ended image update in the caller's transaction.
pub(in crate::store) const UPDATE_STATUS: UpdateStatusCalls<MongoSandboxStore> =
    UpdateStatusCalls {
        append_event: |store, session, sandbox, at, kind| {
            Box::pin(
                async move { Ok(append_in_transaction(store, session, sandbox, at, kind).await?) },
            )
        },
        stage_notice,
    };

#[cfg(test)]
fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

#[cfg(test)]
fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}

impl MongoSandboxStore {
    pub(in crate::store) async fn matches_open_image_update(
        &self,
        sandbox: &Sandbox,
        target: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.core().matches_open_image_update(sandbox, target).await
    }

    pub(crate) async fn publish_image_update_paused(
        &self,
        ctx: &OperationContext,
        suspended: RuntimeBinding,
        proof: QuiescenceProof,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let paused = PausedUpdate {
            suspended,
            proof,
            cause,
        };
        self.core()
            .publish_image_update_paused(self, ctx, paused, &IMAGE_UPDATE_READS, &UPDATE_STATUS)
            .await
    }
}
