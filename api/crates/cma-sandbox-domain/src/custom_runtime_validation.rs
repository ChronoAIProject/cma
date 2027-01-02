//! Validate a recorded custom-runtime origin, migration and binding.

use crate::status::SandboxStatus;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custom_runtime_validation_spec.rs");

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

/// The recorded request names the same Sandbox and uses the native Home layout.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures custom_home_identity_rule(sandbox, requested_sandbox, native, matches),
))]
pub fn custom_home_identity(sandbox: &str, requested_sandbox: &str, native: bool) -> bool {
    sandbox == requested_sandbox && native
}

/// Check the owner request key and the original revision before resolving its pins.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures custom_migration_request_rule(key, revision, current_revision, valid),
))]
pub fn custom_migration_request(key: &str, revision: u64, current_revision: u64) -> bool {
    nonblank(key)
        && key.as_bytes().len() <= 256
        && !key.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == crate::home_recovery::control_character(c)))]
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
                assert(component@[index as int] == b':');
                assert(!custom_repository_untagged(component@)) by {
                    if custom_repository_untagged(component@) {
                        assert(component@[index as int] != b':');
                    }
                }
            }
            return None;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(custom_repository_untagged(component@)); }
    Some(repository)
}

/// The requested old and new pins must stay in the captured profile's repository.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures custom_repository_match_rule(profile, requested, matches),
))]
pub fn custom_repository_matches(profile: Option<&str>, requested: Option<&str>) -> bool {
    match (profile, requested) {
        (Some(profile), Some(requested)) => profile == requested,
        (None, None) => true,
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
    pub expected: &'a str,
    pub target: &'a str,
    pub effective: &'a str,
    /// None means pending. A completed state keeps the result of parsing its own timestamp.
    pub completion: Option<bool>,
}

/// Reject an invalid source or identical pins before reading the completion clock.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures custom_state_source_rule(source, high_water, expected, target, valid),
))]
pub fn custom_state_source(source: u64, high_water: u64, expected: &str, target: &str) -> bool {
    source != 0 && source <= high_water && expected != target
}

/// A valid completion stamp makes the exact target effective. A pending record keeps the source.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures custom_state_rule(state, valid)))]
pub fn custom_state_valid(state: CustomRuntimeState<'_>) -> bool {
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
}

/// Check a pending migration's original manual request before reading the admitted target.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures custom_pending_update_rule(pending, request, target, valid),
))]
pub fn custom_pending_update_valid(
    pending: bool,
    request: Option<RuntimeUpdateRequest<'_>>,
    target: &str,
) -> bool {
    !pending
        || matches!(request, Some(request) if !request.automatic && request.image == target && !request.completed)
}

/// Any admitted target stays within the exact effective or still-pending pin.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures custom_admitted_update_rule(pending, admitted, effective, target, valid),
))]
pub fn custom_admitted_update_valid(
    pending: bool,
    admitted: Option<&str>,
    effective: &str,
    target: &str,
) -> bool {
    match admitted {
        Some(image) => image == effective || (pending && image == target),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CustomBindingAction {
    Refuse,
    Keep,
    CheckSuccessor,
}

/// Check the exact native handle and choose whether to check successor custody.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures custom_binding_action_rule(handle, required, image, effective, target, pending, action),
))]
pub fn custom_binding_action(
    handle: &str,
    required: &str,
    image: &str,
    effective: &str,
    target: &str,
    pending: bool,
) -> CustomBindingAction {
    if handle != required {
        CustomBindingAction::Refuse
    } else if image == effective {
        CustomBindingAction::Keep
    } else if pending && image == target {
        CustomBindingAction::CheckSuccessor
    } else {
        CustomBindingAction::Refuse
    }
}

/// A successor must carry the original started update and strictly advance its generation.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures retained_custom_binding_rule(status, admitted, started, source, generation, matches),
))]
pub fn retained_custom_binding(
    status: SandboxStatus,
    admitted: bool,
    started: bool,
    source: u64,
    generation: Option<u64>,
) -> bool {
    (admitted
        || matches!(
            status,
            SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired
        ))
        && started
        && matches!(generation, Some(generation) if generation > source)
}
