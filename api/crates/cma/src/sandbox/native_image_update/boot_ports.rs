//! Supply the existing Store and receiver hooks for native image boot.

use cma_sandbox_ops::native_image_boot::{self, ImageBootPermit, ImageBootPorts, ImageBootRequest};
use layer2_core::sandbox::Sandbox;
use layer3_adapter::{RuntimeAdoptionRequest, RuntimeHandle, RuntimeStatus};

use super::{NativeImageUpdate, OperationContext, PhaseBError};
use crate::store::{receiver_incarnation::ReceiverIncarnationTarget, ImageUpdatePermit};
pub(super) use native_image_boot::image_launch_permit_view;

// formal: no decision — Borrow the original Store transition and optional provider predecessor.
pub(super) fn image_boot_permit(permit: &ImageUpdatePermit) -> ImageBootPermit<'_> {
    ImageBootPermit {
        transition: &permit.transition,
        predecessor: permit.predecessor.as_ref(),
    }
}

impl NativeImageUpdate {
    // formal: core — Supply the exact admitted inputs and original typed Store and receiver hooks. | native_image_boot::boot_image_update
    pub(super) async fn boot(
        &self,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        original: &RuntimeAdoptionRequest,
        permit: &ImageUpdatePermit,
        image: &str,
        generation: u64,
    ) -> Result<(RuntimeHandle, RuntimeStatus, OperationContext), PhaseBError> {
        native_image_boot::boot_image_update(
            ImageBootRequest {
                context: ctx,
                sandbox,
                original,
                permit,
                image,
                generation,
            },
            self.adapter.as_ref(),
            self.funding.as_ref(),
            image_boot_permit,
            ImageBootPorts {
                replay: |effect| crate::sandbox::worker::image_update_replay_permit(ctx, effect),
                read: |effect| self.read_permit(ctx, effect),
                reserve: |target: cma_sandbox_ops::worker::lifecycle::home_recovery::RetainedReceiverTarget| async move {
                    self.store
                        .reserve_receiver_incarnation(
                            ctx,
                            ReceiverIncarnationTarget {
                                revision: target.revision,
                                runtime_id: &target.runtime_id,
                                generation: target.generation,
                                home_identity: &target.home_identity,
                            },
                        )
                        .await
                },
                placement: || crate::sandbox::worker::require_sandbox_provider_placement(ctx),
                bind: |reservation, runtime, observed| async move {
                    let context = crate::sandbox::receiver_incarnation::bind_verified_receiver(
                        &self.store,
                        self.adapter.as_ref(),
                        ctx,
                        &reservation,
                        &runtime,
                        &observed,
                    )
                    .await?;
                    Ok((runtime, observed, context))
                },
            },
        )
        .await
    }
}
