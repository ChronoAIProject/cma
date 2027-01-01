verus! {

pub open spec fn trigger_machine_image_expected(view: RuntimeImageOriginView) -> Option<&str> {
    if *view.origin is Trigger
        && view.recorded is Some && view.recorded->0 is ManagedMachine
        && view.profile_image is None && !view.custom_runtime
        && view.trigger_image is Some && view.trigger_image->0@.len() > 0
    {
        view.trigger_image
    } else {
        None
    }
}

pub open spec fn trigger_machine_image_rule(view: RuntimeImageOriginView, result: Option<&str>) -> bool {
    result == trigger_machine_image_expected(view)
}

pub open spec fn retained_runtime_lane_rule(
    recorded: Option<SandboxRuntimeImageOrigin>, profile_image: Option<&str>, lane: Option<ReleasedLane>,
) -> bool {
    lane == match recorded {
        Some(SandboxRuntimeImageOrigin::ManagedDesktop) => Some(ReleasedLane::Agent),
        Some(SandboxRuntimeImageOrigin::ManagedMachine) => Some(ReleasedLane::Machine),
        None if profile_image is None => Some(ReleasedLane::Agent),
        _ => None,
    }
}

pub open spec fn managed_desktop_image_rule(recorded: Option<SandboxRuntimeImageOrigin>, managed: bool) -> bool {
    managed == (recorded is Some && (recorded->0 is ManagedDesktop || recorded->0 is ManagedMachine))
}

pub open spec fn managed_desktop_runtime_rule(
    recorded: Option<SandboxRuntimeImageOrigin>, status: SandboxStatus, interrupted: bool,
    binding: Option<&RuntimeBinding>, confirmed: bool,
) -> bool {
    confirmed == (managed_desktop_image_rule(recorded, false)
        || ((status is Active || status is Paused) && !interrupted
            && binding is Some && binding->0.boot_id is Some && binding->0.provision_generation is Some))
}

pub open spec fn retained_image_origin_rule(
    view: RuntimeImageOriginView, result: Result<(), SandboxModelError>,
) -> bool {
    let trigger_invalid = view.trigger_image is Some && trigger_machine_image_expected(view) is None;
    let ordinary_invalid = view.trigger_image is None && view.recorded is Some
        && (!(*view.origin is Lifecycle)
            || !(view.profile_image is Some && view.profile_image->0@.len() > 0)
            || (managed_desktop_image_rule(view.recorded, true) && view.custom_runtime));
    match result {
        Ok(()) => !trigger_invalid && !ordinary_invalid,
        Err(SandboxModelError::InvalidValue { field }) =>
            (trigger_invalid && field@ == "sandbox.trigger_machine_image"@)
            || (ordinary_invalid && field@ == "sandbox.runtime_image_origin"@),
        _ => false,
    }
}

}
