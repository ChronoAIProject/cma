use cma_core_store::delete_publication::claim_terminal::{
    claimed_delete_terminal, DeleteTerminalAction, DeleteTerminalFence, DeleteTerminalRead,
};
use cma_core_store::delete_publication::receipt_route::{
    check_claimed_delete_receipt, AgentRuntimeEffects, DeleteReceiptCompletion, DeleteReceiptRead,
    DeleteReceiptStored, DeleteReceiptSubject,
};
use cma_core_store::delete_publication::terminal::{
    delete_terminal_frame, delete_terminal_guard, DeleteFinalitySource, DeleteTerminalTarget,
    DeleteTerminalWrite,
};
use cma_core_store::delete_publication::terminal_receipt::{
    delete_readback_frame, delete_receipt_marker, delete_receipt_next, delete_receipt_subject,
    DeleteReadback, DeleteReceiptEvidence, DeleteReceiptIdentity, DeleteReceiptMarker,
    DeleteReceiptNext,
};
use cma_core_store::delete_publication::*;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};
use vstd::prelude::*;

verus! {
    fn predecessor(
        revision: u64,
        expected: u64,
        status: &str,
        has_turn: bool,
        has_stop: bool,
        agent: &str,
        bound: Option<&str>,
    ) {
        if delete_predecessor_matches(revision, expected, status, has_turn, has_stop, agent, bound) {
            assert(revision == expected);
            assert(status@ == "deleting"@);
            assert(bound matches Some(slot) && slot@ == agent@);
        }

        let current = delete_predecessor_matches(12, 12, "deleting", false, false, "a", Some("a"));
        assert(current);
        let stopped = delete_predecessor_matches(12, 12, "deleting", false, true, "a", Some("a"));
        assert(!stopped); // checks delete_predecessor_result with delete_publication_client::predecessor in delete_publication::delete_predecessor_requires_the_current_unencumbered_worktree_slot
    }

    fn purge(authority: PurgeAuthority, request: PurgeRequest, receipt: PurgeReceipt) {
        if delete_purge_matches(authority, request, receipt) {
            assert(request.fence == authority.write_fence);
            assert(receipt.slot@ == authority.agent@);
            assert(receipt.operation@ == authority.operation@);
            assert(request.provenance matches Some(provenance)
                && provenance.origin_fence == authority.origin_fence);
        }

        let checkout = PurgeCheckout { workspace: "project", worktree: "work" };
        let snapshot = PurgeAuthority {
            sandbox_status: "active", sandbox: "sandbox-a", generation: Some(11),
            boot: Some("boot-a"), home: Some("home-a"), workspace: "workspace-a", checkout,
            agent: "agent-a", origin_fence: 5, write_fence: 9, operation: "purge-a",
        };
        let issued = PurgeRequest {
            fence: 9, operation: "purge-a", slot: "agent-a", checkout: Some(checkout),
            provenance: Some(PurgeProvenance {
                origin_fence: 5, workspace: Some("workspace-a"), sandbox: "sandbox-a",
                generation: 11, boot: "boot-a", home: "home-a",
            }),
        };
        let current = delete_purge_matches(snapshot, issued, PurgeReceipt { fence: 9, operation: "purge-a", slot: "agent-a" });
        assert(current);
        let previous = delete_purge_matches(snapshot, issued, PurgeReceipt { fence: 5, operation: "purge-a", slot: "agent-a" });
        assert(!previous); // checks delete_purge_result with delete_publication_client::purge in delete_publication::delete_purge_binds_the_original_operation_and_current_writer
    }

    fn terminal_frame() {
        let frame = delete_terminal_frame(7, 9, "settlement time", 8, 5, "delete operation", 31u8);
        let revision_overflow = delete_terminal_frame(u64::MAX, u64::MAX, "time", 8, 5, "delete", 31u8);
        let sequence_overflow = delete_terminal_frame(7, u64::MAX, "time", 8, 5, "delete", 31u8);
        assert(revision_overflow is RevisionExhausted && sequence_overflow is SequenceExhausted && (frame matches DeleteTerminalWrite::Publish(frame) && frame.status is Deleted && frame.revision == 8 && frame.sequence == 10 && frame.settled_at@ == "settlement time"@ && frame.agent_fence == 8 && frame.write_fence == 5 && frame.operation_id@ == "delete operation"@ && frame.finality == 31)); // checks delete_terminal_frame_result with delete_publication_client::terminal_frame in delete_publication::terminal_frame_binds_the_exact_successor_and_receipt
    }

    fn terminal_guard(target: DeleteTerminalTarget, lease: &u64, fence: u64) {
        let purged = delete_terminal_guard(DeleteFinalitySource::Purged, target, lease, fence);
        let undispatched = delete_terminal_guard(DeleteFinalitySource::Undispatched, target, lease, fence);
        let offline = delete_terminal_guard(DeleteFinalitySource::Offline, target, lease, fence);
        assert(purged.status is Deleting && purged.target == target && purged.lease == lease && purged.write_fence == fence && purged.require_live_custody && undispatched.require_live_custody && !offline.require_live_custody); // checks delete_terminal_guard_result with delete_publication_client::terminal_guard in delete_publication::terminal_guard_binds_the_row_and_requires_live_custody_only_for_numbered_delete
    }

    fn terminal_subject() {
        proof {
            reveal_strlit("agent"); reveal_strlit("owner"); reveal_strlit("sandbox");
            reveal_strlit("workspace"); reveal_strlit("worktree"); reveal_strlit("moved");
        }
        let subject = DeleteReceiptIdentity {
            agent: "agent", owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "worktree",
        };
        let row = DeleteReceiptIdentity {
            agent: Some("agent"), owner: Some("owner"), sandbox: Some("sandbox"),
            workspace: Some("workspace"), worktree: Some("worktree"),
        };
        let accepted = delete_receipt_subject(AgentStatus::Deleted, Some(0), subject, row);
        let moved = delete_receipt_subject(AgentStatus::Deleted, Some(0), subject,
            DeleteReceiptIdentity { workspace: Some("moved"), ..row });
        let undated = delete_receipt_subject(AgentStatus::Deleted, None, subject, row);
        let deleting = delete_receipt_subject(AgentStatus::Deleting, Some(0), subject, row);
        let wrong_agent = delete_receipt_subject(AgentStatus::Deleted, Some(0), subject,
            DeleteReceiptIdentity { agent: Some("moved"), ..row });
        let wrong_owner = delete_receipt_subject(AgentStatus::Deleted, Some(0), subject,
            DeleteReceiptIdentity { owner: Some("moved"), ..row });
        let wrong_sandbox = delete_receipt_subject(AgentStatus::Deleted, Some(0), subject,
            DeleteReceiptIdentity { sandbox: Some("moved"), ..row });
        let wrong_worktree = delete_receipt_subject(AgentStatus::Deleted, Some(0), subject,
            DeleteReceiptIdentity { worktree: Some("moved"), ..row });
        assert(!deleting && !wrong_agent && !wrong_owner && !wrong_sandbox && !wrong_worktree);
        assert(accepted && !moved && !undated); // checks delete_receipt_subject_result with delete_publication_client::terminal_subject in delete_publication::delete_receipt_requires_exact_subject_and_valid_time
    }

    fn terminal_marker() {
        proof { reveal_strlit("delete"); reveal_strlit("stop"); reveal_strlit(""); }
        let lease = LeaseObservation {
            id: "delete", kind: MajorOpKind::DeleteAgent, fence: 12, origin: 10,
            owner: "member", until_ms: 46000, deadline_ms: 45000, phase: OpExecPhase::Executing,
        };
        let marker = DeleteReceiptMarker {
            row_revision: Some(8), operation: Some("delete"), write_fence: Some(12), settled_revision: Some(8),
        };
        let current = delete_receipt_marker(&lease, 8, marker);
        let older = delete_receipt_marker(&lease, 8, DeleteReceiptMarker { write_fence: Some(10), ..marker });
        let stale_revision = delete_receipt_marker(&lease, 8, DeleteReceiptMarker { settled_revision: Some(7), ..marker });
        let wrong_kind = delete_receipt_marker(&LeaseObservation { kind: MajorOpKind::StopAgent, ..lease }, 8, marker);
        let rollback = delete_receipt_marker(&LeaseObservation { phase: OpExecPhase::FencingRollback, ..lease }, 8, marker);
        let empty_id = delete_receipt_marker(&LeaseObservation { id: "", ..lease }, 8, DeleteReceiptMarker { operation: Some(""), ..marker });
        let zero_origin = delete_receipt_marker(&LeaseObservation { origin: 0, ..lease }, 8, marker);
        let future_origin = delete_receipt_marker(&LeaseObservation { origin: 13, ..lease }, 8, marker);
        let wrong_row = delete_receipt_marker(&lease, 8, DeleteReceiptMarker { row_revision: Some(7), ..marker });
        let wrong_operation = delete_receipt_marker(&lease, 8, DeleteReceiptMarker { operation: Some("stop"), ..marker });
        let large_revision = delete_receipt_marker(&lease, i64::MAX as u64 + 1, marker);
        let large_fence = delete_receipt_marker(&LeaseObservation { fence: i64::MAX as u64 + 1, ..lease }, 8, marker);
        assert(!wrong_kind && !rollback && !empty_id && !zero_origin && !future_origin && !wrong_row && !wrong_operation && !large_revision && !large_fence);
        assert(current && !older && !stale_revision); // checks delete_receipt_marker_result with delete_publication_client::terminal_marker in delete_publication::delete_receipt_marker_rejects_the_origin_fence_and_stale_revision
    }

    fn terminal_finality(agent: &str, operation: &str) {
        let current = delete_receipt_next(DeleteReceiptEvidence::Purged { fence: 5, slot: agent, operation }, agent, 5);
        let stale = delete_receipt_next(DeleteReceiptEvidence::Purged { fence: 4, slot: agent, operation }, agent, 5);
        let local = delete_receipt_next(DeleteReceiptEvidence::Offline { fields: 2, sandbox_fence: Some(2) }, agent, 5);
        let empty = delete_receipt_next(DeleteReceiptEvidence::Undispatched { fields: 1 }, agent, 5);
        proof { reveal_strlit("agent-a"); reveal_strlit("agent-b"); }
        let wrong_slot = delete_receipt_next(DeleteReceiptEvidence::Purged { fence: 5, slot: "agent-b", operation }, "agent-a", 5);
        let extra_undispatched = delete_receipt_next(DeleteReceiptEvidence::Undispatched { fields: 2 }, agent, 5);
        let extra_offline = delete_receipt_next(DeleteReceiptEvidence::Offline { fields: 3, sandbox_fence: Some(2) }, agent, 5);
        let zero_fence = delete_receipt_next(DeleteReceiptEvidence::Offline { fields: 2, sandbox_fence: Some(0) }, agent, 5);
        let negative_fence = delete_receipt_next(DeleteReceiptEvidence::Offline { fields: 2, sandbox_fence: Some(-1) }, agent, 5);
        let missing_fence = delete_receipt_next(DeleteReceiptEvidence::Offline { fields: 2, sandbox_fence: None }, agent, 5);
        assert(wrong_slot is Refuse && extra_undispatched is Refuse && extra_offline is Refuse && zero_fence is Refuse && negative_fence is Refuse && missing_fence is Refuse);
        assert((current matches DeleteReceiptNext::VerifyPurgeKey(key) && key@ == operation@) && stale is Refuse && local is Accept && empty is VerifyEmptyJournal); // checks delete_receipt_next_result with delete_publication_client::terminal_finality in delete_publication::delete_receipt_finality_preserves_the_key_and_refuses_stale_or_extra_fields
    }

    fn terminal_readback(subject: DeleteReceiptIdentity<&str>, lease: &u64) {
        let read = delete_readback_frame(i64::MAX as u64 - 1, subject, lease, 21u64);
        let range = delete_readback_frame(i64::MAX as u64, subject, lease, 21u64);
        let overflow = delete_readback_frame(u64::MAX, subject, lease, 21u64);
        assert(range is RevisionOutsideBson && overflow is RevisionExhausted && (read matches DeleteReadback::Read(frame) && frame.revision == i64::MAX && frame.status is Deleted && frame.subject == subject && frame.lease == lease && frame.finality == 21)); // checks delete_readback_frame_result with delete_publication_client::terminal_readback in delete_publication::delete_readback_binds_the_successor_before_starting_the_snapshot
    }

    fn claimed_receipt_readback() {
        proof {
            reveal_strlit("agent"); reveal_strlit("owner"); reveal_strlit("sandbox");
            reveal_strlit("workspace"); reveal_strlit("worktree"); reveal_strlit("delete");
            reveal_strlit("offline"); reveal_strlit("undispatched");
            reveal_strlit("key-a"); reveal_strlit("key-b");
        }
        let subject = DeleteReceiptSubject {
            status: AgentStatus::Deleted, deleted_at: Some(1),
            expected: DeleteReceiptIdentity { agent: "agent", owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "worktree" },
            row: DeleteReceiptIdentity { agent: Some("agent"), owner: Some("owner"), sandbox: Some("sandbox"), workspace: Some("workspace"), worktree: Some("worktree") },
        };
        let lease = LeaseObservation {
            id: "delete", kind: MajorOpKind::DeleteAgent, fence: 5, origin: 1,
            owner: "holder", until_ms: 5000, deadline_ms: 45000, phase: OpExecPhase::Executing,
        };
        let marker = DeleteReceiptMarker {
            row_revision: Some(7), operation: Some("delete"), write_fence: Some(5), settled_revision: Some(7),
        };
        let stored = DeleteReceiptStored { lease: Some(&lease), marker: Some(marker), revision: 7, kind: Some(Some("offline")) };
        let subject_read = check_claimed_delete_receipt(DeleteReceiptRead::Subject(subject));
        let stored_read = check_claimed_delete_receipt(DeleteReceiptRead::Stored(stored));
        let offline = DeleteReceiptEvidence::Offline { fields: 2, sandbox_fence: Some(1) };
        let offline_read = check_claimed_delete_receipt(DeleteReceiptRead::Finality { evidence: Some(offline), agent: "agent", fence: 5 });
        let exact_offline = check_claimed_delete_receipt(DeleteReceiptRead::Complete {
            subject, stored, evidence: offline, completion: DeleteReceiptCompletion::Offline,
        });
        let wrong_marker = check_claimed_delete_receipt(DeleteReceiptRead::Complete {
            subject,
            stored: DeleteReceiptStored { marker: Some(DeleteReceiptMarker { write_fence: Some(4), ..marker }), ..stored },
            evidence: offline, completion: DeleteReceiptCompletion::Offline,
        });
        let wrong_subject = check_claimed_delete_receipt(DeleteReceiptRead::Complete {
            subject: DeleteReceiptSubject { status: AgentStatus::Deleting, ..subject },
            stored, evidence: offline, completion: DeleteReceiptCompletion::Offline,
        });
        let runtime = AgentRuntimeEffects {
            work_receipts: false, cleanup_debt: false, resolved_skills: false,
            warm_conversation_id: false, live_skills: false, conversation_id: false,
            runtime_generation: false, active_turn: false, operation: false,
            queued_messages: false, ready_at: false,
        };
        let local = DeleteReceiptStored { kind: Some(Some("undispatched")), ..stored };
        let undispatched = DeleteReceiptEvidence::Undispatched { fields: 1 };
        let quiet_markers: &[bool] = &[false];
        let retained_markers: &[bool] = &[true];
        let full_arrays: &[Option<usize>] = &[Some(0), Some(0)];
        let missing_array: &[Option<usize>] = &[Some(0), None];
        proof {
            use cma_core_store::delete_publication::terminal_receipt::{
                delete_receipt_marker_result, delete_receipt_subject_result,
            };
            use cma_core_store::rules::empty_effect_journal_evidence;
            use cma_sandbox_domain::agent_transition::agent_runtime_effects_rule;

            assert(exists |exact: bool| #[trigger] delete_receipt_subject_result(subject.status, subject.deleted_at, subject.expected, subject.row, exact) && exact) by {
                assert(delete_receipt_subject_result(subject.status, subject.deleted_at, subject.expected, subject.row, true));
            };
            assert(exists |exact: bool| #[trigger] delete_receipt_marker_result(&lease, 7, marker, exact) && exact) by {
                assert(delete_receipt_marker_result(&lease, 7, marker, true));
            };
            assert(quiet_markers@ =~= seq![false]);
            assert(retained_markers@ =~= seq![true]);
            assert(full_arrays@ =~= seq![Some(0usize), Some(0usize)]);
            assert(missing_array@ =~= seq![Some(0usize), None]);
            assert(exists |empty: bool| #[trigger] agent_runtime_effects_rule(true, runtime, empty) && empty) by {
                assert(agent_runtime_effects_rule(true, runtime, true));
            };
            assert(exists |empty: bool| #[trigger] empty_effect_journal_evidence(quiet_markers@, full_arrays@, empty) && empty) by {
                assert(empty_effect_journal_evidence(quiet_markers@, full_arrays@, true));
            };
            assert forall |empty: bool| #[trigger] empty_effect_journal_evidence(quiet_markers@, missing_array@, empty) implies !empty by {
                if empty { assert(missing_array@[1] == Some(0usize)); }
            };
            assert forall |empty: bool| #[trigger] empty_effect_journal_evidence(retained_markers@, full_arrays@, empty) implies !empty by {
                if empty { assert(!retained_markers@[0]); }
            };
        }
        let clean = check_claimed_delete_receipt(DeleteReceiptRead::Complete {
            subject, stored: local, evidence: undispatched,
            completion: DeleteReceiptCompletion::Journal {
                lifecycle_origin: true, runtime, markers: quiet_markers, arrays: full_arrays,
            },
        });
        let partial = check_claimed_delete_receipt(DeleteReceiptRead::Complete {
            subject, stored: local, evidence: undispatched,
            completion: DeleteReceiptCompletion::Journal {
                lifecycle_origin: true, runtime, markers: quiet_markers, arrays: missing_array,
            },
        });
        let retained = check_claimed_delete_receipt(DeleteReceiptRead::Complete {
            subject, stored: local, evidence: undispatched,
            completion: DeleteReceiptCompletion::Journal {
                lifecycle_origin: true, runtime, markers: retained_markers, arrays: full_arrays,
            },
        });
        let receiver = DeleteReceiptStored { kind: Some(None), ..stored };
        let purge = DeleteReceiptEvidence::Purged { fence: 5, slot: "agent", operation: "key-a" };
        let exact_key = check_claimed_delete_receipt(DeleteReceiptRead::Complete {
            subject, stored: receiver, evidence: purge, completion: DeleteReceiptCompletion::PurgeKey { expected: "key-a" },
        });
        let wrong_key = check_claimed_delete_receipt(DeleteReceiptRead::Complete {
            subject, stored: receiver, evidence: purge, completion: DeleteReceiptCompletion::PurgeKey { expected: "key-b" },
        });
        assert(subject_read is ReadStored && stored_read is ReadOffline && offline_read is CheckOffline);
        assert(exact_offline is Accept && wrong_marker is Refuse && wrong_subject is Refuse);
        proof {
            use cma_core_store::delete_publication::terminal_receipt::delete_receipt_marker_result;
            use cma_core_store::rules::empty_effect_journal_evidence;
            use cma_sandbox_domain::agent_transition::agent_runtime_effects_rule;

            // The prover does not connect an equal value with the field of the receipt that carries it.
            assert(delete_receipt_marker_result(&lease, local.revision, marker, true));
            assert(delete_receipt_marker_result(&lease, receiver.revision, marker, true));
            let completion = DeleteReceiptCompletion::Journal {
                lifecycle_origin: true, runtime, markers: quiet_markers, arrays: full_arrays,
            };
            if let DeleteReceiptCompletion::Journal { lifecycle_origin, runtime: effects, markers, arrays } = completion {
                assert(agent_runtime_effects_rule(lifecycle_origin, effects, true));
                assert(empty_effect_journal_evidence(markers@, arrays@, true));
            }
        }
        assert(clean is Accept && partial is Refuse && retained is Refuse);
        assert(exact_key is Accept && wrong_key is Refuse); // checks delete_receipt_read_result with delete_publication_client::claimed_receipt_readback in delete_publication::claimed_receipt_requires_the_observed_journal_or_exact_key
    }

    fn claimed_terminal_checks_authority_in_order() {
        let invalid = claimed_delete_terminal(DeleteTerminalRead::BeforeSnapshot {
            kind: MajorOpKind::DeleteAgent, phase: OpExecPhase::FencingRollback,
            at: Some(1), fence: Some(DeleteTerminalFence::StaleFence),
        });
        let before = claimed_delete_terminal(DeleteTerminalRead::BeforeSnapshot {
            kind: MajorOpKind::DeleteAgent, phase: OpExecPhase::Executing, at: Some(1), fence: None,
        });
        let stale = claimed_delete_terminal(DeleteTerminalRead::BeforeSnapshot {
            kind: MajorOpKind::DeleteAgent, phase: OpExecPhase::Executing,
            at: Some(1), fence: Some(DeleteTerminalFence::StaleFence),
        });
        let read = claimed_delete_terminal(DeleteTerminalRead::BeforeSnapshot {
            kind: MajorOpKind::DeleteAgent, phase: OpExecPhase::Executing,
            at: Some(1), fence: Some(DeleteTerminalFence::Current),
        });
        let offline = claimed_delete_terminal(DeleteTerminalRead::Offline {
            parent: cma_sandbox_domain::status::SandboxStatus::Paused, has_runtime: false,
        });
        let no_match = claimed_delete_terminal(DeleteTerminalRead::GuardedRow { found: false });
        assert(invalid is Conflict && before is ReadFence && stale is StaleFence && read is ReadSnapshot && offline is EncodeFinality && no_match is Superseded); // checks delete_terminal_read_result with delete_publication_client::claimed_terminal_checks_authority_in_order in delete_publication::claimed_terminal_preserves_first_refusal_and_guarded_row
    }
}
