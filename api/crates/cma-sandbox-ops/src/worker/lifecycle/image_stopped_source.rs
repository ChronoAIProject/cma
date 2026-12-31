//! Inspect the exact stopped source of an unlaunched image change.

use std::{future::Future, time::Duration};

use cma_operation_runner::fenced_timeout::{OperationContext, PhaseBError};
use layer2_core::sandbox::{store::SandboxStoreError, RuntimeBinding, Sandbox};
use layer3_adapter::{
    RetainedStartupPolicyControl, RetainedStartupPolicyPredecessor, RuntimeAdoptionRequest,
};

use crate::{rules::RuntimeBindingEvidence, runtime_attachment::recovery_runtime_request};

use super::{
    image_update_admission::{
        image_parked_probe, image_target_readback_matches, image_unlaunched_source,
        ImageProbeBinding, ImageStoppedRollback, ImageTargetReadback, ImageUnlaunchedSource,
    },
    image_update_refusal::{image_update_provider_error, image_update_store_error},
    revive_rules::{stopped_predecessor_matches, RetainedSource, StoppedPredecessor},
};

pub struct StoppedImageTarget<'a> {
    pub request_id: &'a str,
    pub operation_id: &'a str,
    pub origin_fence: u64,
    pub image: &'a str,
    pub original: &'a RuntimeBinding,
    pub generation: u64,
}

impl StoppedImageTarget<'_> {
    // formal: no decision — Borrow the same complete original binding used to render the adoption request.
    fn readback(&self) -> ImageTargetReadback<'_> {
        let RuntimeBinding {
            boot_id,
            runtime_id,
            runtime_version,
            provision_generation,
            bound_at,
        } = self.original;
        ImageTargetReadback {
            request_id: self.request_id,
            operation_id: self.operation_id,
            origin_fence: self.origin_fence,
            image: self.image,
            original: RuntimeBindingEvidence {
                boot: boot_id.as_deref(),
                handle: runtime_id,
                version: runtime_version,
                generation: *provision_generation,
                bound_at,
            },
            generation: self.generation,
        }
    }
}

type ImageAdmission<Target, Rollback> = Option<(Sandbox, Target, Option<Rollback>)>;
type StoppedSourceError = PhaseBError<Duration, tokio::time::Instant>;

// formal: blocked — Read custody, inspect the admitted source, and return its observation only after an exact second read. | Store and provider futures and exact Sandbox and rollback equality | image_unlaunched_source, stopped_predecessor_matches, image_target_readback_matches | image_stopped_source::stopped_source_rereads_the_entire_admission_only_after_provider_confirmation
pub async fn prove_stopped_image_source<'a, Target, Rollback, Read>(
    context: &OperationContext,
    deployment: &str,
    read: impl Fn() -> Read,
    target: fn(&Target) -> StoppedImageTarget<'_>,
    rollback: fn(&Rollback) -> ImageStoppedRollback,
    policy: impl FnOnce() -> Option<&'a dyn RetainedStartupPolicyControl>,
) -> Result<Option<RetainedStartupPolicyPredecessor>, StoppedSourceError>
where
    Read: Future<Output = Result<ImageAdmission<Target, Rollback>, SandboxStoreError>>,
    Rollback: Eq,
{
    let Some((sandbox, admitted, held_rollback)) =
        read().await.map_err(image_update_store_error)?
    else {
        return Ok(None);
    };
    let admitted = target(&admitted);
    let Some(probe) = image_unlaunched_source(
        context.lease.phase,
        ImageProbeBinding {
            image: admitted.image,
            generation: admitted.generation,
        },
        &admitted.original.runtime_version,
        held_rollback.as_ref().map(rollback),
    ) else {
        return Ok(None);
    };
    let original = recovery_runtime_request(&sandbox, admitted.original, deployment)
        .map_err(|error| image_update_provider_error(&error))?;
    let Some(stopped) = inspect_stopped_image_source(&original, probe, policy).await else {
        return Ok(None);
    };
    let Some((current_sandbox, current_target, current_rollback)) =
        read().await.map_err(image_update_store_error)?
    else {
        return Ok(None);
    };
    if current_sandbox == sandbox
        && image_target_readback_matches(admitted.readback(), target(&current_target).readback())
        && current_rollback == held_rollback
    {
        Ok(Some(stopped))
    } else {
        Ok(None)
    }
}

// formal: no decision — Copy the original adoption request with the admitted image and generation.
pub fn image_runtime_request(
    original: &RuntimeAdoptionRequest,
    image: &str,
    generation: u64,
) -> RuntimeAdoptionRequest {
    let mut request = original.clone();
    request.spec.runtime_image = Some(image.to_owned());
    request.generation = generation;
    request.with_expected_image(image)
}

// formal: blocked — Inspect only the proved primary and eligible parked source, retaining the exact qualified provider observation. | RuntimeAdoptionRequest, Home receipt and provider future | image_parked_probe, stopped_predecessor_matches | image_stopped_source::stopped_probe_uses_parked_source_only_when_primary_cannot_qualify
pub async fn inspect_stopped_image_source<'a>(
    original: &RuntimeAdoptionRequest,
    probe: ImageUnlaunchedSource<'_>,
    policy: impl FnOnce() -> Option<&'a dyn RetainedStartupPolicyControl>,
) -> Option<RetainedStartupPolicyPredecessor> {
    let source = probe.primary_override.map_or_else(
        || original.clone(),
        |binding| image_runtime_request(original, binding.image, binding.generation),
    );
    let policy = policy()?;
    let mut stopped = policy
        .inspect_retained_startup_policy(&source)
        .await
        .ok()
        .filter(|observed| qualifies_stopped_image_source(&source, observed));
    if let Some(binding) = image_parked_probe(stopped.as_ref(), probe.parked_fallback) {
        let parked = image_runtime_request(original, binding.image, binding.generation);
        stopped = policy
            .inspect_retained_startup_policy(&parked)
            .await
            .ok()
            .filter(|observed| qualifies_stopped_image_source(&parked, observed));
    }
    stopped
}

// formal: blocked — Observe the actual native Home and pass its identity, image and generation to the exact stopped-source rule. | HomeVolumeAttachment::identity and native provider records | stopped_predecessor_matches | image_stopped_source::stopped_probe_uses_parked_source_only_when_primary_cannot_qualify
fn qualifies_stopped_image_source(
    request: &RuntimeAdoptionRequest,
    observed: &RetainedStartupPolicyPredecessor,
) -> bool {
    request.spec.home_volume.as_ref().is_some_and(|home| {
        home.receipt
            .native_authority
            .as_ref()
            .is_some_and(|authority| {
                let home_identity = home.identity().ok();
                stopped_predecessor_matches(
                    RetainedSource {
                        uid: &authority.sandbox_uid,
                        home_identity: home_identity.as_deref(),
                        generation: request.generation,
                        image: request.expected_image.as_deref(),
                    },
                    StoppedPredecessor {
                        uid: &observed.uid,
                        home_identity: &observed.home_identity,
                        generation: observed.generation,
                        image: &observed.image,
                        resource_version: &observed.resource_version,
                    },
                )
            })
    })
}
