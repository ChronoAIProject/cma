use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::runtime_image::{
    admitted_update_target, managed_image_lane, ImageLane, ImageOrigin, UpdateRequest,
};
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn a_legacy_sandbox_without_a_profile_image_uses_the_agent_lane() {
    for (origin, profile_image, lane) in [
        (
            Some(ImageOrigin::ManagedMachine),
            false,
            Some(ImageLane::Machine),
        ),
        (
            Some(ImageOrigin::ManagedMachine),
            true,
            Some(ImageLane::Machine),
        ),
        (
            Some(ImageOrigin::ManagedDesktop),
            false,
            Some(ImageLane::Agent),
        ),
        (
            Some(ImageOrigin::ManagedDesktop),
            true,
            Some(ImageLane::Agent),
        ),
        (Some(ImageOrigin::UserSelected), false, None),
        (Some(ImageOrigin::UserSelected), true, None),
        (None, false, Some(ImageLane::Agent)),
        (None, true, None),
    ] {
        assert_eq!(managed_image_lane(origin, profile_image), lane);
    }
}

#[test]
fn only_a_started_open_request_of_the_running_rotation_is_admitted() {
    let at = Some("2026-09-05T00:30:01Z");
    let request = UpdateRequest {
        target: "image-v2",
        started_at: at,
        completed_at: None,
        failed_at: None,
    };
    let rotation = Some(MajorOpKind::UpdateSandboxImage);
    let rotating = |request| admitted_update_target(SandboxStatus::Rotating, rotation, request);
    assert_eq!(rotating(Some(request)), Some("image-v2"));
    assert_eq!(rotating(None), None);
    for refused in [
        UpdateRequest {
            started_at: None,
            ..request
        },
        UpdateRequest {
            completed_at: at,
            ..request
        },
        UpdateRequest {
            failed_at: at,
            ..request
        },
    ] {
        assert_eq!(rotating(Some(refused)), None);
    }
    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ] {
        assert_eq!(
            admitted_update_target(status, rotation, Some(request)),
            None
        );
    }
    for kind in [None, Some(MajorOpKind::PauseSandbox)] {
        assert_eq!(
            admitted_update_target(SandboxStatus::Rotating, kind, Some(request)),
            None
        );
    }
}
