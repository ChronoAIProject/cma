use cma_core_store::restart_ready_custody::{
    restart_ready_parent_guards, retained_runtime_binding_matches, retained_runtime_home_matches,
    retained_runtime_matches, RestartParentRevisions, RestartParents, RestartReadyGuards,
    RetainedRuntime,
};

#[test]
fn restart_ready_requires_the_exact_parent_revisions_and_ready_hierarchy() {
    let parents = RestartParents {
        sandbox_status: "active",
        workspace_status: "ready",
        worktree_status: "ready",
        sandbox_revision: 7,
        workspace_revision: 11,
        worktree_revision: 19,
        has_operation: false,
        has_checkpoint: false,
        credential_delivered: true,
    };
    let observed = RestartParentRevisions {
        sandbox: 7,
        workspace: 11,
        worktree: 19,
    };
    assert_eq!(
        restart_ready_parent_guards(parents, observed, 19),
        RestartReadyGuards {
            parent: true,
            checkout: true
        }
    );
    assert_eq!(
        restart_ready_parent_guards(parents, observed, 18),
        RestartReadyGuards {
            parent: false,
            checkout: true
        }
    );
    for changed in [
        RestartParents {
            sandbox_revision: 11,
            ..parents
        },
        RestartParents {
            workspace_revision: 7,
            ..parents
        },
        RestartParents {
            worktree_revision: 20,
            ..parents
        },
        RestartParents {
            sandbox_status: "reviving",
            ..parents
        },
        RestartParents {
            has_operation: true,
            ..parents
        },
        RestartParents {
            has_checkpoint: true,
            ..parents
        },
        RestartParents {
            credential_delivered: false,
            ..parents
        },
    ] {
        assert_eq!(
            restart_ready_parent_guards(changed, observed, 19),
            RestartReadyGuards {
                parent: false,
                checkout: true
            }
        );
    }
    for changed in [
        RestartParents {
            workspace_status: "removing",
            ..parents
        },
        RestartParents {
            worktree_status: "removed",
            ..parents
        },
    ] {
        assert_eq!(
            restart_ready_parent_guards(changed, observed, 19),
            RestartReadyGuards {
                parent: true,
                checkout: false
            }
        );
    }
}

#[test]
fn retained_runtime_requires_a_versioned_binding_and_the_original_home() {
    let retained = RetainedRuntime {
        sandbox: "sandbox-a",
        generation: 11,
        boot: "boot-a",
    };
    for (sandbox, generation, boot, expected) in [
        ("sandbox-a", Some(11), Some("boot-a"), true),
        ("sandbox-b", Some(11), Some("boot-a"), false),
        ("sandbox-a", None, Some("boot-a"), false),
        ("sandbox-a", Some(12), Some("boot-a"), false),
        ("sandbox-a", Some(11), None, false),
        ("sandbox-a", Some(11), Some("boot-b"), false),
    ] {
        assert_eq!(
            retained_runtime_binding_matches(retained, sandbox, generation, boot),
            expected
        );
    }
    let absent_generation = RetainedRuntime {
        generation: 0,
        ..retained
    };
    assert!(!retained_runtime_binding_matches(
        absent_generation,
        "sandbox-a",
        Some(0),
        Some("boot-a")
    ));
    let absent_boot = RetainedRuntime {
        boot: "",
        ..retained
    };
    assert!(!retained_runtime_binding_matches(
        absent_boot,
        "sandbox-a",
        Some(11),
        Some("")
    ));
    assert!(retained_runtime_home_matches("home-a", Some("home-a")));
    assert!(!retained_runtime_home_matches("home-a", Some("home-b")));
    assert!(!retained_runtime_home_matches("home-a", None));
    assert!(retained_runtime_home_matches("", Some("")));
}

#[test]
fn a_retained_runtime_needs_its_binding_and_then_its_home() {
    let retained = RetainedRuntime {
        sandbox: "sandbox-a",
        generation: 11,
        boot: "boot-a",
    };
    let matches = |generation, home| {
        retained_runtime_matches(retained, "sandbox-a", generation, Some("boot-a"), || home)
    };
    assert!(matches(Some(11), true));
    assert!(!matches(Some(11), false));
    assert!(!matches(Some(12), true));
    assert!(!retained_runtime_matches(
        retained,
        "sandbox-b",
        Some(11),
        Some("boot-a"),
        || panic!("the Home is read only after the binding"),
    ));
}
