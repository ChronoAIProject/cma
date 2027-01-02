use cma_sandbox_domain::custom_runtime_validation::*;
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn custom_origin_requires_the_complete_profile_and_native_home() {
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
    assert!(custom_home_identity("sandbox", "sandbox", true));
    assert!(!custom_home_identity("sandbox", "other", true));
    assert!(!custom_home_identity("sandbox", "sandbox", false));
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
    assert!(custom_repository_matches(Some("repo"), Some("repo")));
    assert!(!custom_repository_matches(Some("repo"), Some("other")));
    assert!(!custom_repository_matches(Some("repo"), None));
    assert!(custom_repository_matches(None, None));
}

#[test]
fn custom_state_matches_only_its_pending_or_completed_image() {
    assert!(custom_state_source(4, 5, "old", "new"));
    assert!(!custom_state_source(0, 5, "old", "new"));
    assert!(!custom_state_source(6, 5, "old", "new"));
    assert!(!custom_state_source(4, 5, "old", "old"));
    let pending = || CustomRuntimeState {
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
    };
    assert!(custom_pending_update_valid(true, Some(manual), "new"));
    assert!(!custom_pending_update_valid(true, None, "new"));
    assert!(!custom_pending_update_valid(
        true,
        Some(RuntimeUpdateRequest {
            automatic: true,
            ..manual
        }),
        "new"
    ));
    assert!(!custom_pending_update_valid(
        true,
        Some(RuntimeUpdateRequest {
            completed: true,
            ..manual
        }),
        "new"
    ));
    assert!(!custom_pending_update_valid(true, Some(manual), "other"));
    assert!(custom_pending_update_valid(false, None, "new"));
    assert!(custom_admitted_update_valid(
        true,
        Some("new"),
        "old",
        "new"
    ));
    assert!(custom_admitted_update_valid(
        true,
        Some("old"),
        "old",
        "new"
    ));
    assert!(!custom_admitted_update_valid(
        true,
        Some("other"),
        "old",
        "new"
    ));
    assert!(!custom_admitted_update_valid(
        false,
        Some("new"),
        "old",
        "new"
    ));
    assert!(custom_admitted_update_valid(false, None, "new", "new"));
}

#[test]
fn the_retained_runtime_admits_only_its_started_successor() {
    let check = |handle, image, pending| {
        custom_binding_action(handle, "runtime", image, "old", "new", pending)
    };
    assert!(matches!(
        check("runtime", "old", false),
        CustomBindingAction::Keep
    ));
    assert!(matches!(
        check("runtime", "new", true),
        CustomBindingAction::CheckSuccessor
    ));
    assert!(matches!(
        check("foreign", "old", true),
        CustomBindingAction::Refuse
    ));
    assert!(matches!(
        check("runtime", "new", false),
        CustomBindingAction::Refuse
    ));
    assert!(matches!(
        check("runtime", "other", true),
        CustomBindingAction::Refuse
    ));
    assert!(retained_custom_binding(
        SandboxStatus::Active,
        true,
        true,
        4,
        Some(5)
    ));
    assert!(!retained_custom_binding(
        SandboxStatus::Active,
        true,
        true,
        4,
        Some(4)
    ));
    assert!(!retained_custom_binding(
        SandboxStatus::Active,
        true,
        true,
        4,
        None
    ));
    assert!(!retained_custom_binding(
        SandboxStatus::Active,
        true,
        false,
        4,
        Some(5)
    ));
    assert!(!retained_custom_binding(
        SandboxStatus::Active,
        false,
        true,
        4,
        Some(5)
    ));
    for status in [
        SandboxStatus::Failed,
        SandboxStatus::Retiring,
        SandboxStatus::Retired,
    ] {
        assert!(retained_custom_binding(status, false, true, 4, Some(5)));
    }
}
