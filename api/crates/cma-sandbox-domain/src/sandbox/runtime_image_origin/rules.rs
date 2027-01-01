use crate::released_lane::ReleasedLane;
use crate::retained_runtime_migration::SandboxRuntimeImageOrigin;
use crate::runtime_binding::RuntimeBinding;
use crate::sandbox_origin::SandboxOrigin;
use crate::status::SandboxStatus;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The original admission namespace and immutable-image observations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RuntimeImageOriginView<'a> {
    pub origin: &'a SandboxOrigin,
    pub recorded: Option<SandboxRuntimeImageOrigin>,
    pub profile_image: Option<&'a str>,
    pub custom_runtime: bool,
    pub trigger_image: Option<&'a str>,
}

/// Select the original nonempty trigger image only for a managed Machine admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_machine_image_rule(view, result)))]
pub fn selected_trigger_machine_image(view: RuntimeImageOriginView<'_>) -> Option<&str> {
    if !matches!(view.origin, SandboxOrigin::Trigger { .. })
        || !matches!(
            view.recorded,
            Some(SandboxRuntimeImageOrigin::ManagedMachine)
        )
        || view.profile_image.is_some()
        || view.custom_runtime
    {
        return None;
    }
    match view.trigger_image {
        Some(image) if !image.is_empty() => Some(image),
        _ => None,
    }
}

/// Recorded lanes take precedence. A legacy absent origin defaults only with no profile image.
#[cfg_attr(verus_keep_ghost, verus_spec(lane => ensures retained_runtime_lane_rule(recorded, profile_image, lane)))]
pub fn retained_runtime_lane(
    recorded: Option<SandboxRuntimeImageOrigin>,
    profile_image: Option<&str>,
) -> Option<ReleasedLane> {
    match recorded {
        Some(SandboxRuntimeImageOrigin::ManagedDesktop) => Some(ReleasedLane::Agent),
        Some(SandboxRuntimeImageOrigin::ManagedMachine) => Some(ReleasedLane::Machine),
        None if profile_image.is_none() => Some(ReleasedLane::Agent),
        _ => None,
    }
}

/// Both deployment-managed image tags need explicit runtime confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(managed => ensures managed_desktop_image_rule(recorded, managed)))]
pub fn managed_desktop_image(recorded: Option<SandboxRuntimeImageOrigin>) -> bool {
    matches!(
        recorded,
        Some(SandboxRuntimeImageOrigin::ManagedDesktop | SandboxRuntimeImageOrigin::ManagedMachine)
    )
}

/// A managed runtime must be active or paused, uninterrupted, and retain boot and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures managed_desktop_runtime_rule(recorded, status, interrupted, binding, confirmed)))]
pub fn managed_desktop_runtime_is_confirmed(
    recorded: Option<SandboxRuntimeImageOrigin>,
    status: SandboxStatus,
    interrupted: bool,
    binding: Option<&RuntimeBinding>,
) -> bool {
    !managed_desktop_image(recorded)
        || (matches!(status, SandboxStatus::Active | SandboxStatus::Paused)
            && !interrupted
            && matches!(binding, Some(binding) if binding.boot_id.is_some() && binding.provision_generation.is_some()))
}

/// Validate a retained trigger image first. The ordinary image must match its admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_image_origin_rule(view, result)))]
pub fn retained_image_origin_valid(
    view: RuntimeImageOriginView<'_>,
) -> Result<(), SandboxModelError> {
    if view.trigger_image.is_some() {
        return if selected_trigger_machine_image(view).is_some() {
            Ok(())
        } else {
            Err(SandboxModelError::InvalidValue {
                field: "sandbox.trigger_machine_image",
            })
        };
    }
    if view.recorded.is_some()
        && (!matches!(view.origin, SandboxOrigin::Lifecycle { .. })
            || !matches!(view.profile_image, Some(image) if !image.is_empty())
            || (managed_desktop_image(view.recorded) && view.custom_runtime))
    {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.runtime_image_origin",
        });
    }
    Ok(())
}
