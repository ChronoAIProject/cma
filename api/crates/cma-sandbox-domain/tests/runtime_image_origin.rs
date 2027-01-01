use cma_sandbox_domain::retained_runtime_migration::{
    runtime_image_origin_preserved, SandboxRuntimeImageOrigin,
};

#[test]
fn ordinary_save_keeps_exact_image_origin() {
    let retained = [
        (None, "null"),
        (
            Some(SandboxRuntimeImageOrigin::ManagedDesktop),
            "\"managed_desktop\"",
        ),
        (
            Some(SandboxRuntimeImageOrigin::ManagedMachine),
            "\"managed_machine\"",
        ),
        (
            Some(SandboxRuntimeImageOrigin::UserSelected),
            "\"user_selected\"",
        ),
    ];
    for (current, wire) in retained {
        assert_eq!(serde_json::to_string(&current).unwrap(), wire);
        assert_eq!(
            serde_json::from_str::<Option<SandboxRuntimeImageOrigin>>(wire).unwrap(),
            current
        );
        for (next, next_wire) in retained {
            assert_eq!(
                runtime_image_origin_preserved(current, next),
                wire == next_wire
            );
        }
    }
}

use cma_sandbox_domain::released_lane::ReleasedLane;
use cma_sandbox_domain::sandbox::runtime_image_origin::rules::{
    managed_desktop_image, managed_desktop_runtime_is_confirmed,
};
use cma_sandbox_domain::sandbox_origin::SandboxOrigin;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::SandboxModelError;

mod sandbox_support;

#[test]
fn stored_image_origin_preserves_the_exact_namespace_and_image() {
    let mut sandbox = sandbox_support::sandbox();
    let trigger_refusal = Err(SandboxModelError::InvalidValue {
        field: "sandbox.trigger_machine_image",
    });
    let origin_refusal = Err(SandboxModelError::InvalidValue {
        field: "sandbox.runtime_image_origin",
    });
    assert_eq!(sandbox.validate_runtime_image_origin(), Ok(()));
    sandbox.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::ManagedMachine);
    assert_eq!(sandbox.validate_runtime_image_origin(), origin_refusal);
    sandbox.lifecycle.trigger_machine_image = Some(" original ".into());
    assert_eq!(sandbox.validate_runtime_image_origin(), trigger_refusal);

    sandbox.origin = SandboxOrigin::Trigger {
        launch_id: "trigger".into(),
    };
    assert_eq!(sandbox.trigger_machine_image(), Some(" original "));
    assert_eq!(sandbox.validate_runtime_image_origin(), Ok(()));
    sandbox.profile.content.runtime_image = Some(String::new());
    assert_eq!(sandbox.trigger_machine_image(), None);
    assert_eq!(sandbox.validate_runtime_image_origin(), trigger_refusal);
    sandbox.profile.content.runtime_image = None;
    sandbox.lifecycle.trigger_machine_image = Some(String::new());
    assert_eq!(sandbox.validate_runtime_image_origin(), trigger_refusal);

    sandbox.lifecycle.trigger_machine_image = None;
    sandbox.origin = SandboxOrigin::Lifecycle {
        operation_id: "lifecycle".into(),
    };
    assert_eq!(sandbox.validate_runtime_image_origin(), origin_refusal);
    sandbox.profile.content.runtime_image = Some("kept profile image".into());
    assert_eq!(sandbox.validate_runtime_image_origin(), Ok(()));
}

#[test]
fn stored_image_origin_selects_the_original_lane_and_confirmation() {
    use SandboxRuntimeImageOrigin::*;
    use SandboxStatus::*;

    let mut sandbox = sandbox_support::sandbox();
    let origins = [
        None,
        Some(ManagedDesktop),
        Some(ManagedMachine),
        Some(UserSelected),
    ];
    for profile_image in [Some("profile image".to_owned()), None] {
        sandbox.profile.content.runtime_image = profile_image.clone();
        for origin in origins {
            sandbox.lifecycle.runtime_image_origin = origin;
            let lane = match origin {
                Some(ManagedDesktop) => Some(ReleasedLane::Agent),
                Some(ManagedMachine) => Some(ReleasedLane::Machine),
                None if profile_image.is_none() => Some(ReleasedLane::Agent),
                _ => None,
            };
            assert_eq!(sandbox.managed_runtime_lane(), lane);
            assert_eq!(sandbox.has_managed_runtime_image(), lane.is_some());
            assert_eq!(
                sandbox.has_managed_desktop_image(),
                managed_desktop_image(origin)
            );
        }
    }
    let mut runtime = sandbox.runtime.clone().unwrap();
    for origin in origins {
        for status in [Active, Paused, Failed, Rotating] {
            for interrupted in [false, true] {
                for boot in [None, Some(String::new())] {
                    runtime.boot_id = boot;
                    for generation in [None, Some(0)] {
                        runtime.provision_generation = generation;
                        for binding in [None, Some(&runtime)] {
                            let managed = matches!(origin, Some(ManagedDesktop | ManagedMachine));
                            assert_eq!(
                                managed_desktop_runtime_is_confirmed(
                                    origin,
                                    status,
                                    interrupted,
                                    binding
                                ),
                                !managed
                                    || (matches!(status, Active | Paused)
                                        && !interrupted
                                        && binding.is_some()
                                        && runtime.boot_id.is_some()
                                        && generation.is_some()),
                            );
                        }
                    }
                }
            }
        }
    }
    sandbox.lifecycle.runtime_image_origin = Some(ManagedDesktop);
    sandbox.runtime.as_mut().unwrap().boot_id = Some("a".repeat(32));
    assert!(sandbox.managed_desktop_runtime_confirmed());
    sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
    sandbox.status = Paused;
    assert!(sandbox.managed_desktop_runtime_confirmed());
}
