use cma_sandbox_ops::worker::prepared_create_rules::*;

#[test]
fn prepared_adoption_rule() {
    let facts = || PreparedAdoption {
        prepared_claim_execution: true,
        provisioning: true,
        claimed: true,
        sandbox: "s",
        target: "s",
        reservation: "s",
        home_matches: true,
        installed: Some("digest"),
        admitted_installation: Some("digest"),
        credential_generation: Some(1),
    };
    assert!(prepared_adoption(facts()));
    assert!(!prepared_adoption(PreparedAdoption {
        reservation: "other",
        ..facts()
    }));
    assert!(!prepared_adoption(PreparedAdoption {
        installed: None,
        admitted_installation: None,
        ..facts()
    }));
    assert!(!prepared_adoption(PreparedAdoption {
        credential_generation: Some(2),
        ..facts()
    }));
    assert!(!prepared_adoption(PreparedAdoption {
        home_matches: false,
        ..facts()
    }));
}

#[test]
fn prepared_create_receipt_rule() {
    let facts = || PreparedReceipt {
        fence: 2,
        expected_fence: 2,
        operation: "op",
        expected_operation: "op",
        agent_matches: true,
        commit: "commit",
        expected_commit: "commit",
        worktree: "wt",
        expected_worktree: "wt",
        branch: "branch",
        expected_branch: "branch",
        home: "home",
        expected_home: "home",
        conversation_matches: true,
        output_present: true,
    };
    assert!(prepared_create_receipt(facts()));
    assert!(!prepared_create_receipt(PreparedReceipt {
        branch: "other",
        ..facts()
    }));
    assert!(!prepared_create_receipt(PreparedReceipt {
        home: "other",
        ..facts()
    }));
    assert!(!prepared_create_receipt(PreparedReceipt {
        fence: 1,
        ..facts()
    }));
    assert!(!prepared_create_receipt(PreparedReceipt {
        conversation_matches: false,
        ..facts()
    }));
    assert!(!prepared_create_receipt(PreparedReceipt {
        output_present: false,
        ..facts()
    }));
}

#[test]
fn prepared_runtime_rule() {
    let facts = || PreparedRuntime {
        workspace_ready: true,
        generation: Some(7),
        retained_generation: Some(7),
        admitted_generation: 7,
        runtime_matches: true,
        version_matches: true,
        boot_matches: true,
    };
    assert!(prepared_runtime(facts()));
    assert!(!prepared_runtime(PreparedRuntime {
        boot_matches: false,
        ..facts()
    }));
    assert!(!prepared_runtime(PreparedRuntime {
        generation: None,
        ..facts()
    }));
    assert!(!prepared_runtime(PreparedRuntime {
        retained_generation: Some(8),
        ..facts()
    }));
    assert!(!prepared_runtime(PreparedRuntime {
        version_matches: false,
        ..facts()
    }));
}

#[test]
fn prepared_workspace_receipt_rule() {
    let facts = || PreparedWorkspaceReceipt {
        fence_matches: true,
        operation_matches: true,
        workspace_matches: true,
        name_matches: true,
        path: "/home/cma/workspace",
        commit: "commit",
        retained_commit: Some("commit"),
        valid_commit: true,
        source_present: false,
        setup_present: false,
    };
    assert!(prepared_workspace_receipt(facts()));
    assert!(prepared_workspace_receipt(PreparedWorkspaceReceipt {
        retained_commit: None,
        ..facts()
    }));
    assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
        retained_commit: Some("other"),
        ..facts()
    }));
    assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
        source_present: true,
        ..facts()
    }));
    assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
        setup_present: true,
        ..facts()
    }));
    assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
        valid_commit: false,
        ..facts()
    }));
}

#[test]
fn prepared_session_authority_rule() {
    assert!(prepared_session_authority("op", 1, 1));
    assert!(prepared_session_authority("op", 1, 2));
    assert!(!prepared_session_authority("op", 2, 1));
    assert!(!prepared_session_authority("op", 0, 1));
    assert!(!prepared_session_authority("", 1, 1));
}

#[test]
fn prepared_completion_rule() {
    use PreparedCompletion::*;
    assert_eq!(
        prepared_completion(Ok(true)),
        CompletionSchedule {
            action: Publish,
            delay_seconds: 5
        }
    );
    assert_eq!(
        prepared_completion(Ok(false)),
        CompletionSchedule {
            action: Publish,
            delay_seconds: 0
        }
    );
    assert_eq!(
        prepared_completion(Err((true, true))),
        CompletionSchedule {
            action: KeepOriginal,
            delay_seconds: 5
        }
    );
    for outcome in [(true, false), (false, true), (false, false)] {
        assert_eq!(
            prepared_completion(Err(outcome)),
            CompletionSchedule {
                action: Retire,
                delay_seconds: 30
            }
        );
    }
}

#[test]
fn prepared_probe_retry_rule() {
    assert!(prepared_probe_retry(true, false, true));
    assert!(prepared_probe_retry(false, true, false));
    assert!(!prepared_probe_retry(false, false, true));
    assert!(!prepared_probe_retry(true, false, false));
}
