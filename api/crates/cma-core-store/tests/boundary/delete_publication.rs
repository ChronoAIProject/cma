use cma_core_store::delete_publication::terminal::{
    delete_terminal_frame, delete_terminal_guard, DeleteFinalitySource, DeleteTerminalFrame,
    DeleteTerminalTarget, DeleteTerminalWrite,
};
use cma_core_store::delete_publication::terminal_receipt::{
    delete_readback_frame, delete_receipt_marker, delete_receipt_next, delete_receipt_subject,
    DeleteReadback, DeleteReceiptEvidence, DeleteReceiptIdentity, DeleteReceiptMarker,
    DeleteReceiptNext,
};
use cma_core_store::delete_publication::{
    delete_predecessor_matches, delete_purge_matches, PurgeAuthority, PurgeCheckout,
    PurgeProvenance, PurgeReceipt, PurgeRequest,
};
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};

#[test]
fn terminal_frame_binds_the_exact_successor_and_receipt() {
    let at = "2027-01-02T06:00:00Z";
    let key = "numbered-delete";
    let finality = ("purge receipt", 11);
    let frame = DeleteTerminalFrame {
        status: AgentStatus::Deleted,
        revision: 8,
        sequence: 10,
        settled_at: at,
        agent_fence: 11,
        write_fence: 11,
        operation_id: key,
        finality,
    };
    assert_eq!(
        delete_terminal_frame(7, 9, at, 8, 11, key, finality),
        DeleteTerminalWrite::Publish(frame)
    );
    assert!(matches!(
        delete_terminal_frame(7, 9, at, 11, 8, key, finality),
        DeleteTerminalWrite::Publish(DeleteTerminalFrame {
            agent_fence: 11,
            write_fence: 8,
            ..
        }),
    ));
    assert_eq!(
        delete_terminal_frame(u64::MAX, u64::MAX, at, 8, 11, key, finality),
        DeleteTerminalWrite::RevisionExhausted,
    );
    assert_eq!(
        delete_terminal_frame(7, u64::MAX, at, 8, 11, key, finality),
        DeleteTerminalWrite::SequenceExhausted,
    );
}

#[test]
fn terminal_guard_binds_the_row_and_requires_live_custody_only_for_numbered_delete() {
    let target = DeleteTerminalTarget {
        agent: "agent-a",
        owner: "owner-a",
        sandbox: "sandbox-a",
        workspace: "workspace-a",
        worktree: "worktree-a",
        revision: 9,
        sequence: 7,
    };
    let lease = ("delete-a", 46000, 12);
    for (source, requires_live) in [
        (DeleteFinalitySource::Purged, true),
        (DeleteFinalitySource::Undispatched, true),
        (DeleteFinalitySource::Offline, false),
    ] {
        let guard = delete_terminal_guard(source, target, &lease, 12);
        assert_eq!(guard.target, target);
        assert!(std::ptr::eq(guard.lease, &lease));
        assert_eq!(guard.write_fence, 12);
        assert_eq!(guard.status, AgentStatus::Deleting);
        assert_eq!(guard.require_live_custody, requires_live);
    }
}

#[test]
fn delete_receipt_requires_exact_subject_and_valid_time() {
    let subject = DeleteReceiptIdentity {
        agent: "agent-a",
        owner: "owner-a",
        sandbox: "sandbox-a",
        workspace: "workspace-a",
        worktree: "worktree-a",
    };
    let row = DeleteReceiptIdentity {
        agent: Some(subject.agent),
        owner: Some(subject.owner),
        sandbox: Some(subject.sandbox),
        workspace: Some(subject.workspace),
        worktree: Some(subject.worktree),
    };
    assert!(delete_receipt_subject(
        AgentStatus::Deleted,
        Some(0),
        subject,
        row
    ));
    assert!(!delete_receipt_subject(
        AgentStatus::Deleting,
        Some(0),
        subject,
        row
    ));
    assert!(!delete_receipt_subject(
        AgentStatus::Deleted,
        None,
        subject,
        row
    ));
    assert!(!delete_receipt_subject(
        AgentStatus::Deleted,
        Some(0),
        subject,
        DeleteReceiptIdentity {
            workspace: Some("workspace-b"),
            ..row
        },
    ));
}

#[test]
fn delete_readback_binds_the_successor_before_starting_the_snapshot() {
    let subject = DeleteReceiptIdentity {
        agent: "agent-a",
        owner: "owner-a",
        sandbox: "sandbox-a",
        workspace: "workspace-a",
        worktree: "worktree-a",
    };
    let lease = ("delete-a", 46000, 12);
    let receipt = (12, "purge-a", "agent-a");
    let below_limit = delete_readback_frame(i64::MAX as u64 - 1, subject, &lease, receipt);
    let DeleteReadback::Read(frame) = below_limit else {
        panic!("last representable successor must be selected")
    };
    assert_eq!(frame.subject.agent, subject.agent);
    assert_eq!(frame.subject.owner, subject.owner);
    assert_eq!(frame.subject.sandbox, subject.sandbox);
    assert_eq!(frame.subject.workspace, subject.workspace);
    assert_eq!(frame.subject.worktree, subject.worktree);
    assert_eq!(frame.status, AgentStatus::Deleted);
    assert_eq!(frame.revision, i64::MAX);
    assert!(std::ptr::eq(frame.lease, &lease));
    assert_eq!(frame.finality, receipt);
    assert!(matches!(
        delete_readback_frame(i64::MAX as u64, subject, &lease, receipt),
        DeleteReadback::RevisionOutsideBson,
    ));
    assert!(matches!(
        delete_readback_frame(u64::MAX, subject, &lease, receipt),
        DeleteReadback::RevisionExhausted,
    ));
}

#[test]
fn delete_receipt_marker_rejects_the_origin_fence_and_stale_revision() {
    let lease = LeaseObservation {
        id: "delete-a",
        kind: MajorOpKind::DeleteAgent,
        fence: 12,
        origin: 10,
        owner: "member-a",
        until_ms: 46000,
        deadline_ms: 45000,
        phase: OpExecPhase::Executing,
    };
    let marker = DeleteReceiptMarker {
        row_revision: Some(8),
        operation: Some("delete-a"),
        write_fence: Some(12),
        settled_revision: Some(8),
    };
    assert!(delete_receipt_marker(&lease, 8, marker));
    assert!(!delete_receipt_marker(
        &lease,
        8,
        DeleteReceiptMarker {
            write_fence: Some(10),
            ..marker
        }
    ));
    assert!(!delete_receipt_marker(
        &lease,
        8,
        DeleteReceiptMarker {
            settled_revision: Some(7),
            ..marker
        }
    ));
    assert!(!delete_receipt_marker(&lease, i64::MAX as u64 + 1, marker));
    assert!(!delete_receipt_marker(
        &LeaseObservation {
            phase: OpExecPhase::FencingRollback,
            ..lease
        },
        8,
        marker
    ));
}

#[test]
fn delete_receipt_finality_preserves_the_key_and_refuses_stale_or_extra_fields() {
    use DeleteReceiptEvidence::{Offline, Purged, Undispatched};

    for (evidence, expected) in [
        (
            Undispatched { fields: 1 },
            DeleteReceiptNext::VerifyEmptyJournal,
        ),
        (Undispatched { fields: 2 }, DeleteReceiptNext::Refuse),
        (
            Offline {
                fields: 2,
                sandbox_fence: Some(2),
            },
            DeleteReceiptNext::Accept,
        ),
        (
            Offline {
                fields: 2,
                sandbox_fence: Some(0),
            },
            DeleteReceiptNext::Refuse,
        ),
        (
            Offline {
                fields: 3,
                sandbox_fence: Some(2),
            },
            DeleteReceiptNext::Refuse,
        ),
        (
            Purged {
                fence: 5,
                slot: "agent-a",
                operation: "purge-a",
            },
            DeleteReceiptNext::VerifyPurgeKey("purge-a"),
        ),
        (
            Purged {
                fence: 4,
                slot: "agent-a",
                operation: "purge-a",
            },
            DeleteReceiptNext::Refuse,
        ),
        (
            Purged {
                fence: 5,
                slot: "agent-b",
                operation: "purge-a",
            },
            DeleteReceiptNext::Refuse,
        ),
    ] {
        assert_eq!(delete_receipt_next(evidence, "agent-a", 5), expected);
    }
}

#[test]
fn delete_predecessor_requires_the_current_unencumbered_worktree_slot() {
    for (revision, status, turn, stop, bound, expected) in [
        (12, "deleting", false, false, Some("agent-a"), true),
        (11, "deleting", false, false, Some("agent-a"), false),
        (12, "deleted", false, false, Some("agent-a"), false),
        (12, "deleting", true, false, Some("agent-a"), false),
        (12, "deleting", false, true, Some("agent-a"), false),
        (12, "deleting", false, false, None, false),
        (12, "deleting", false, false, Some("agent-b"), false),
    ] {
        assert_eq!(
            delete_predecessor_matches(revision, 12, status, turn, stop, "agent-a", bound),
            expected
        );
    }
}

#[test]
fn delete_purge_binds_the_original_operation_and_current_writer() {
    let checkout = PurgeCheckout {
        workspace: "project",
        worktree: "branch",
    };
    let authority = PurgeAuthority {
        sandbox_status: "active",
        sandbox: "sandbox-a",
        generation: Some(11),
        boot: Some("boot-a"),
        home: Some("home-a"),
        workspace: "workspace-a",
        checkout,
        agent: "agent-a",
        origin_fence: 5,
        write_fence: 9,
        operation: "purge-a",
    };
    let provenance = PurgeProvenance {
        origin_fence: 5,
        workspace: Some("workspace-a"),
        sandbox: "sandbox-a",
        generation: 11,
        boot: "boot-a",
        home: "home-a",
    };
    let request = PurgeRequest {
        fence: 9,
        operation: "purge-a",
        slot: "agent-a",
        checkout: Some(checkout),
        provenance: Some(provenance),
    };
    let receipt = PurgeReceipt {
        fence: 9,
        operation: "purge-a",
        slot: "agent-a",
    };
    assert!(delete_purge_matches(authority, request, receipt));
    assert!(delete_purge_matches(
        PurgeAuthority {
            origin_fence: 9,
            ..authority
        },
        PurgeRequest {
            provenance: Some(PurgeProvenance {
                origin_fence: 9,
                ..provenance
            }),
            ..request
        },
        receipt,
    ));

    for stale_authority in [
        PurgeAuthority {
            sandbox_status: "paused",
            ..authority
        },
        PurgeAuthority {
            generation: None,
            ..authority
        },
        PurgeAuthority {
            boot: None,
            ..authority
        },
        PurgeAuthority {
            home: None,
            ..authority
        },
    ] {
        assert!(!delete_purge_matches(stale_authority, request, receipt));
    }
    for different_request in [
        PurgeRequest {
            provenance: None,
            ..request
        },
        PurgeRequest {
            checkout: None,
            ..request
        },
        PurgeRequest {
            checkout: Some(PurgeCheckout {
                workspace: "other",
                ..checkout
            }),
            ..request
        },
        PurgeRequest {
            checkout: Some(PurgeCheckout {
                worktree: "other",
                ..checkout
            }),
            ..request
        },
        PurgeRequest {
            fence: 5,
            ..request
        },
        PurgeRequest {
            slot: "agent-b",
            ..request
        },
        PurgeRequest {
            operation: "purge-b",
            ..request
        },
    ] {
        assert!(!delete_purge_matches(authority, different_request, receipt));
    }
    for different_provenance in [
        PurgeProvenance {
            origin_fence: 9,
            ..provenance
        },
        PurgeProvenance {
            workspace: None,
            ..provenance
        },
        PurgeProvenance {
            workspace: Some("workspace-b"),
            ..provenance
        },
        PurgeProvenance {
            sandbox: "sandbox-b",
            ..provenance
        },
        PurgeProvenance {
            generation: 12,
            ..provenance
        },
        PurgeProvenance {
            boot: "boot-b",
            ..provenance
        },
        PurgeProvenance {
            home: "home-b",
            ..provenance
        },
    ] {
        let different_request = PurgeRequest {
            provenance: Some(different_provenance),
            ..request
        };
        assert!(!delete_purge_matches(authority, different_request, receipt));
    }
    for different_receipt in [
        PurgeReceipt {
            fence: 5,
            ..receipt
        },
        PurgeReceipt {
            slot: "agent-b",
            ..receipt
        },
        PurgeReceipt {
            operation: "purge-b",
            ..receipt
        },
    ] {
        assert!(!delete_purge_matches(authority, request, different_receipt));
    }
}

#[test]
fn claimed_receipt_requires_the_observed_journal_or_exact_key() {
    use cma_core_store::delete_publication::receipt_route::{
        check_claimed_delete_receipt, AgentRuntimeEffects, DeleteReceiptAction,
        DeleteReceiptCompletion, DeleteReceiptRead, DeleteReceiptStored, DeleteReceiptSubject,
    };
    use DeleteReceiptAction::*;

    let subject = DeleteReceiptSubject {
        status: AgentStatus::Deleted,
        deleted_at: Some(1),
        expected: DeleteReceiptIdentity {
            agent: "agent",
            owner: "owner",
            sandbox: "sandbox",
            workspace: "workspace",
            worktree: "worktree",
        },
        row: DeleteReceiptIdentity {
            agent: Some("agent"),
            owner: Some("owner"),
            sandbox: Some("sandbox"),
            workspace: Some("workspace"),
            worktree: Some("worktree"),
        },
    };
    let lease = LeaseObservation {
        id: "delete",
        kind: MajorOpKind::DeleteAgent,
        fence: 5,
        origin: 2,
        owner: "worker",
        until_ms: 450,
        deadline_ms: 400,
        phase: OpExecPhase::Executing,
    };
    let marker = DeleteReceiptMarker {
        row_revision: Some(7),
        operation: Some("delete"),
        write_fence: Some(5),
        settled_revision: Some(7),
    };
    let stored = DeleteReceiptStored {
        lease: Some(&lease),
        marker: Some(marker),
        revision: 7,
        kind: Some(Some("offline")),
    };
    for (kind, expected) in [
        (None, Refuse),
        (Some(None), DecodePurge),
        (Some(Some("other")), DecodePurge),
        (Some(Some("offline")), ReadOffline),
        (Some(Some("undispatched")), ReadUndispatched),
    ] {
        assert_eq!(
            check_claimed_delete_receipt(DeleteReceiptRead::Stored(DeleteReceiptStored {
                kind,
                ..stored
            })),
            expected
        );
        assert_eq!(
            check_claimed_delete_receipt(DeleteReceiptRead::Stored(DeleteReceiptStored {
                kind,
                revision: 8,
                ..stored
            })),
            Refuse
        );
    }
    let offline = DeleteReceiptEvidence::Offline {
        fields: 2,
        sandbox_fence: Some(1),
    };
    assert_eq!(
        check_claimed_delete_receipt(DeleteReceiptRead::Finality {
            evidence: Some(offline),
            agent: "agent",
            fence: 5
        }),
        CheckOffline
    );
    for (status, revision, expected) in [
        (AgentStatus::Deleted, 7, Accept),
        (AgentStatus::Deleting, 7, Refuse),
        (AgentStatus::Deleted, 8, Refuse),
    ] {
        assert_eq!(
            check_claimed_delete_receipt(DeleteReceiptRead::Complete {
                subject: DeleteReceiptSubject { status, ..subject },
                stored: DeleteReceiptStored { revision, ..stored },
                evidence: offline,
                completion: DeleteReceiptCompletion::Offline,
            }),
            expected
        );
    }
    let runtime = AgentRuntimeEffects {
        work_receipts: false,
        cleanup_debt: false,
        resolved_skills: false,
        warm_conversation_id: false,
        live_skills: false,
        conversation_id: false,
        runtime_generation: false,
        active_turn: false,
        operation: false,
        queued_messages: false,
        ready_at: false,
    };
    for (origin, markers, arrays, expected) in [
        (true, [false], [Some(0), Some(0)], Accept),
        (false, [false], [Some(0), Some(0)], Refuse),
        (true, [true], [Some(0), Some(0)], Refuse),
        (true, [false], [Some(0), None], Refuse),
    ] {
        assert_eq!(
            check_claimed_delete_receipt(DeleteReceiptRead::Complete {
                subject,
                stored: DeleteReceiptStored {
                    kind: Some(Some("undispatched")),
                    ..stored
                },
                evidence: DeleteReceiptEvidence::Undispatched { fields: 1 },
                completion: DeleteReceiptCompletion::Journal {
                    lifecycle_origin: origin,
                    runtime,
                    markers: &markers,
                    arrays: &arrays
                },
            }),
            expected
        );
    }
    for (operation, kind, expected) in [
        ("purge-key", Some(None), Accept),
        ("foreign-key", Some(None), Refuse),
        ("purge-key", Some(Some("offline")), Refuse),
    ] {
        assert_eq!(
            check_claimed_delete_receipt(DeleteReceiptRead::Complete {
                subject,
                stored: DeleteReceiptStored { kind, ..stored },
                evidence: DeleteReceiptEvidence::Purged {
                    fence: 5,
                    slot: "agent",
                    operation
                },
                completion: DeleteReceiptCompletion::PurgeKey {
                    expected: "purge-key"
                },
            }),
            expected
        );
    }
}

#[test]
fn claimed_terminal_preserves_first_refusal_and_guarded_row() {
    use cma_core_store::delete_publication::claim_terminal::{
        claimed_delete_terminal, DeleteTerminalAction, DeleteTerminalFence, DeleteTerminalRead,
    };
    use cma_sandbox_domain::status::SandboxStatus;
    use DeleteTerminalAction::*;

    for (kind, phase, at, fence, expected) in [
        (
            MajorOpKind::StopAgent,
            OpExecPhase::Executing,
            Some(0),
            Some(DeleteTerminalFence::StaleFence),
            Conflict,
        ),
        (
            MajorOpKind::DeleteAgent,
            OpExecPhase::FencingRollback,
            Some(0),
            Some(DeleteTerminalFence::StaleFence),
            Conflict,
        ),
        (
            MajorOpKind::DeleteAgent,
            OpExecPhase::Executing,
            None,
            Some(DeleteTerminalFence::StaleFence),
            Conflict,
        ),
        (
            MajorOpKind::DeleteAgent,
            OpExecPhase::Executing,
            Some(0),
            None,
            ReadFence,
        ),
        (
            MajorOpKind::DeleteAgent,
            OpExecPhase::Executing,
            Some(0),
            Some(DeleteTerminalFence::Current),
            ReadSnapshot,
        ),
        (
            MajorOpKind::DeleteAgent,
            OpExecPhase::Executing,
            Some(0),
            Some(DeleteTerminalFence::StaleFence),
            StaleFence,
        ),
        (
            MajorOpKind::DeleteAgent,
            OpExecPhase::Executing,
            Some(0),
            Some(DeleteTerminalFence::Superseded),
            Superseded,
        ),
    ] {
        assert_eq!(
            claimed_delete_terminal(DeleteTerminalRead::BeforeSnapshot {
                kind,
                phase,
                at,
                fence
            }),
            expected
        );
    }
    for (revision, bound, expected) in [
        (7, Some("agent"), PrepareGuard),
        (6, Some("agent"), Superseded),
        (7, Some("other"), Superseded),
    ] {
        assert_eq!(
            claimed_delete_terminal(DeleteTerminalRead::Predecessor {
                revision,
                expected_revision: 7,
                status: "deleting",
                has_turn: false,
                has_stop: false,
                agent: "agent",
                worktree_agent: bound,
            }),
            expected
        );
    }
    for (parent, has_runtime, expected) in [
        (SandboxStatus::Paused, false, EncodeFinality),
        (SandboxStatus::Paused, true, Superseded),
        (SandboxStatus::Active, false, Superseded),
    ] {
        assert_eq!(
            claimed_delete_terminal(DeleteTerminalRead::Offline {
                parent,
                has_runtime
            }),
            expected
        );
    }
    assert_eq!(
        claimed_delete_terminal(DeleteTerminalRead::GuardedRow { found: false }),
        Superseded
    );
    assert_eq!(
        claimed_delete_terminal(DeleteTerminalRead::GuardedRow { found: true }),
        BuildFrame
    );
}
