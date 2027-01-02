use cma_sandbox_domain::custom_runtime_authority::*;
use cma_sandbox_domain::bootstrap_inputs::home_attachment_receipt;
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn custom_image_fallback_keeps_its_authority_order() {
    let binding = Some("bound");
    let machine = Some("machine");
    let current = Some("effective");
    let profile = Some("profile");
    assert_eq!(effective_image(true, current, profile), None);
    assert_eq!(effective_image(false, current, profile), current);
    assert_eq!(effective_image(false, None, profile), profile);
    assert_eq!(
        binding_image(true, binding, machine, current, profile),
        binding
    );
    assert_eq!(
        binding_image(true, None, machine, current, profile),
        machine
    );
    assert_eq!(binding_image(true, None, None, current, profile), profile);
    assert_eq!(
        binding_image(false, binding, machine, None, profile),
        profile
    );
    assert_eq!(
        binding_image(false, binding, machine, current, profile),
        binding
    );
    assert_eq!(
        binding_image(false, None, machine, current, profile),
        current
    );
}

#[test]
fn only_an_unreleased_home_keeps_its_exact_attachment_receipt() {
    assert_eq!(home_attachment_receipt(true, Some(19)), None);
    assert_eq!(home_attachment_receipt(false, None::<u32>), None);
    assert_eq!(home_attachment_receipt(false, Some(23)), Some(23));
}

#[test]
fn custom_origin_requires_the_complete_profile_and_native_home() {
    assert_eq!(custom_capture_image(true, Some("profile")), None);
    assert_eq!(custom_capture_image(false, None), None);
    assert_eq!(custom_capture_image(false, Some("profile")), Some("profile"));
    let exact = || RuntimeProfileIdentity {
        sandbox: "sandbox",
        owner: "owner",
        profile: "profile",
        revision: 7,
        digest: "digest",
        image: Some("image"),
    };
    assert!(custom_origin_identity(exact(), exact()));
    for wrong in [
        RuntimeProfileIdentity {
            sandbox: "other",
            ..exact()
        },
        RuntimeProfileIdentity {
            owner: "other",
            ..exact()
        },
        RuntimeProfileIdentity {
            profile: "other",
            ..exact()
        },
        RuntimeProfileIdentity {
            revision: 8,
            ..exact()
        },
        RuntimeProfileIdentity {
            digest: "other",
            ..exact()
        },
        RuntimeProfileIdentity {
            image: None,
            ..exact()
        },
    ] {
        assert!(!custom_origin_identity(exact(), wrong));
    }
    assert!(custom_home_identity(
        "sandbox", "sandbox", true, true, true, true
    ));
    assert!(!custom_home_identity(
        "sandbox", "other", true, true, true, true
    ));
    assert!(!custom_home_identity(
        "sandbox", "sandbox", false, true, true, true
    ));
    assert!(!custom_home_identity(
        "sandbox", "sandbox", true, false, true, true
    ));
    assert!(!custom_home_identity(
        "sandbox", "sandbox", true, true, false, true
    ));
    assert!(!custom_home_identity(
        "sandbox", "sandbox", true, true, true, false
    ));
}

#[test]
fn custom_migration_obeys_key_revision_and_repository_bounds() {
    assert!(custom_migration_request("request", 7, 7));
    assert!(!custom_migration_request("request", 0, 7));
    assert!(!custom_migration_request("request", 8, 7));
    assert!(!custom_migration_request("\u{2003}", 7, 7));
    assert!(!custom_migration_request("request\u{0085}", 7, 7));
    assert!(custom_migration_request(&"é".repeat(128), 7, 7));
    assert!(!custom_migration_request(&"é".repeat(129), 7, 7));
    assert!(custom_repository_size(512));
    assert!(!custom_repository_size(513));
    assert_eq!(
        custom_repository(Some(("registry:5000/team/runtime", b"runtime"))),
        Some("registry:5000/team/runtime")
    );
    assert_eq!(
        custom_repository(Some(("registry/runtime:tag", b"runtime:tag"))),
        None
    );
    assert_eq!(custom_repository(None), None);
    assert!(custom_repository_matches(
        Some("repo"),
        Some("repo"),
        Some("repo")
    ));
    assert!(!custom_repository_matches(
        Some("repo"),
        Some("old"),
        Some("repo")
    ));
    assert!(!custom_repository_matches(Some("repo"), Some("repo"), None));
}

#[test]
fn custom_state_matches_only_its_pending_or_completed_image() {
    let pending = || CustomRuntimeState {
        source_generation: 4,
        high_water: 5,
        expected: "old",
        target: "new",
        effective: "old",
        completion: None,
    };
    assert!(custom_state_valid(pending()));
    assert!(!custom_state_valid(CustomRuntimeState {
        effective: "new",
        ..pending()
    }));
    assert!(!custom_state_valid(CustomRuntimeState {
        source_generation: 0,
        ..pending()
    }));
    assert!(!custom_state_valid(CustomRuntimeState {
        source_generation: 6,
        ..pending()
    }));
    assert!(!custom_state_valid(CustomRuntimeState {
        target: "old",
        ..pending()
    }));
    assert!(custom_state_valid(CustomRuntimeState {
        completion: Some(true),
        effective: "new",
        ..pending()
    }));
    assert!(!custom_state_valid(CustomRuntimeState {
        completion: Some(false),
        effective: "new",
        ..pending()
    }));
    assert_eq!(custom_runtime_validation::<u8>(None), Ok(()));
    assert_eq!(custom_runtime_validation(Some(Err(41u8))), Err(41));
}

#[test]
fn a_pending_runtime_update_keeps_its_original_manual_request() {
    let manual = RuntimeUpdateRequest {
        automatic: false,
        image: "new",
        completed: false,
        started: false,
    };
    assert!(custom_update_request_valid(
        true,
        Some(manual),
        Some("new"),
        "old",
        "new"
    ));
    assert!(custom_update_request_valid(
        true,
        Some(manual),
        Some("old"),
        "old",
        "new"
    ));
    assert!(!custom_update_request_valid(
        true,
        None,
        Some("new"),
        "old",
        "new"
    ));
    assert!(!custom_update_request_valid(
        true,
        Some(RuntimeUpdateRequest {
            automatic: true,
            ..manual
        }),
        None,
        "old",
        "new"
    ));
    assert!(!custom_update_request_valid(
        true,
        Some(RuntimeUpdateRequest {
            completed: true,
            ..manual
        }),
        None,
        "old",
        "new"
    ));
    assert!(!custom_update_request_valid(
        true,
        Some(manual),
        Some("other"),
        "old",
        "new"
    ));
    assert!(!custom_update_request_valid(
        false,
        None,
        Some("new"),
        "old",
        "new"
    ));
    assert!(custom_update_request_valid(false, None, None, "new", "new"));
}

#[test]
fn the_retained_runtime_admits_only_its_started_successor() {
    let successor = || RetainedCustomBinding {
        handle: "runtime",
        required_handle: "runtime",
        image: "new",
        effective: "old",
        target: "new",
        pending: true,
        target_admitted: true,
        status: SandboxStatus::Active,
        started: true,
        source_generation: 4,
        generation: Some(5),
    };
    assert!(retained_custom_binding(successor()));
    assert!(retained_custom_binding(RetainedCustomBinding {
        image: "old",
        generation: None,
        started: false,
        ..successor()
    }));
    assert!(!retained_custom_binding(RetainedCustomBinding {
        handle: "foreign",
        ..successor()
    }));
    assert!(!retained_custom_binding(RetainedCustomBinding {
        generation: Some(4),
        ..successor()
    }));
    assert!(!retained_custom_binding(RetainedCustomBinding {
        started: false,
        ..successor()
    }));
    assert!(!retained_custom_binding(RetainedCustomBinding {
        target_admitted: false,
        ..successor()
    }));
    for status in [
        SandboxStatus::Failed,
        SandboxStatus::Retiring,
        SandboxStatus::Retired,
    ] {
        assert!(retained_custom_binding(RetainedCustomBinding {
            target_admitted: false,
            status,
            ..successor()
        }));
    }
}

#[test]
fn the_legacy_recovery_candidate_keeps_the_exact_suspended_generation() {
    let failed = || LegacyRecoveryCoordinates {
        status: SandboxStatus::Failed,
        has_runtime: false,
        has_operation: false,
        has_work_lease: false,
        failure_class: Some("provisioning_failed"),
        has_failed_provision: false,
        has_runtime_provision: false,
        has_home_recovery: false,
        has_checkpoint: false,
        has_recovery: false,
        recovery_attempted: false,
        suspended_generation: Some(4),
        high_water: 5,
    };
    assert!(legacy_recovery_coordinates(failed()));
    assert!(!legacy_recovery_coordinates(LegacyRecoveryCoordinates {
        suspended_generation: Some(5),
        ..failed()
    }));
    assert!(!legacy_recovery_coordinates(LegacyRecoveryCoordinates {
        suspended_generation: Some(0),
        ..failed()
    }));
    assert!(!legacy_recovery_coordinates(LegacyRecoveryCoordinates {
        has_operation: true,
        ..failed()
    }));
    assert!(!legacy_recovery_coordinates(LegacyRecoveryCoordinates {
        recovery_attempted: true,
        ..failed()
    }));
    assert!(!legacy_recovery_coordinates(LegacyRecoveryCoordinates {
        failure_class: Some("provider_lost"),
        ..failed()
    }));
}
