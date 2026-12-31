use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::runtime_image::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_managed_image_lane(profile_image: bool) {
    let machine = managed_image_lane(Some(ImageOrigin::ManagedMachine), profile_image);
    let desktop = managed_image_lane(Some(ImageOrigin::ManagedDesktop), profile_image);
    let selected = managed_image_lane(Some(ImageOrigin::UserSelected), profile_image);
    let legacy = managed_image_lane(None, profile_image);
    let ghost exact = machine == Some(ImageLane::Machine) && desktop == Some(ImageLane::Agent) && selected is None
        && legacy == (if profile_image { None } else { Some(ImageLane::Agent) });
    assert(exact); // checks managed_image_lane_rule with runtime_image_client::check_managed_image_lane in runtime_image::a_legacy_sandbox_without_a_profile_image_uses_the_agent_lane
}

pub fn check_admitted_update_target(at: &str) {
    let request = UpdateRequest { target: "image-v2", started_at: Some(at), completed_at: None, failed_at: None };
    let admitted = admitted_update_target(SandboxStatus::Rotating, Some(MajorOpKind::UpdateSandboxImage), Some(request));
    let queued = admitted_update_target(SandboxStatus::Rotating, Some(MajorOpKind::UpdateSandboxImage), Some(UpdateRequest { started_at: None, ..request }));
    let completed = admitted_update_target(SandboxStatus::Rotating, Some(MajorOpKind::UpdateSandboxImage), Some(UpdateRequest { completed_at: Some(at), ..request }));
    let failed = admitted_update_target(SandboxStatus::Rotating, Some(MajorOpKind::UpdateSandboxImage), Some(UpdateRequest { failed_at: Some(at), ..request }));
    let resumed = admitted_update_target(SandboxStatus::Active, Some(MajorOpKind::UpdateSandboxImage), Some(request));
    let paused = admitted_update_target(SandboxStatus::Rotating, Some(MajorOpKind::PauseSandbox), Some(request));
    let idle = admitted_update_target(SandboxStatus::Rotating, None, Some(request));
    let ghost exact = admitted is Some && admitted->0@ == "image-v2"@ && queued is None && completed is None && failed is None
        && resumed is None && paused is None && idle is None;
    assert(exact); // checks admitted_update_target_rule with runtime_image_client::check_admitted_update_target in runtime_image::only_a_started_open_request_of_the_running_rotation_is_admitted
}

} // verus!
