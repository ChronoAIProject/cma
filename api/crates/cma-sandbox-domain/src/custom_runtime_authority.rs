//! Authority of a retained Sandbox's custom runtime image.

use crate::status::SandboxStatus;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custom_runtime_authority_spec.rs");

/// An explicit managed release owns its displayed image. Otherwise the recorded
/// custom image wins over the immutable profile.
#[cfg_attr(verus_keep_ghost, verus_spec(image =>
    ensures effective_image_rule(managed, effective, profile, image),
))]
pub fn effective_image<'a>(
    managed: bool,
    effective: Option<&'a str>,
    profile: Option<&'a str>,
) -> Option<&'a str> {
    match (managed, effective) {
        (true, _) => None,
        (false, Some(image)) => Some(image),
        (false, None) => profile,
    }
}

/// Inspection uses the retained binding when the applicable image authority has one.
#[cfg_attr(verus_keep_ghost, verus_spec(image =>
    ensures binding_image_rule(managed, bound, machine, effective, profile, image),
))]
pub fn binding_image<'a>(
    managed: bool,
    bound: Option<&'a str>,
    machine: Option<&'a str>,
    effective: Option<&'a str>,
    profile: Option<&'a str>,
) -> Option<&'a str> {
    match (managed, bound, machine, effective) {
        (true, Some(image), _, _) | (true, None, Some(image), _) => Some(image),
        (true, None, None, _) | (false, _, _, None) => profile,
        (false, Some(image), _, Some(_)) | (false, None, _, Some(image)) => Some(image),
    }
}

/// Only an explicitly selected profile image can grant a custom migration origin.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures custom_capture_image_rule(managed, profile, selected),
))]
pub fn custom_capture_image(managed: bool, profile: Option<&str>) -> Option<&str> {
    if managed {
        None
    } else {
        profile
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RuntimeProfileIdentity<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub profile: &'a str,
    pub revision: u32,
    pub digest: &'a str,
    pub image: Option<&'a str>,
}

/// The captured origin names the identical Sandbox, owner and immutable profile.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures custom_origin_identity_rule(saved, observed, matches),
))]
pub fn custom_origin_identity(
    saved: RuntimeProfileIdentity<'_>,
    observed: RuntimeProfileIdentity<'_>,
) -> bool {
    let same_image = match (saved.image, observed.image) {
        (Some(saved), Some(observed)) => saved == observed,
        (None, None) => true,
        _ => false,
    };
    saved.sandbox == observed.sandbox
        && saved.owner == observed.owner
        && saved.profile == observed.profile
        && saved.revision == observed.revision
        && saved.digest == observed.digest
        && same_image
}

/// The observed Home has the recorded native request, receipt and claim.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures custom_home_identity_rule(sandbox, requested_sandbox, native, same_request, same_receipt, same_claim, matches),
))]
pub fn custom_home_identity(
    sandbox: &str,
    requested_sandbox: &str,
    native: bool,
    same_request: bool,
    same_receipt: bool,
    same_claim: bool,
) -> bool {
    sandbox == requested_sandbox && native && same_request && same_receipt && same_claim
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures custom_migration_request_rule(key, revision, current_revision, valid),
))]
pub fn custom_migration_request(key: &str, revision: u64, current_revision: u64) -> bool {
    nonblank(key)
        && key.as_bytes().len() <= 256
        && !key.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == control_character(c)))]
            |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c),
        )
        && revision != 0
        && revision <= current_revision
}

/// Check the custom migration image length before qualifying the pinned syntax.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures custom_repository_size_rule(image_bytes, eligible),
))]
pub fn custom_repository_size(image_bytes: usize) -> bool {
    image_bytes <= 512
}

/// Keep the actual repository when the final component carries no tag.
/// A registry port is allowed.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures custom_repository_rule(repository, valid),
))]
pub fn custom_repository<'a>(repository: Option<(&'a str, &'a [u8])>) -> Option<&'a str> {
    let Some((repository, component)) = repository else {
        return None;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= component.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] component@[i] != b':',
        decreases component.len() - index,
    ))]
    while index < component.len() {
        if component[index] == b':' {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < component@.len() && #[trigger] component@[i] == b':') by {
                    assert(component@[index as int] == b':');
                }
            }
            return None;
        }
        index += 1;
    }
    Some(repository)
}

/// The requested old and new pins must stay in the captured profile's repository.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures custom_repository_match_rule(profile, expected, target, matches),
))]
pub fn custom_repository_matches(
    profile: Option<&str>,
    expected: Option<&str>,
    target: Option<&str>,
) -> bool {
    match (profile, expected, target) {
        (Some(profile), Some(expected), Some(target)) => profile == expected && profile == target,
        (None, None, None) => true,
        _ => false,
    }
}

/// Historic data without a custom record keeps the original successful validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures custom_runtime_validation_rule(observed, result),
))]
pub fn custom_runtime_validation<E>(observed: Option<Result<(), E>>) -> Result<(), E> {
    match observed {
        Some(result) => result,
        None => Ok(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CustomRuntimeState<'a> {
    pub source_generation: u64,
    pub high_water: u64,
    pub expected: &'a str,
    pub target: &'a str,
    pub effective: &'a str,
    /// None means pending. A completed state keeps the result of parsing its own timestamp.
    pub completion: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures custom_state_rule(state, valid)))]
pub fn custom_state_valid(state: CustomRuntimeState<'_>) -> bool {
    if state.source_generation == 0
        || state.source_generation > state.high_water
        || state.expected == state.target
    {
        return false;
    }
    match state.completion {
        None => state.effective == state.expected,
        Some(parsed) => parsed && state.effective == state.target,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RuntimeUpdateRequest<'a> {
    pub automatic: bool,
    pub image: &'a str,
    pub completed: bool,
    pub started: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures custom_update_request_rule(pending, request, admitted, effective, target, valid),
))]
pub fn custom_update_request_valid(
    pending: bool,
    request: Option<RuntimeUpdateRequest<'_>>,
    admitted: Option<&str>,
    effective: &str,
    target: &str,
) -> bool {
    if pending {
        let Some(request) = request else {
            return false;
        };
        if request.automatic || request.image != target || request.completed {
            return false;
        }
    }
    match admitted {
        Some(image) => image == effective || (pending && image == target),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedCustomBinding<'a> {
    pub handle: &'a str,
    pub required_handle: &'a str,
    pub image: &'a str,
    pub effective: &'a str,
    pub target: &'a str,
    pub pending: bool,
    pub target_admitted: bool,
    pub status: SandboxStatus,
    pub started: bool,
    pub source_generation: u64,
    pub generation: Option<u64>,
}

/// A successor may be inspected only after the original request started and
/// while the replaced binding still carries that request's exact authority.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retained_custom_binding_rule(binding, matches)))]
pub fn retained_custom_binding(binding: RetainedCustomBinding<'_>) -> bool {
    if binding.handle != binding.required_handle {
        return false;
    }
    if binding.image == binding.effective {
        return true;
    }
    binding.pending
        && binding.image == binding.target
        && (binding.target_admitted
            || matches!(
                binding.status,
                SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired
            ))
        && binding.started
        && match binding.generation {
            Some(generation) => generation > binding.source_generation,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LegacyRecoveryCoordinates<'a> {
    pub status: SandboxStatus,
    pub has_runtime: bool,
    pub has_operation: bool,
    pub has_work_lease: bool,
    pub failure_class: Option<&'a str>,
    pub has_failed_provision: bool,
    pub has_runtime_provision: bool,
    pub has_home_recovery: bool,
    pub has_checkpoint: bool,
    pub has_recovery: bool,
    pub recovery_attempted: bool,
    pub suspended_generation: Option<u64>,
    pub high_water: u64,
}

/// Preselect the original failed allocation coordinates before reading the
/// independent retained runtime and Home eligibility.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures legacy_recovery_coordinates_rule(coordinates, eligible),
))]
pub fn legacy_recovery_coordinates(coordinates: LegacyRecoveryCoordinates<'_>) -> bool {
    let Some(failure_class) = coordinates.failure_class else {
        return false;
    };
    let Some(generation) = coordinates.suspended_generation else {
        return false;
    };
    matches!(coordinates.status, SandboxStatus::Failed)
        && !coordinates.has_runtime
        && !coordinates.has_operation
        && !coordinates.has_work_lease
        && failure_class == "provisioning_failed"
        && !coordinates.has_failed_provision
        && !coordinates.has_runtime_provision
        && !coordinates.has_home_recovery
        && !coordinates.has_checkpoint
        && !coordinates.has_recovery
        && !coordinates.recovery_attempted
        && generation > 0
        && generation < coordinates.high_water
}
