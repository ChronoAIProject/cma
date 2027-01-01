use cma_sandbox_domain::released_lane::ReleasedLane;
use cma_sandbox_domain::retained_runtime_migration::SandboxRuntimeImageOrigin;
use cma_sandbox_domain::sandbox::runtime_image_origin::rules::*;
use cma_sandbox_domain::sandbox_origin::SandboxOrigin;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_trigger_machine_image(origin: &SandboxOrigin, image: &str)
    requires *origin is Trigger, image@.len() > 0,
{
    let view = RuntimeImageOriginView {
        origin,
        recorded: Some(SandboxRuntimeImageOrigin::ManagedMachine),
        profile_image: None,
        custom_runtime: false,
        trigger_image: Some(image),
    };
    let admitted = selected_trigger_machine_image(view);
    let custom = selected_trigger_machine_image(RuntimeImageOriginView { custom_runtime: true, ..view });
    assert(admitted == Some(image) && custom is None); // checks trigger_machine_image_rule with sandbox_runtime_image_origin_client::check_trigger_machine_image in runtime_image_origin::stored_image_origin_preserves_the_exact_namespace_and_image
}

pub fn check_retained_runtime_lane() {
    let legacy = retained_runtime_lane(None, None);
    let explicit = retained_runtime_lane(None, Some("profile-image"));
    let machine = retained_runtime_lane(Some(SandboxRuntimeImageOrigin::ManagedMachine), Some("profile-image"));
    let custom = retained_runtime_lane(Some(SandboxRuntimeImageOrigin::UserSelected), None);
    assert(legacy == Some(ReleasedLane::Agent) && explicit is None && machine == Some(ReleasedLane::Machine) && custom is None); // checks retained_runtime_lane_rule with sandbox_runtime_image_origin_client::check_retained_runtime_lane in runtime_image_origin::stored_image_origin_selects_the_original_lane_and_confirmation
}

pub fn check_managed_desktop_image() {
    let desktop = managed_desktop_image(Some(SandboxRuntimeImageOrigin::ManagedDesktop));
    let machine = managed_desktop_image(Some(SandboxRuntimeImageOrigin::ManagedMachine));
    let custom = managed_desktop_image(Some(SandboxRuntimeImageOrigin::UserSelected));
    let legacy = managed_desktop_image(None);
    assert(desktop && machine && !custom && !legacy); // checks managed_desktop_image_rule with sandbox_runtime_image_origin_client::check_managed_desktop_image in runtime_image_origin::stored_image_origin_selects_the_original_lane_and_confirmation
}

pub fn check_managed_desktop_runtime(binding: &cma_sandbox_domain::runtime_binding::RuntimeBinding)
    requires binding.boot_id is Some, binding.provision_generation is Some,
{
    let origin = Some(SandboxRuntimeImageOrigin::ManagedMachine);
    let custom = managed_desktop_runtime_is_confirmed(None, SandboxStatus::Failed, true, None);
    let running = managed_desktop_runtime_is_confirmed(origin, SandboxStatus::Active, false, Some(binding));
    let interrupted = managed_desktop_runtime_is_confirmed(origin, SandboxStatus::Active, true, Some(binding));
    let missing = managed_desktop_runtime_is_confirmed(origin, SandboxStatus::Paused, false, None);
    assert(custom && running && !interrupted && !missing); // checks managed_desktop_runtime_rule with sandbox_runtime_image_origin_client::check_managed_desktop_runtime in runtime_image_origin::stored_image_origin_selects_the_original_lane_and_confirmation
}

pub fn check_retained_image_origin(origin: &SandboxOrigin)
    requires *origin is Manual,
{
    let manual = RuntimeImageOriginView {
        origin,
        recorded: None,
        profile_image: None,
        custom_runtime: false,
        trigger_image: None,
    };
    let historical = retained_image_origin_valid(manual);
    let trigger = retained_image_origin_valid(RuntimeImageOriginView { trigger_image: Some("image"), ..manual });
    let recorded = retained_image_origin_valid(RuntimeImageOriginView {
        recorded: Some(SandboxRuntimeImageOrigin::ManagedDesktop), ..manual
    });
    let ghost trigger_refusal = match trigger {
        Err(SandboxModelError::InvalidValue { field }) => field@ == "sandbox.trigger_machine_image"@,
        _ => false,
    };
    let ghost origin_refusal = match recorded {
        Err(SandboxModelError::InvalidValue { field }) => field@ == "sandbox.runtime_image_origin"@,
        _ => false,
    };
    assert(historical is Ok && trigger_refusal && origin_refusal); // checks retained_image_origin_rule with sandbox_runtime_image_origin_client::check_retained_image_origin in runtime_image_origin::stored_image_origin_preserves_the_exact_namespace_and_image
}

}
