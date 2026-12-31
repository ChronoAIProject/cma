//! Supply the original Store and receiver callbacks for native image reopen.

use super::{ImageUpdateBoot, NativeImageUpdate, OperationContext, PhaseBError};
use crate::sandbox::worker::fenced_timeout::{Confirmed, QuiescenceProof, RollbackCause};
use crate::sandbox::worker::with_confirmed_sandbox_receiver;
use crate::sandbox::SandboxCredentialCustody;
use crate::store::{ImageUpdateBatchDispatch, ImageUpdatePublication, ImageUpdateReopenChanges};
use cma_sandbox_ops::{
    native_image_reopen::{
        publish_image_reopen, reopen_image_update, ImageReopenBoot, ImageReopenReads,
        ImageReopenVerification, ImageReopenWrite,
    },
    worker::lifecycle::reopen_owned::ReopenAttempt,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;

pub(in crate::sandbox) type ImageUpdateReceipt =
    cma_sandbox_ops::native_image_reopen::ImageUpdateReceipt<ImageUpdateBatchDispatch>;

impl NativeImageUpdate {
    /// Allocate the publication before Phase C or rollback polls it.
    // formal: core — Box the original publication driver before it can be polled. | publish_image_reopen
    pub(super) fn commit_reopen<'a>(
        &'a self,
        ctx: &'a OperationContext,
        receipt: ImageUpdateReceipt,
        rollback: Option<(QuiescenceProof, RollbackCause)>,
    ) -> BoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
        Box::pin(publish_image_reopen(
            ctx,
            receipt,
            rollback,
            self,
            async { self.store.sandbox_phases("rotating").server_time_ms().await },
            |dispatch| (&dispatch.runtime_id, &dispatch.receiver),
            publish_reopen,
        ))
    }

    // formal: core — Supply the original credential, participant, lease and receiver callbacks. | reopen_image_update
    pub(super) async fn reopen(
        &self,
        boot: ImageUpdateBoot,
        attempt: ReopenAttempt,
    ) -> Result<ImageUpdateReceipt, PhaseBError> {
        let ImageUpdateBoot {
            context,
            sandbox,
            runtime,
            observed,
            image,
        } = boot;
        let ctx = &context;
        let runtime = &runtime;
        reopen_image_update(
            ImageReopenBoot {
                sandbox: &sandbox,
                context: ctx,
                runtime,
                observed,
                attempt,
            },
            image,
            ImageReopenReads {
                material: |generation| self.custody.get(&sandbox.id, generation),
                participants: async {
                    Ok(self
                        .store
                        .read_image_update_participants(ctx)
                        .await?
                        .map(|read| (read.lease, read.slots, read.tombstones)))
                },
                clock: async { self.store.sandbox_phases("rotating").server_time_ms().await },
                live: self.store.read_image_update_live_lease(ctx),
            },
            |identity, receiver, tombstones| ImageUpdateBatchDispatch {
                runtime_id: identity.runtime_id.clone(),
                receiver: receiver.clone(),
                payload_sha256: identity.payload_sha256.clone(),
                tombstones: tombstones.to_vec(),
            },
            async |dispatch: &ImageUpdateBatchDispatch| {
                self.store
                    .confirm_image_update_batch_dispatch(ctx, dispatch)
                    .await
            },
            |batch, receiver, dispatch| async move {
                with_confirmed_sandbox_receiver(
                    ctx,
                    runtime,
                    &receiver,
                    batch.send(self.adapter.as_ref(), runtime, &dispatch),
                )
                .await
            },
        )
        .await
    }
}

// formal: core — Use the original borrowed transaction callback and its exact snapshot for verification. | ImageReopenVerification::verify
fn publish_reopen<'a>(
    update: &'a NativeImageUpdate,
    write: ImageReopenWrite<'a, ImageUpdateBatchDispatch>,
    verification: ImageReopenVerification<'a>,
) -> BoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
    update.store.publish_image_update_reopen(
        write.context,
        ImageUpdatePublication {
            dispatch: write.dispatch,
            receipt_sha256: write.receipt_sha256,
            custody: update.custody.as_ref(),
            credential: write.credential,
            rollback: write.rollback,
        },
        move |current| {
            let (next, agents, attachments, tombstones) =
                verification.verify(current.sandbox, current.agents)?;
            Ok(ImageUpdateReopenChanges {
                next,
                agents,
                attachments,
                tombstones,
            })
        },
    )
}
