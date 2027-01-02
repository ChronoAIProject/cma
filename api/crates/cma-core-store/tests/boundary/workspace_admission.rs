use cma_core_store::workspace_admission::rules::*;
use layer2_core::sandbox::SandboxStatus;

const KINDS: [AdmissionKind; 4] = [
    AdmissionKind::Manual,
    AdmissionKind::Profile,
    AdmissionKind::Trigger,
    AdmissionKind::Lifecycle,
];

#[test]
fn admission_rules_bind_the_origin_and_the_sandbox() {
    for origin in KINDS {
        for kind in KINDS {
            let workspace = SubmittedWorkspace {
                origin,
                kind,
                revision: 1,
                unclaimed: true,
                operation_fence: None,
                commit: None,
                ready_at: None,
                failure: None,
                removed_at: None,
            };
            assert_eq!(admission_is_fresh(workspace), origin == kind);
            let earlier = match (kind, origin) {
                (AdmissionKind::Manual, _) => EarlierAdmission::Skip,
                (_, AdmissionKind::Manual) => EarlierAdmission::Refuse,
                _ => EarlierAdmission::Read,
            };
            assert_eq!(earlier_admission(kind, origin), earlier);
            for used in [
                SubmittedWorkspace {
                    revision: 0,
                    ..workspace
                },
                SubmittedWorkspace {
                    revision: 2,
                    ..workspace
                },
                SubmittedWorkspace {
                    unclaimed: false,
                    ..workspace
                },
                SubmittedWorkspace {
                    operation_fence: Some(1),
                    ..workspace
                },
                SubmittedWorkspace {
                    commit: Some("c0"),
                    ..workspace
                },
                SubmittedWorkspace {
                    ready_at: Some("at"),
                    ..workspace
                },
                SubmittedWorkspace {
                    failure: Some("class"),
                    ..workspace
                },
                SubmittedWorkspace {
                    removed_at: Some("at"),
                    ..workspace
                },
            ] {
                assert!(!admission_is_fresh(used), "{used:?}");
            }
        }
        assert_eq!(
            published_profile_is_read(origin),
            origin != AdmissionKind::Trigger
        );
    }

    let own = LifecycleOrigin {
        operation: Some("create"),
        profile_index: None,
        sandbox_operation: None,
    };
    let first = LifecycleOrigin {
        operation: None,
        profile_index: Some(0),
        sandbox_operation: Some("create"),
    };
    for (origin, belongs) in [
        (own, true),
        (first, true),
        (
            LifecycleOrigin {
                operation: Some("other"),
                ..first
            },
            false,
        ),
        (
            LifecycleOrigin {
                profile_index: Some(1),
                ..first
            },
            false,
        ),
        (
            LifecycleOrigin {
                profile_index: None,
                ..first
            },
            false,
        ),
        (
            LifecycleOrigin {
                sandbox_operation: Some("other"),
                ..first
            },
            false,
        ),
        (
            LifecycleOrigin {
                sandbox_operation: None,
                ..first
            },
            false,
        ),
    ] {
        assert_eq!(
            origin_belongs_to_operation(origin, "create"),
            belongs,
            "{origin:?}"
        );
    }

    assert_eq!(kind_of(false, false, false), AdmissionKind::Manual);
    assert_eq!(kind_of(true, false, false), AdmissionKind::Profile);
    assert_eq!(kind_of(false, true, false), AdmissionKind::Trigger);
    assert_eq!(kind_of(false, false, true), AdmissionKind::Lifecycle);
    for (catalogue, origin, published, next) in [
        (false, AdmissionKind::Trigger, None, ProfileCheck::Accepted),
        (
            true,
            AdmissionKind::Trigger,
            None,
            ProfileCheck::RequireFrozen,
        ),
        (
            true,
            AdmissionKind::Manual,
            None,
            ProfileCheck::ReadPublished,
        ),
        (
            true,
            AdmissionKind::Manual,
            Some(true),
            ProfileCheck::Accepted,
        ),
        (
            true,
            AdmissionKind::Manual,
            Some(false),
            ProfileCheck::RequireFrozen,
        ),
    ] {
        assert_eq!(profile_check(catalogue, origin, published), next);
    }

    assert!(name_is_free(None));
    assert!(!name_is_free(Some(())));
    for (live, maximum, refusal) in [
        (0, 1, None),
        (15, 16, None),
        (16, 16, Some(16)),
        (0, 0, Some(0)),
        (255, 16, Some(255)),
        (256, 16, Some(255)),
        (u64::MAX, u8::MAX, Some(255)),
    ] {
        assert_eq!(workspace_limit_refusal(live, maximum), refusal);
    }
    for (kind, cause) in [
        (AdmissionKind::Manual, "workspace"),
        (AdmissionKind::Lifecycle, "workspace"),
        (AdmissionKind::Trigger, "trigger"),
    ] {
        let paused = parent_effect(kind, SandboxStatus::Paused, "trigger", "workspace");
        assert_eq!(paused, ParentEffect::Revive(cause));
        for status in [SandboxStatus::Active, SandboxStatus::Reviving] {
            let running = parent_effect(kind, status, "trigger", "workspace");
            assert_eq!(running, ParentEffect::RecordActivity(cause));
        }
    }
    for status in [SandboxStatus::Paused, SandboxStatus::Provisioning] {
        let effect = parent_effect(AdmissionKind::Profile, status, "trigger", "workspace");
        assert_eq!(effect, ParentEffect::Keep);
    }
}

/// A reserved Workspace whose two Profiles are the same or not.
fn reserved_as(id: &str, same: bool) -> Option<ReservedWorkspace<'_, u8>> {
    Some(ReservedWorkspace {
        id,
        stored: &1,
        requested: if same { &1 } else { &2 },
    })
}

#[test]
fn an_admission_is_repeated_and_found_again_only_when_it_is_the_same() {
    assert!(stored_workspace_is_exact(Some(&1), &1, u8::eq));
    assert!(!stored_workspace_is_exact(Some(&2), &1, u8::eq));
    assert!(!stored_workspace_is_exact(None, &1, u8::eq));
    let stored = AdmittedIdentity {
        id: "wks_a",
        owner: "owner",
        profile: "wpr_a",
        profile_revision: 3,
        profile_digest: "digest",
        name: "project",
        path: "/home/cma/project",
    };
    assert!(admission_is_repeated(stored, stored, None, u8::eq));
    assert!(admission_is_repeated(
        stored,
        stored,
        reserved_as("wks_a", true),
        u8::eq
    ));
    assert!(!admission_is_repeated(
        stored,
        stored,
        reserved_as("wks_a", false),
        u8::eq
    ));
    assert!(!admission_is_repeated(
        stored,
        stored,
        reserved_as("wks_b", true),
        u8::eq
    ));
    for other in [
        AdmittedIdentity {
            owner: "other",
            ..stored
        },
        AdmittedIdentity {
            profile: "wpr_b",
            ..stored
        },
        AdmittedIdentity {
            profile_revision: 4,
            ..stored
        },
        AdmittedIdentity {
            profile_digest: "other",
            ..stored
        },
    ] {
        assert!(
            !admission_is_repeated(other, stored, None, u8::eq),
            "{other:?}"
        );
    }
    // The ID, the name and the path count only for a reserved Workspace.
    for (other, reserved) in [
        (
            AdmittedIdentity {
                id: "wks_b",
                ..stored
            },
            false,
        ),
        (
            AdmittedIdentity {
                name: "other",
                ..stored
            },
            false,
        ),
        (
            AdmittedIdentity {
                path: "/home/cma/other",
                ..stored
            },
            false,
        ),
    ] {
        assert!(
            admission_is_repeated(other, stored, None, u8::eq),
            "{other:?}"
        );
        let again = admission_is_repeated(other, stored, reserved_as("wks_a", true), u8::eq);
        assert_eq!(again, reserved, "{other:?}");
    }

    assert_eq!(insert_failure(true, true), InsertFailure::Duplicate);
    assert_eq!(insert_failure(true, false), InsertFailure::Duplicate);
    assert_eq!(insert_failure(false, true), InsertFailure::Retry);
    assert_eq!(insert_failure(false, false), InsertFailure::Driver);
    for (workspace, created, revival, committed) in [
        (true, Some(()), None, true),
        (true, Some(()), Some(Some(())), true),
        (false, Some(()), None, false),
        (true, None, None, false),
        (true, Some(()), Some(None), false),
    ] {
        assert_eq!(
            admission_is_committed(workspace, created, revival),
            committed
        );
    }
}

#[test]
fn only_new_workspaces_notify_and_revivals_notify_the_sandbox_first() {
    use cma_core_store::workspace_admission::rules::{
        committed_workspace_notices, CommittedWorkspace, WorkspaceNotice,
    };
    assert_eq!(
        committed_workspace_notices(CommittedWorkspace::Existing("existing")),
        ("existing", false, [None, None])
    );
    for (revived, sandbox) in [(false, None), (true, Some(WorkspaceNotice::Sandbox))] {
        assert_eq!(
            committed_workspace_notices(CommittedWorkspace::Created {
                workspace: "new",
                revived
            }),
            ("new", true, [sandbox, Some(WorkspaceNotice::Workspace)])
        );
    }
}
