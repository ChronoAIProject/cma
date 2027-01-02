use cma_core_store::operation_rules::delete_settlement_rules::*;
use cma_operation_runner::fenced_timeout::delete_agent_rules::DeleteClaimPath;
use cma_sandbox_domain::{
    profiles::WorkspaceProfileRef,
    status::{AgentStatus, SandboxStatus, WorktreeStatus},
};
use cma_types::WorkspaceProfileId;

#[test]
fn only_exact_owner_and_write_claim() {
    let check = |gate| delete_claim_gate(gate, 1);
    for (limit, buckets, protocol, expected) in [
        (1, 1, 1, true),
        (0, 1, 1, false),
        (1, 0, 1, false),
        (1, 1, 2, false),
    ] {
        assert_eq!(
            check(DeleteClaimGate::Scan {
                limit,
                buckets,
                protocol
            }),
            expected
        );
    }
    assert!(check(DeleteClaimGate::Candidate {
        in_scope: true,
        protocol: 1
    }));
    assert!(!check(DeleteClaimGate::Candidate {
        in_scope: false,
        protocol: 1
    }));
    let exact = DeleteClaimOwner {
        agent: "agent",
        member: "member",
        protocol: 1,
        epoch: 2,
    };
    for (observed, expected) in [
        (Some(exact), true),
        (None, false),
        (
            Some(DeleteClaimOwner {
                agent: "other",
                ..exact
            }),
            false,
        ),
        (
            Some(DeleteClaimOwner {
                member: "other",
                ..exact
            }),
            false,
        ),
        (
            Some(DeleteClaimOwner {
                protocol: 2,
                ..exact
            }),
            false,
        ),
        (Some(DeleteClaimOwner { epoch: 0, ..exact }), false),
    ] {
        assert_eq!(
            check(DeleteClaimGate::Owner {
                observed,
                agent: "agent",
                member: "member",
                protocol: 1
            }),
            expected
        );
    }
    assert!(!check(DeleteClaimGate::Written(0)));
    assert!(check(DeleteClaimGate::Written(1)));
    assert!(!check(DeleteClaimGate::Written(2)));
}

#[test]
fn claim_park_does_not_reuse_a_previous_proof() {
    assert!(matches!(
        delete_claim_park::<u64>(DeleteClaimPark::Hold, 4, 4),
        DeleteClaimParkWrite::Hold
    ));
    assert!(matches!(
        delete_claim_park::<u64>(DeleteClaimPark::Proceed, 4, 4),
        DeleteClaimParkWrite::KeepProof
    ));
    assert!(matches!(
        delete_claim_park::<u64>(DeleteClaimPark::Proceed, 4, 5),
        DeleteClaimParkWrite::ClearProof
    ));
    assert!(matches!(
        delete_claim_park(DeleteClaimPark::Retry(31u64), 4, 5),
        DeleteClaimParkWrite::WriteRetry(31)
    ));
}

#[test]
fn undispatched_delete_requires_the_exact_empty_profile_reservation() {
    let profiles = [WorkspaceProfileRef {
        id: WorkspaceProfileId("profile".into()),
        revision: 3,
    }];
    let snapshot = DeleteUndispatched {
        agent_origin: Some("start"),
        sandbox_origin: Some("start"),
        sandbox_status: SandboxStatus::Active,
        workspace_slot: Some(0),
        workspace_profile: "profile",
        workspace_profile_revision: 3,
        parent_profiles: &profiles,
        worktree_status: WorktreeStatus::Creating,
        no_runtime_effects: true,
        markers: &[false],
        arrays: &[Some(0), Some(0)],
    };
    assert!(delete_undispatched(snapshot));
    assert!(delete_undispatched(DeleteUndispatched {
        worktree_status: WorktreeStatus::Failed,
        sandbox_status: SandboxStatus::Provisioning,
        ..snapshot
    }));
    for refused in [
        DeleteUndispatched {
            agent_origin: None,
            ..snapshot
        },
        DeleteUndispatched {
            sandbox_origin: Some("other"),
            ..snapshot
        },
        DeleteUndispatched {
            sandbox_status: SandboxStatus::Paused,
            ..snapshot
        },
        DeleteUndispatched {
            workspace_slot: None,
            ..snapshot
        },
        DeleteUndispatched {
            workspace_slot: Some(1),
            ..snapshot
        },
        DeleteUndispatched {
            workspace_profile: "other",
            ..snapshot
        },
        DeleteUndispatched {
            workspace_profile_revision: 2,
            ..snapshot
        },
        DeleteUndispatched {
            worktree_status: WorktreeStatus::Ready,
            ..snapshot
        },
        DeleteUndispatched {
            no_runtime_effects: false,
            ..snapshot
        },
        DeleteUndispatched {
            markers: &[true],
            ..snapshot
        },
        DeleteUndispatched {
            arrays: &[Some(0), None],
            ..snapshot
        },
        DeleteUndispatched {
            arrays: &[Some(0), Some(1)],
            ..snapshot
        },
    ] {
        assert!(!delete_undispatched(refused));
    }
}

#[test]
fn paused_finality_precedes_the_empty_journal() {
    let choose = |state, runtime, unstarted| {
        delete_local_finality(state, SandboxStatus::Paused, runtime, unstarted)
    };
    let paused = choose(AgentStatus::Deleting, false, true).unwrap();
    let undispatched = choose(AgentStatus::Deleting, true, true).unwrap();
    assert_eq!(
        (paused.path, paused.receipt_kind),
        (DeleteClaimPath::Offline, "offline")
    );
    assert_eq!(
        (undispatched.path, undispatched.receipt_kind),
        (DeleteClaimPath::Undispatched, "undispatched")
    );
    assert!(choose(AgentStatus::Deleting, true, false).is_none());
    assert!(choose(AgentStatus::Stopping, false, true).is_none());
}

#[test]
fn local_delete_commits_only_applied_history() {
    assert!(matches!(
        delete_local_publication::<u64, &str>(Ok((DeleteLocalWrite::Applied, Some(5)))),
        DeleteLocalPublication::Commit(5)
    ));
    for write in [
        (DeleteLocalWrite::Applied, None),
        (DeleteLocalWrite::Superseded, Some(5)),
        (DeleteLocalWrite::StaleFence, Some(5)),
    ] {
        assert!(matches!(
            delete_local_publication::<u64, &str>(Ok(write)),
            DeleteLocalPublication::Abort
        ));
    }
    assert!(matches!(
        delete_local_publication::<u64, &str>(Err("write error")),
        DeleteLocalPublication::AbortError("write error")
    ));
}

#[test]
fn claim_retry_distinguishes_open_begin_abort_and_completion() {
    let select = delete_claim_attempt::<u64, &str>;
    for step in [
        DeleteClaimAttempt::Open(Ok(3)),
        DeleteClaimAttempt::Begin(Ok(3)),
        DeleteClaimAttempt::Stage(Ok(Some(3))),
        DeleteClaimAttempt::Finish(Some(3)),
    ] {
        assert!(matches!(select(step), DeleteClaimRetry::Use(3)));
    }
    for step in [
        DeleteClaimAttempt::Open(Err(DeleteClaimError::Transient)),
        DeleteClaimAttempt::Begin(Err(DeleteClaimError::Transient)),
        DeleteClaimAttempt::Finish(None),
    ] {
        assert!(matches!(select(step), DeleteClaimRetry::Retry));
    }
    for step in [
        DeleteClaimAttempt::Open(Err(DeleteClaimError::Terminal("open"))),
        DeleteClaimAttempt::Begin(Err(DeleteClaimError::Terminal("open"))),
    ] {
        assert!(matches!(select(step), DeleteClaimRetry::Fail("open")));
    }
    assert!(matches!(
        select(DeleteClaimAttempt::Stage(Ok(None))),
        DeleteClaimRetry::AbortEmpty
    ));
    assert!(matches!(
        select(DeleteClaimAttempt::Stage(Err(DeleteClaimError::Transient))),
        DeleteClaimRetry::AbortRetry
    ));
    assert!(matches!(
        select(DeleteClaimAttempt::Stage(Err(DeleteClaimError::Terminal(
            "stage"
        )))),
        DeleteClaimRetry::AbortError("stage")
    ));
}

#[test]
fn unknown_delete_needs_exact_history_and_time() {
    let commit = delete_claim_commit::<u64, u64, &str>;
    assert!(matches!(
        commit(DeleteClaimCommit::Committed {
            settled_locally: true
        }),
        DeleteClaimCommitAction::NoClaim
    ));
    assert!(matches!(
        commit(DeleteClaimCommit::Committed {
            settled_locally: false
        }),
        DeleteClaimCommitAction::ReturnClaim
    ));
    assert!(matches!(
        commit(DeleteClaimCommit::Retry),
        DeleteClaimCommitAction::NoClaim
    ));
    assert!(matches!(
        commit(DeleteClaimCommit::Unknown {
            local: Some(1),
            time: Some(2),
            error: "unknown"
        }),
        DeleteClaimCommitAction::Readback {
            local: 1,
            time: 2,
            error: "unknown"
        },
    ));
    for (local, time) in [(Some(1), None), (None, Some(2)), (None, None)] {
        assert!(matches!(
            commit(DeleteClaimCommit::Unknown {
                local,
                time,
                error: "unknown"
            }),
            DeleteClaimCommitAction::Unavailable("unknown")
        ));
    }
    assert!(matches!(
        commit(DeleteClaimCommit::Readback {
            exact: false,
            error: "unknown"
        }),
        DeleteClaimCommitAction::Unavailable("unknown")
    ));
    assert!(matches!(
        commit(DeleteClaimCommit::Readback {
            exact: true,
            error: "unknown"
        }),
        DeleteClaimCommitAction::NoClaim
    ));
    assert!(matches!(
        commit(DeleteClaimCommit::Failed("failed")),
        DeleteClaimCommitAction::Unavailable("failed")
    ));
}

#[test]
fn paused_delete_uses_exact_ready_then_pinned_open() {
    for fence in [None, Some(-1), Some(0)] {
        assert!(matches!(
            delete_paused_evidence(DeletePausedEvidence::Fence(fence)),
            DeletePausedAction::Conflict
        ));
    }
    assert!(matches!(
        delete_paused_evidence(DeletePausedEvidence::Fence(Some(7))),
        DeletePausedAction::ReadMaterialization(7)
    ));
    let target = DeletePausedTarget {
        agent: "ours",
        workspace: "workspace",
        worktree: "tree",
        worktree_path: "/ours",
    };
    let ready = DeletePausedReady {
        agent: Some("ours"),
        worktree_path: Some("/ours"),
        key: Some("ready-key"),
    };
    let pinned = DeletePausedOpen {
        agent: Some("ours"),
        workspace: Some("workspace"),
        worktree: Some("tree"),
        key: Some("open-key"),
    };
    let select = |ready, pinned| {
        delete_paused_evidence(DeletePausedEvidence::Materialization {
            ready,
            pinned,
            target,
        })
    };
    assert!(matches!(
        select(ready, pinned),
        DeletePausedAction::UseKey("ready-key")
    ));
    for refused_ready in [
        DeletePausedReady {
            agent: Some("other"),
            ..ready
        },
        DeletePausedReady {
            worktree_path: Some("/other"),
            ..ready
        },
        DeletePausedReady { key: None, ..ready },
    ] {
        assert!(matches!(
            select(refused_ready, pinned),
            DeletePausedAction::UseKey("open-key")
        ));
    }
    let no_ready = DeletePausedReady { key: None, ..ready };
    for refused_open in [
        DeletePausedOpen {
            agent: Some("other"),
            ..pinned
        },
        DeletePausedOpen {
            workspace: Some("other"),
            ..pinned
        },
        DeletePausedOpen {
            worktree: Some("other"),
            ..pinned
        },
        DeletePausedOpen {
            key: None,
            ..pinned
        },
    ] {
        assert!(matches!(
            select(no_ready, refused_open),
            DeletePausedAction::ReadJournal
        ));
    }
    let journal = |no_runtime_effects, markers, arrays, workspace_control| {
        delete_paused_evidence(DeletePausedEvidence::Journal {
            no_runtime_effects,
            markers,
            arrays,
            workspace_control,
        })
    };
    assert!(matches!(
        journal(true, &[false], &[Some(0), Some(0)], false),
        DeletePausedAction::WithoutKey
    ));
    for (no_runtime_effects, markers, arrays) in [
        (false, &[false][..], &[Some(0), Some(0)][..]),
        (true, &[true][..], &[Some(0), Some(0)][..]),
        (true, &[false][..], &[Some(0), None][..]),
        (true, &[false][..], &[Some(0), Some(1)][..]),
    ] {
        assert!(matches!(
            journal(no_runtime_effects, markers, arrays, false),
            DeletePausedAction::Conflict
        ));
        assert!(matches!(
            journal(no_runtime_effects, markers, arrays, true),
            DeletePausedAction::CheckManualException
        ));
    }
    assert!(matches!(
        delete_paused_evidence(DeletePausedEvidence::ManualException(true)),
        DeletePausedAction::WithoutKey
    ));
    assert!(matches!(
        delete_paused_evidence(DeletePausedEvidence::ManualException(false)),
        DeletePausedAction::Conflict
    ));
}

#[test]
fn paused_delete_without_a_key_needs_both_observations() {
    let empty = [Some(0), Some(0)];
    assert!(matches!(
        delete_paused_journal(true, &[false], &empty, true),
        DeletePausedAction::WithoutKey
    ));
    for (no_runtime_effects, markers, arrays) in [
        (false, [false], empty),
        (true, [true], empty),
        (true, [false], [Some(0), None]),
        (true, [false], [Some(0), Some(1)]),
    ] {
        let action =
            |control| delete_paused_journal(no_runtime_effects, &markers, &arrays, control);
        assert!(matches!(action(false), DeletePausedAction::Conflict));
        assert!(matches!(
            action(true),
            DeletePausedAction::CheckManualException
        ));
    }
}
