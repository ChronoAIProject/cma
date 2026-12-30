use std::time::{Duration, SystemTime};

use cma_sandbox_ops::worker::lifecycle::{
    image_update_admission::{
        image_boot_leg, image_launch_permit_current, ImageLaunchPermitRead, ImageUpdateLeg,
    },
    image_update_reopen::image_update_boot_ready,
    reopen_rules::reopen_handle_matches,
};
use layer2_core::sandbox::Sandbox;
use layer3_adapter::{
    RetainedStartupPolicyUpgrade, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest,
    RuntimeStatus, RuntimeStatusRequest,
};

use super::{
    adapter_error, classify_adapter_error, launch_permit_identity, store_error, NativeImageUpdate,
};
use crate::sandbox::worker::fenced_timeout::{OperationContext, PhaseBError};
use crate::store::{ImageUpdateEffect, ImageUpdatePermit};

impl NativeImageUpdate {
    pub(super) async fn boot(
        &self,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        original: &RuntimeAdoptionRequest,
        permit: &ImageUpdatePermit,
        image: &str,
        generation: u64,
    ) -> Result<(RuntimeHandle, RuntimeStatus, OperationContext), PhaseBError> {
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(PhaseBError::Fatal)?;
        let identity = home.identity().map_err(|_| PhaseBError::Fatal)?;
        let mut spec = original.spec.clone();
        spec.runtime_image = Some(image.to_owned());
        let predecessor = permit.predecessor.as_ref().ok_or(PhaseBError::Fatal)?;
        spec.retained_journal_recovery = Some(predecessor.journal_recovery);
        let mut successor = RuntimeProvisionRequest::new(generation, spec);
        let mut funding_basis = sandbox.clone();
        funding_basis.runtime = None;
        funding_basis.lifecycle.runtime_generation_high_water = generation;
        successor.funded_until = self
            .funding
            .ensure_coverage(&funding_basis, SystemTime::now())
            .await
            .map_err(|_| PhaseBError::RetryAfter(Duration::from_secs(1)))?;
        let effect = match image_boot_leg(ctx.lease.op_kind, ctx.lease.phase)
            .ok_or(PhaseBError::CustodyLost)?
        {
            ImageUpdateLeg::Target => ImageUpdateEffect::StartTarget,
            ImageUpdateLeg::Rollback => ImageUpdateEffect::StartAnchor,
        };
        if !image_launch_permit_current(
            Some(launch_permit_identity(permit)),
            ImageLaunchPermitRead::Replay(
                crate::sandbox::worker::image_update_replay_permit(ctx, effect)?
                    .as_ref()
                    .map(launch_permit_identity),
            ),
        ) {
            return Err(PhaseBError::CustodyLost);
        }
        // Funding can outlast this attempt's lease or the leg's deadline.
        // Recheck the admitted permit before calling the provider.
        {
            let observed = self.read_permit(ctx, effect).await?;
            if !image_launch_permit_current(
                Some(launch_permit_identity(permit)),
                ImageLaunchPermitRead::Live(observed.as_ref().map(launch_permit_identity)),
            ) {
                return Err(PhaseBError::CustodyLost);
            }
        }
        let reservation = self
            .store
            .reserve_receiver_incarnation(
                ctx,
                crate::store::receiver_incarnation::ReceiverIncarnationTarget {
                    revision: sandbox.revision,
                    runtime_id: original.handle.as_str(),
                    generation,
                    home_identity: &identity,
                },
            )
            .await
            .map_err(store_error)?;
        crate::sandbox::worker::require_sandbox_provider_placement(ctx)?;
        let runtime = self
            .adapter
            .retained_startup_policy()
            .ok_or(PhaseBError::Fatal)?
            .upgrade_retained_runtime_policy(
                original,
                &successor,
                &RetainedStartupPolicyUpgrade {
                    operation_id: &permit.transition.operation_id,
                    predecessor,
                    target_image: image,
                    successor_generation: generation,
                    journal_recovery: predecessor.journal_recovery,
                },
            )
            .await
            .map_err(|error| {
                let mapped = classify_adapter_error(&error);
                if matches!(mapped, PhaseBError::Fatal) {
                    tracing::warn!(
                        sandbox_id = %sandbox.id,
                        operation_id = %ctx.lease.op_id,
                        target_image = %image,
                        generation,
                        %error,
                        "Image update runtime boot refused"
                    );
                }
                mapped
            })?;
        if !reopen_handle_matches(original.handle.as_str(), runtime.as_str()) {
            return Err(PhaseBError::Fatal);
        }
        let observed = self
            .adapter
            .runtime_status(&runtime)
            .await
            .map_err(adapter_error)?;
        observed
            .validate_for(&RuntimeStatusRequest {
                sandbox_id: sandbox.id.to_string(),
                generation,
                home_identity: identity,
            })
            .map_err(|error| adapter_error(error.into()))?;
        if !image_update_boot_ready(
            sandbox
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.boot_id.as_deref()),
            &observed.boot_id,
            observed.installation_ready,
            observed.restore_pending,
        ) {
            return Err(PhaseBError::Fatal);
        }
        let context = crate::sandbox::receiver_incarnation::bind_verified_receiver(
            &self.store,
            self.adapter.as_ref(),
            ctx,
            &reservation,
            &runtime,
            &observed,
        )
        .await
        .map_err(store_error)?;
        Ok((runtime, observed, context))
    }
}
