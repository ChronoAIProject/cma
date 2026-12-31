//! Boot the exact admitted target or rollback image on the retained runtime.

use std::{
    future::Future,
    time::{Duration, SystemTime},
};

use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_operation_runner::fenced_timeout::{OperationContext, PhaseBError};
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::{
    RetainedStartupPolicyPredecessor, RetainedStartupPolicyUpgrade, RuntimeAdoptionRequest,
    RuntimeHandle, RuntimeProvisionRequest, RuntimeStatus, RuntimeStatusRequest,
    RuntimeTransitionAction, RuntimeTransitionPermit, SandboxAdapter,
};

use crate::{
    funding::SandboxFundingAdapter,
    native_image_boot_rules::{boot_funded_until, image_boot_effect},
    worker::lifecycle::{
        home_recovery::RetainedReceiverTarget,
        image_update_admission::{
            image_launch_permit_current, ImageLaunchPermit, ImageLaunchPermitRead,
            ImagePermitPredecessor,
        },
        image_update_refusal::{
            image_update_phase_refusal, image_update_provider_error, image_update_store_error,
        },
        image_update_reopen::image_update_boot_ready,
        reopen_rules::reopen_handle_matches,
    },
};

type BootError = PhaseBError<Duration, tokio::time::Instant>;

pub struct ImageBootRequest<'a, Permit> {
    pub context: &'a OperationContext,
    pub sandbox: &'a Sandbox,
    pub original: &'a RuntimeAdoptionRequest,
    pub permit: &'a Permit,
    pub image: &'a str,
    pub generation: u64,
}

#[derive(Clone, Copy)]
pub struct ImageBootPermit<'a> {
    pub transition: &'a RuntimeTransitionPermit,
    pub predecessor: Option<&'a RetainedStartupPolicyPredecessor>,
}

pub struct ImageBootPorts<Replay, Read, Reserve, Placement, Bind> {
    pub replay: Replay,
    pub read: Read,
    pub reserve: Reserve,
    pub placement: Placement,
    pub bind: Bind,
}

// formal: no decision — Borrow every field of the stored transition and its optional predecessor. | foreign permit view | Project the original adapter action tag and field values.
pub fn image_launch_permit_view(permit: ImageBootPermit<'_>) -> ImageLaunchPermit<'_> {
    let ImageBootPermit {
        transition,
        predecessor,
    } = permit;
    let RuntimeTransitionPermit {
        runtime,
        generation,
        controller_uid,
        resource_version,
        operation_id,
        action,
    } = transition;
    let resume = match action {
        RuntimeTransitionAction::Suspend => false,
        RuntimeTransitionAction::Resume => true,
    };
    ImageLaunchPermit {
        runtime: runtime.as_str(),
        generation: *generation,
        uid: controller_uid,
        revision: resource_version,
        operation: operation_id,
        resume,
        predecessor: predecessor.map(|predecessor| {
            let RetainedStartupPolicyPredecessor {
                uid,
                resource_version,
                request_sha256,
                home_identity,
                image,
                generation,
                journal_recovery,
            } = predecessor;
            ImagePermitPredecessor {
                uid,
                revision: resource_version,
                digest: request_sha256,
                home: home_identity,
                image,
                generation: *generation,
                journal_recovery: *journal_recovery,
            }
        }),
    }
}

// formal: blocked — Keep funding, replay, live permit, receiver, placement and provider observations in their original order. | SandboxAdapter, Store and clock | boot_funded_until, image_boot_effect, image_launch_permit_current, reopen_handle_matches, image_update_boot_ready | native_image_boot::boot_checks_permit_and_observed_receiver_in_order
pub async fn boot_image_update<
    Permit,
    Reservation,
    Replay,
    Read,
    ReadFuture,
    Reserve,
    ReserveFuture,
    Placement,
    Bind,
    BindFuture,
>(
    request: ImageBootRequest<'_, Permit>,
    adapter: &dyn SandboxAdapter,
    funding: &dyn SandboxFundingAdapter,
    permit_view: fn(&Permit) -> ImageBootPermit<'_>,
    ports: ImageBootPorts<Replay, Read, Reserve, Placement, Bind>,
) -> Result<(RuntimeHandle, RuntimeStatus, OperationContext), BootError>
where
    Replay: FnOnce(ImageUpdateEffect) -> Result<Option<Permit>, BootError>,
    Read: FnOnce(ImageUpdateEffect) -> ReadFuture,
    ReadFuture: Future<Output = Result<Option<Permit>, BootError>>,
    Reserve: FnOnce(RetainedReceiverTarget) -> ReserveFuture,
    ReserveFuture: Future<Output = Result<Reservation, SandboxStoreError>>,
    Placement: FnOnce() -> Result<(), BootError>,
    Bind: FnOnce(Reservation, RuntimeHandle, RuntimeStatus) -> BindFuture,
    BindFuture: Future<
        Output = Result<(RuntimeHandle, RuntimeStatus, OperationContext), SandboxStoreError>,
    >,
{
    let ImageBootRequest {
        context: ctx,
        sandbox,
        original,
        permit,
        image,
        generation,
    } = request;
    let ImageBootPorts {
        replay,
        read,
        reserve,
        placement,
        bind,
    } = ports;
    let permit = permit_view(permit);
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or(PhaseBError::Fatal)?;
    let identity = home.identity().map_err(|_| PhaseBError::Fatal)?;
    let mut spec = original.spec.clone();
    spec.runtime_image = Some(image.to_owned());
    let predecessor = permit.predecessor.ok_or(PhaseBError::Fatal)?;
    spec.retained_journal_recovery = Some(predecessor.journal_recovery);
    let mut successor = RuntimeProvisionRequest::new(generation, spec);
    let mut funding_basis = sandbox.clone();
    funding_basis.runtime = None;
    funding_basis.lifecycle.runtime_generation_high_water = generation;
    successor.funded_until = boot_funded_until(
        funding
            .ensure_coverage(&funding_basis, SystemTime::now())
            .await,
    )
    .map_err(image_update_phase_refusal)?;
    let effect =
        image_boot_effect(ctx.lease.op_kind, ctx.lease.phase).ok_or(PhaseBError::CustodyLost)?;
    let admitted = image_launch_permit_view(permit);
    if !image_launch_permit_current(
        Some(admitted),
        ImageLaunchPermitRead::Replay(
            replay(effect)?
                .as_ref()
                .map(|permit| image_launch_permit_view(permit_view(permit))),
        ),
    ) {
        return Err(PhaseBError::CustodyLost);
    }
    // Funding can outlast this attempt's lease or the leg's deadline.
    // Recheck the admitted permit before calling the provider.
    {
        let observed = read(effect).await?;
        if !image_launch_permit_current(
            Some(admitted),
            ImageLaunchPermitRead::Live(
                observed
                    .as_ref()
                    .map(|permit| image_launch_permit_view(permit_view(permit))),
            ),
        ) {
            return Err(PhaseBError::CustodyLost);
        }
    }
    let reservation = reserve(RetainedReceiverTarget {
        revision: sandbox.revision,
        runtime_id: original.handle.as_str().to_owned(),
        generation,
        home_identity: identity.clone(),
    })
    .await
    .map_err(image_update_store_error)?;
    placement()?;
    let runtime = adapter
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
            let mapped = image_update_provider_error(&error);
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
    let observed = adapter
        .runtime_status(&runtime)
        .await
        .map_err(|error| image_update_provider_error(&error))?;
    observed
        .validate_for(&RuntimeStatusRequest {
            sandbox_id: sandbox.id.to_string(),
            generation,
            home_identity: identity,
        })
        .map_err(|error| image_update_provider_error(&error.into()))?;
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
    bind(reservation, runtime, observed)
        .await
        .map_err(image_update_store_error)
}
