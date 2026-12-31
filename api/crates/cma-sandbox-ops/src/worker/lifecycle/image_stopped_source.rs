//! Inspect the exact stopped source of an unlaunched image change.

use layer3_adapter::{
    RetainedStartupPolicyControl, RetainedStartupPolicyPredecessor, RuntimeAdoptionRequest,
};

use super::{
    image_update_admission::{image_parked_probe, ImageUnlaunchedSource},
    revive_rules::{stopped_predecessor_matches, RetainedSource, StoppedPredecessor},
};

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
