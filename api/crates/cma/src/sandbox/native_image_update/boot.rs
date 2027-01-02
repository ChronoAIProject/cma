use std::time::{Duration, SystemTime};

use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_boot_admission, image_boot_observation, image_launch_permit, ImageBootObservation,
    ImageBootStep, ImageProviderReplayLeg,
};
use layer2_core::sandbox::Sandbox;
use layer3_adapter::{
    RetainedStartupPolicyUpgrade, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest,
    RuntimeStatus, RuntimeStatusRequest,
};

use super::{adapter_error, classify_adapter_error, store_error, NativeImageUpdate};
use crate::sandbox::worker::fenced_timeout::{OperationContext, PhaseBError};
use crate::store::{ImageUpdateEffect, ImageUpdatePermit};

impl NativeImageUpdate {
    // formal: blocked — Drive the admitted native image launch and bind its exact observed receiver. | Funding, MongoDB, and Runtime provider ports | Read Home before funding, confirm the original permit after funding, validate RuntimeStatus for the original handle, then bind only a fresh ready boot. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::image_update_replays_exact_launch_before_or_after_provider_application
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
            .and_then(|home| home.attachment());
        let (identity, predecessor, leg) = image_boot_admission(
            home.as_ref().map(|home| home.identity()),
            permit.predecessor.as_ref(),
            ctx.lease.phase,
        )
        .ok_or(PhaseBError::Fatal)?;
        let mut spec = original.spec.clone();
        spec.runtime_image = Some(image.to_owned());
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
        let effect = match leg {
            ImageProviderReplayLeg::Target => ImageUpdateEffect::StartTarget,
            ImageProviderReplayLeg::Anchor => ImageUpdateEffect::StartAnchor,
        };
        let replay = crate::sandbox::worker::image_update_replay_permit(ctx, effect)?;
        if !image_launch_permit(
            Some(permit.pin()),
            replay.as_ref().map(ImageUpdatePermit::pin),
        ) {
            return Err(PhaseBError::CustodyLost);
        }
        // Funding can outlast this attempt's lease or the leg's deadline.
        // Recheck the admitted permit before calling the provider.
        let stored = self.read_permit(ctx, effect).await?;
        if !image_launch_permit(
            stored.as_ref().map(ImageUpdatePermit::pin),
            Some(permit.pin()),
        ) {
            return Err(PhaseBError::CustodyLost);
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
        if !matches!(
            image_boot_observation::<()>(ImageBootObservation::Handle {
                requested: original.handle.as_str(),
                returned: runtime.as_str(),
            }),
            ImageBootStep::ReadStatus,
        ) {
            return Err(PhaseBError::Fatal);
        }
        let observed = self
            .adapter
            .runtime_status(&runtime)
            .await
            .map_err(adapter_error)?;
        let validation = observed.validate_for(&RuntimeStatusRequest {
            sandbox_id: sandbox.id.to_string(),
            generation,
            home_identity: identity,
        });
        match image_boot_observation(ImageBootObservation::Status {
            validation,
            installation_ready: observed.installation_ready,
            restore_pending: observed.restore_pending,
            previous_boot: sandbox
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.boot_id.as_deref()),
            observed_boot: &observed.boot_id,
        }) {
            ImageBootStep::BindReceiver => (),
            ImageBootStep::InvalidStatus(error) => return Err(adapter_error(error.into())),
            ImageBootStep::Refused | ImageBootStep::ReadStatus => return Err(PhaseBError::Fatal),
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
