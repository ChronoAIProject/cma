use cma_ops::ledger_collection_snapshot_rules::*;

#[test]
fn ledger_requires_admission_and_acknowledged_abort() {
    assert_eq!(ledger_collection_read_plan(true), Some(5));
    assert_eq!(ledger_collection_read_plan(false), None);
    let existing = vec!["original"];
    assert_eq!(
        ledger_collection_release(true, Ok(existing.clone()), "unavailable"),
        Ok(existing.clone())
    );
    assert_eq!(
        ledger_collection_release(false, Ok(existing), "unavailable"),
        Err("unavailable")
    );
    assert_eq!(
        ledger_collection_release::<(), _>(true, Err("read refused"), "unavailable"),
        Err("read refused")
    );
    assert_eq!(
        ledger_collection_release::<(), _>(false, Err("read refused"), "unavailable"),
        Err("unavailable")
    );
}

#[test]
fn ledger_runtime_identity_requires_every_binding_field() {
    let requested = || LedgerRuntimeRequest {
        sandbox: "sandbox",
        revision: 7,
        boot: "boot",
        generation: 3,
    };
    for (sandbox, revision, boot, generation, expected) in [
        ("sandbox", 7, Some("boot"), Some(3), true),
        ("foreign", 7, Some("boot"), Some(3), false),
        ("sandbox", 8, Some("boot"), Some(3), false),
        ("sandbox", 7, Some("old-boot"), Some(3), false),
        ("sandbox", 7, None, Some(3), false),
        ("sandbox", 7, Some("boot"), Some(4), false),
        ("sandbox", 7, Some("boot"), None, false),
        ("sandbox", 7, None, None, false),
    ] {
        let runtime = LedgerRuntimeObservation {
            sandbox,
            revision,
            boot,
            generation,
        };
        assert_eq!(ledger_collection_runtime(runtime, requested()), expected);
    }
    assert!(ledger_collection_home(Some("home"), "home"));
    assert!(!ledger_collection_home(Some("foreign"), "home"));
    assert!(!ledger_collection_home(None, "home"));
    assert!(!ledger_collection_home(Some(""), "home"));
}

#[test]
fn ledger_group_roots_and_parents_are_exact() {
    let agent = ledger_group_first_read(
        LedgerGroupObservation::Agent("agent-original"),
        "sandbox-original",
    );
    assert!(matches!(
        agent,
        LedgerGroupRead::Agent {
            id: "agent-original",
            agent_collection: "agents",
            worktree_collection: "worktrees",
            workspace_collection: "workspaces"
        }
    ));
    let named = ledger_group_first_read(
        LedgerGroupObservation::Named {
            workspace: "workspace-original",
            worktree: "worktree-original",
        },
        "sandbox-original",
    );
    assert!(matches!(
        named,
        LedgerGroupRead::Named {
            sandbox: "sandbox-original",
            workspace: "workspace-original",
            worktree: "worktree-original"
        }
    ));
    for (workspace, worktree, agrees) in [
        (true, true, true),
        (true, false, false),
        (false, true, false),
        (false, false, false),
    ] {
        assert_eq!(ledger_collection_parents(workspace, worktree), agrees);
    }
}

#[test]
fn ledger_dependency_refuses_only_a_conflicting_observation() {
    assert_eq!(
        ledger_collection_dependency(None, String::from("original")),
        Some("original".to_owned())
    );
    assert_eq!(
        ledger_collection_dependency(Some(true), String::from("same")),
        Some("same".to_owned())
    );
    assert_eq!(
        ledger_collection_dependency(Some(false), String::from("different")),
        None
    );
}
