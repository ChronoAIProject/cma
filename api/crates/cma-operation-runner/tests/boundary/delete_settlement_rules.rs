use cma_operation_runner::fenced_timeout::{
    delete_agent_rules::DeleteClaimStore, delete_settlement_rules::*,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, LeaseObservation, MajorOpKind, OpExecPhase},
    status::{AgentStatus, WorktreeStatus},
};

#[test]
fn claim_keeps_the_original_deadline_and_effect_fence() {
    let lease = ActiveOpLease::successor(
        None,
        "delete".into(),
        MajorOpKind::DeleteAgent,
        "owner".into(),
        100,
    )
    .unwrap();
    let seen = lease.observe();
    let expiry = seen.until_ms;
    let deadline = seen.deadline_ms;
    let original_fence = seen.origin;

    let claim =
        |store, member: &str, now| delete_lease_write(store, &lease, member.into(), now, 5_000);
    assert!(matches!(
        claim(DeleteClaimStore::Memory, "owner", expiry - 1),
        DeleteLeaseWrite::Hold
    ));
    assert!(matches!(
        claim(DeleteClaimStore::Mongo, "other", expiry - 1),
        DeleteLeaseWrite::Hold
    ));
    let DeleteLeaseWrite::Replace(renewed) = claim(DeleteClaimStore::Mongo, "owner", expiry - 1)
    else {
        panic!("a live Mongo owner renews");
    };
    assert_eq!(renewed.op_fence, lease.op_fence);
    assert_eq!(renewed.owner_member, "owner");
    for (store, member) in [
        (DeleteClaimStore::Mongo, "other"),
        (DeleteClaimStore::Memory, "owner"),
    ] {
        let DeleteLeaseWrite::Replace(replaced) = claim(store, member, expiry) else {
            panic!("custody expires at equality");
        };
        assert_eq!(replaced.owner_member, member);
        assert_eq!(replaced.op_fence, lease.op_fence + 1);
        assert_eq!(replaced.originating_fence(), original_fence);
        assert_eq!(replaced.deadline_at_ms, deadline);
        assert_eq!(replaced.op_id, lease.op_id);
    }
}

#[test]
fn memory_delete_claims_at_both_ready_and_lease_equality() {
    let held = LeaseObservation {
        id: "delete",
        kind: MajorOpKind::DeleteAgent,
        fence: 6,
        owner: "worker",
        until_ms: 5_000,
        deadline_ms: 45_000,
        phase: OpExecPhase::Executing,
        origin: 3,
    };
    let due = delete_memory_due(AgentStatus::Deleting, 6, "a", &held, "a", 5_000);
    let held_live = delete_memory_due(AgentStatus::Deleting, 6, "a", &held, "a", 4_999);
    let future_ready = delete_memory_due(AgentStatus::Deleting, 6, "b", &held, "a", 5_000);
    let newer_fence = delete_memory_due(AgentStatus::Deleting, 7, "a", &held, "a", 5_000);
    let wrong_status = delete_memory_due(AgentStatus::Deleted, 6, "a", &held, "a", 5_000);
    let fresh = LeaseObservation {
        owner: "unclaimed",
        origin: 6,
        ..held
    };
    let acquired = delete_memory_due(AgentStatus::Deleting, 6, "a", &fresh, "a", 1);
    let displaced = LeaseObservation { origin: 3, ..fresh };
    let wrong_origin = delete_memory_due(AgentStatus::Deleting, 6, "a", &displaced, "a", 5_000);
    let rollback = LeaseObservation {
        phase: OpExecPhase::FencingRollback,
        ..fresh
    };
    let wrong_phase = delete_memory_due(AgentStatus::Deleting, 6, "a", &rollback, "a", 5_000);
    assert!(
        due && !held_live
            && !future_ready
            && !newer_fence
            && !wrong_status
            && acquired
            && !wrong_origin
            && !wrong_phase
    );
}

#[test]
fn memory_delete_refuses_sequence_before_custody_and_lease_equality() {
    let mut lease = ActiveOpLease::successor(
        None,
        "delete".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        0,
    )
    .unwrap();
    lease.op_fence = 6;
    let lineage = DeleteMemoryLineage {
        agent: Some("agent"),
        worktree: "tree",
        workspace: "ws",
        sandbox: "sandbox",
        owner: "owner",
    };
    let custody = DeleteMemoryCustody {
        recorded_seq: 7,
        actual_seq: 7,
        appended: Some(4),
        updated: Some(4),
        status: AgentStatus::Deleting,
        revision: 4,
        expected_revision: 4,
        fence: 6,
        recorded_fence: 6,
        holder: "worker",
        expected: lineage,
        worktree: lineage,
        worktree_revision: 3,
        lease: Some(&lease),
    };
    assert_eq!(delete_memory_custody(custody), Ok(&lease));
    assert_eq!(
        delete_memory_custody(DeleteMemoryCustody {
            actual_seq: 8,
            appended: None,
            ..custody
        }),
        Err(DeleteMemoryRefusal::Sequence),
    );
    for refused in [
        DeleteMemoryCustody {
            appended: None,
            ..custody
        },
        DeleteMemoryCustody {
            appended: Some(5),
            ..custody
        },
        DeleteMemoryCustody {
            appended: Some(u64::MAX),
            ..custody
        },
        DeleteMemoryCustody {
            updated: Some(5),
            ..custody
        },
        DeleteMemoryCustody {
            status: AgentStatus::Deleted,
            ..custody
        },
        DeleteMemoryCustody {
            revision: 3,
            ..custody
        },
        DeleteMemoryCustody {
            fence: 0,
            recorded_fence: 0,
            ..custody
        },
        DeleteMemoryCustody {
            recorded_fence: 5,
            ..custody
        },
        DeleteMemoryCustody {
            holder: "foreign",
            ..custody
        },
        DeleteMemoryCustody {
            worktree_revision: 0,
            ..custody
        },
        DeleteMemoryCustody {
            worktree: DeleteMemoryLineage {
                agent: None,
                ..lineage
            },
            ..custody
        },
        DeleteMemoryCustody {
            worktree: DeleteMemoryLineage {
                worktree: "foreign",
                ..lineage
            },
            ..custody
        },
        DeleteMemoryCustody {
            worktree: DeleteMemoryLineage {
                workspace: "foreign",
                ..lineage
            },
            ..custody
        },
        DeleteMemoryCustody {
            worktree: DeleteMemoryLineage {
                sandbox: "foreign",
                ..lineage
            },
            ..custody
        },
        DeleteMemoryCustody {
            worktree: DeleteMemoryLineage {
                owner: "foreign",
                ..lineage
            },
            ..custody
        },
        DeleteMemoryCustody {
            lease: None,
            ..custody
        },
    ] {
        assert_eq!(
            delete_memory_custody(refused),
            Err(DeleteMemoryRefusal::Conflict)
        );
    }
}

#[test]
fn memory_purge_receipt_requires_the_exact_slot_key_and_fence() {
    for (authority_fence, slot, operation, active_turn, expected) in [
        (6, "agt", "original", None, true),
        (5, "agt", "original", None, false),
        (6, "other", "original", None, false),
        (6, "agt", "successor", None, false),
        (6, "agt", "original", Some(1), false),
    ] {
        assert_eq!(
            delete_memory_receipt(
                DeleteMemoryReceipt {
                    authority_fence,
                    slot,
                    operation,
                    active_turn
                },
                6,
                "agt",
                "original"
            ),
            expected,
        );
    }
}

#[test]
fn memory_delete_log_successor_refuses_overflow() {
    assert_eq!(delete_memory_sequence(7), Some(8));
    assert_eq!(delete_memory_sequence(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(delete_memory_sequence(u64::MAX), None);
}

#[test]
fn memory_delete_publication_requires_whole_record_equality_and_valid_conversation() {
    let expected = (3u64, 4u64, 5u64, Some(6u64));
    let compare = |proposed| {
        delete_memory_projection(&proposed, &expected, PartialEq::eq, |target| target.0 == 3)
    };
    assert!(compare(expected));
    for mismatch in [
        (1, 4, 5, Some(6)),
        (3, 1, 5, Some(6)),
        (3, 4, 1, Some(6)),
        (3, 4, 5, None),
        (3, 4, 5, Some(1)),
    ] {
        assert!(!compare(mismatch));
    }
    assert!(!delete_memory_projection(
        &expected,
        &expected,
        PartialEq::eq,
        |target| target.0 == 2
    ));
}

#[test]
fn memory_delete_witness_requires_exact_claim_log_and_removed_worktree() {
    let lease = ActiveOpLease::successor(
        None,
        "delete".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        100,
    )
    .unwrap();
    let later_lease = lease.renew(101).unwrap();
    let parents = DeleteWitnessParents {
        workspace: "workspace",
        sandbox: "sandbox",
        owner: "owner",
    };
    let previous = DeleteWitnessAgent {
        status: AgentStatus::Deleting,
        revision: 7,
        worktree: "tree",
        parents,
        lease: Some(&lease),
    };
    let terminal = DeleteWitnessAgent {
        status: AgentStatus::Deleted,
        revision: 8,
        worktree: "tree",
        parents,
        lease: None,
    };
    assert!(delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous,
        terminal,
        claim: &lease,
        terminal_fence: lease.op_fence,
    }));
    assert!(!delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous,
        terminal,
        claim: &later_lease,
        terminal_fence: lease.op_fence,
    }));
    for rejected in [
        DeleteWitnessAgent {
            status: AgentStatus::Deleting,
            ..terminal
        },
        DeleteWitnessAgent {
            revision: 7,
            ..terminal
        },
        DeleteWitnessAgent {
            worktree: "other",
            ..terminal
        },
        DeleteWitnessAgent {
            lease: Some(&lease),
            ..terminal
        },
        DeleteWitnessAgent {
            parents: DeleteWitnessParents {
                owner: "other",
                ..parents
            },
            ..terminal
        },
    ] {
        assert!(!delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
            previous,
            terminal: rejected,
            claim: &lease,
            terminal_fence: lease.op_fence,
        }));
    }
    let log = DeleteWitnessLog {
        agent: "agent",
        sequence: 5,
        appended_at: "published",
        deleted: true,
    };
    assert!(delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed: Some(log),
        agent: "agent",
        sequence: 5,
        deleted_at: Some("published"),
    }));
    for rejected in [
        None,
        Some(DeleteWitnessLog {
            agent: "other",
            ..log
        }),
        Some(DeleteWitnessLog {
            appended_at: "other",
            ..log
        }),
        Some(DeleteWitnessLog { sequence: 6, ..log }),
        Some(DeleteWitnessLog {
            deleted: false,
            ..log
        }),
    ] {
        assert!(!delete_memory_witness_evidence(DeleteWitnessCheck::Log {
            observed: rejected,
            agent: "agent",
            sequence: 5,
            deleted_at: Some("published"),
        }));
    }
    assert!(delete_memory_witness_evidence(
        DeleteWitnessCheck::Worktree {
            status: WorktreeStatus::Removed,
            agent: Some("agent"),
            expected_agent: "agent",
            parents,
            expected_parents: parents,
        }
    ));
    assert!(!delete_memory_witness_evidence(
        DeleteWitnessCheck::Worktree {
            status: WorktreeStatus::Removed,
            agent: Some("other"),
            expected_agent: "agent",
            parents,
            expected_parents: parents,
        }
    ));
    assert!(!delete_memory_witness_evidence(
        DeleteWitnessCheck::Worktree {
            status: WorktreeStatus::Ready,
            agent: Some("agent"),
            expected_agent: "agent",
            parents,
            expected_parents: parents,
        }
    ));
}

#[test]
fn memory_records_only_the_deleting_to_deleted_witness() {
    assert!(delete_memory_witness(
        AgentStatus::Deleting,
        AgentStatus::Deleted
    ));
    assert!(!delete_memory_witness(
        AgentStatus::Deleted,
        AgentStatus::Deleted
    ));
    assert!(!delete_memory_witness(
        AgentStatus::Deleting,
        AgentStatus::Deleting
    ));
}
