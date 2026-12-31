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
    let commit = &[b'A'; 40];
    let identity = PreparedWorkspaceIdentity {
        fence: 7,
        operation: "op",
        workspace: "w",
        name: "workspace",
    };
    let facts = || PreparedWorkspaceReceipt {
        expected: identity,
        observed: identity,
        path: "/home/cma/workspace",
        commit,
        retained_commit: Some(commit),
        source_commit: None,
        setup_count: 0,
    };
    assert!(prepared_workspace_receipt(facts()));
    for observed in [
        PreparedWorkspaceIdentity {
            fence: 8,
            ..identity
        },
        PreparedWorkspaceIdentity {
            operation: "other",
            ..identity
        },
        PreparedWorkspaceIdentity {
            workspace: "other",
            ..identity
        },
        PreparedWorkspaceIdentity {
            name: "other",
            ..identity
        },
    ] {
        assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
            observed,
            ..facts()
        }));
    }
    assert!(prepared_workspace_receipt(PreparedWorkspaceReceipt {
        retained_commit: None,
        ..facts()
    }));
    assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
        retained_commit: Some(&[b'a'; 40]),
        ..facts()
    }));
    assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
        source_commit: Some("unexpected"),
        ..facts()
    }));
    assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
        setup_count: 1,
        ..facts()
    }));
    assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
        commit: b"not-a-commit",
        retained_commit: Some(b"not-a-commit"),
        ..facts()
    }));
    assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
        commit: &[b'a'; 39],
        retained_commit: None,
        ..facts()
    }));
    assert!(!prepared_workspace_receipt(PreparedWorkspaceReceipt {
        commit: &[b'g'; 40],
        retained_commit: None,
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

#[test]
fn create_failure_rule() {
    use CreateFailure::*;
    assert_eq!(create_failure(true, true, true), CustodyLost);
    assert_eq!(create_failure(false, true, true), Fatal);
    assert_eq!(create_failure(false, false, false), Fatal);
    assert_eq!(create_failure(false, false, true), Retry);
}

#[test]
fn create_retry_millis_rule() {
    for (attempt, delay) in [
        (0, 250),
        (1, 500),
        (2, 1_000),
        (3, 2_000),
        (u32::MAX, 2_000),
    ] {
        assert_eq!(create_retry_millis(attempt), delay);
    }
}

#[test]
fn prepared_native_observation_rule() {
    assert!(prepared_observation(true, "s", "s", 1, true));
    assert!(!prepared_observation(true, "s", "s", 2, true));
    assert!(!prepared_observation(true, "s", "other", 1, true));
    assert!(!prepared_observation(true, "s", "s", 1, false));
    assert!(!prepared_observation(false, "s", "s", 1, true));
}

#[test]
fn prepared_process_ready_rule() {
    assert!(prepared_process_ready(true, false, false, true, true, 1, 1));
    assert!(prepared_process_ready(
        true, false, false, false, false, 0, 0
    ));
    assert!(!prepared_process_ready(
        false, false, false, true, true, 1, 1
    ));
    assert!(!prepared_process_ready(true, true, false, true, true, 1, 1));
    assert!(!prepared_process_ready(true, false, true, true, true, 1, 1));
    assert!(!prepared_process_ready(
        true, false, false, true, false, 1, 1
    ));
    assert!(!prepared_process_ready(
        true, false, false, true, true, 1, 2
    ));
}

#[test]
fn prepared_environment_rule() {
    let marker = Some(("CMA_MACHINE_INCLUDED", "1"));
    assert!(prepared_environment(0, None, false));
    assert!(prepared_environment(1, marker, true));
    assert!(!prepared_environment(1, marker, false));
    assert!(!prepared_environment(2, marker, true));
    assert!(!prepared_environment(
        1,
        Some(("CMA_MACHINE_INCLUDED", "0")),
        true
    ));
    assert!(!prepared_environment(1, Some(("OTHER", "1")), true));
}
