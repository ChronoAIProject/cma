use cma_operation_runner::fenced_timeout::{
    delete_agent_rules::DeleteClaimStore,
    delete_settlement_rules::*,
};
use cma_operation_runner::writer::lexically_before;
use cma_sandbox_domain::{
    lease::{lease_facts, ActiveOpLease, LeaseObservation, MajorOpKind, OpExecPhase},
    status::{AgentStatus, WorktreeStatus},
};
use vstd::prelude::*;

verus! {

pub fn claim_keeps_the_original_deadline_and_effect_fence(
    lease: &ActiveOpLease, owner: String, foreign_member: String, replacement: String,
)
    requires
        lease_facts(lease) == ("delete"@, MajorOpKind::DeleteAgent, 1u64, None,
            "owner"@, 5_100i64, 45_100i64, cma_sandbox_domain::OpExecPhase::Executing),
        owner@ == "owner"@,
        foreign_member@ == "other"@,
        replacement@ == "other"@,
{
    proof {
        reveal_strlit("owner");
        reveal_strlit("other");
        reveal_strlit("unclaimed");
    }
    let stale = delete_lease_write(DeleteClaimStore::Memory, lease, owner.clone(), 5_099, 5_000);
    let foreign = delete_lease_write(DeleteClaimStore::Mongo, lease, foreign_member, 5_099, 5_000);
    let renewed = delete_lease_write(DeleteClaimStore::Mongo, lease, owner, 5_099, 5_000);
    let replaced = delete_lease_write(DeleteClaimStore::Mongo, lease, replacement, 5_100, 5_000);
    assert(stale is Hold && foreign is Hold && (renewed matches DeleteLeaseWrite::Replace(next) && lease_facts(&next).2 == 1 && lease_facts(&next).6 == 45_100) && (replaced matches DeleteLeaseWrite::Replace(next) && lease_facts(&next).2 == 2 && lease_facts(&next).3 == Some(1u64) && lease_facts(&next).4 == "other"@ && lease_facts(&next).6 == 45_100)); // checks agent_delete_lease_write_rule with delete_settlement_client::claim_keeps_the_original_deadline_and_effect_fence in delete_settlement_rules::claim_keeps_the_original_deadline_and_effect_fence
}

pub fn memory_delete_claims_at_both_ready_and_lease_equality() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("worker");
        reveal_strlit("unclaimed");
        let at = vstd::utf8::encode_utf8("a"@);
        let later = vstd::utf8::encode_utf8("b"@);
        assert(vstd::utf8::encode_utf8(seq!['a']) == seq![97u8]) by (compute);
        assert(vstd::utf8::encode_utf8(seq!['b']) == seq![98u8]) by (compute);
        assert(at =~= seq![97u8]);
        assert(later =~= seq![98u8]);
        assert(!lexically_before(at, at));
        assert(lexically_before(at, later)) by {
            assert(at[0] < later[0]);
            assert(forall|j: int| 0 <= j < 0 ==> #[trigger] at[j] == later[j]);
        }
    }
    let held = LeaseObservation {
        id: "delete", kind: MajorOpKind::DeleteAgent, fence: 6, owner: "worker", until_ms: 5_000,
        deadline_ms: 45_000, phase: OpExecPhase::Executing, origin: 3,
    };
    let due = delete_memory_due(AgentStatus::Deleting, 6, "a", &held, "a", 5_000);
    let held_live = delete_memory_due(AgentStatus::Deleting, 6, "a", &held, "a", 4_999);
    let future_ready = delete_memory_due(AgentStatus::Deleting, 6, "b", &held, "a", 5_000);
    let newer_fence = delete_memory_due(AgentStatus::Deleting, 7, "a", &held, "a", 5_000);
    let wrong_status = delete_memory_due(AgentStatus::Deleted, 6, "a", &held, "a", 5_000);
    let fresh = LeaseObservation { owner: "unclaimed", origin: 6, ..held };
    let acquired = delete_memory_due(AgentStatus::Deleting, 6, "a", &fresh, "a", 1);
    let displaced = LeaseObservation { origin: 3, ..fresh };
    let wrong_origin = delete_memory_due(AgentStatus::Deleting, 6, "a", &displaced, "a", 5_000);
    let rollback = LeaseObservation { phase: OpExecPhase::FencingRollback, ..fresh };
    let wrong_phase = delete_memory_due(AgentStatus::Deleting, 6, "a", &rollback, "a", 5_000);
    assert(due && !held_live && !future_ready && !newer_fence && !wrong_status && acquired && !wrong_origin && !wrong_phase); // checks agent_delete_memory_due_rule with delete_settlement_client::memory_delete_claims_at_both_ready_and_lease_equality in delete_settlement_rules::memory_delete_claims_at_both_ready_and_lease_equality
}

pub fn memory_delete_refuses_sequence_before_custody_and_lease_equality(lease: &ActiveOpLease)
    requires
        lease_facts(lease) == ("delete"@, MajorOpKind::DeleteAgent, 6u64, None,
            "worker"@, 5_000i64, 45_000i64, cma_sandbox_domain::OpExecPhase::Executing),
{
    proof {
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    let lineage = DeleteMemoryLineage { agent: Some("agent"), worktree: "tree", workspace: "ws", sandbox: "sandbox", owner: "owner" };
    let custody = DeleteMemoryCustody {
        recorded_seq: 7, actual_seq: 7, appended: Some(4), updated: Some(4), status: AgentStatus::Deleting,
        revision: 4, expected_revision: 4, fence: 6, recorded_fence: 6, holder: "worker",
        expected: lineage, worktree: lineage, worktree_revision: 3, lease: Some(lease),
    };
    let accepted = delete_memory_custody(custody);
    let equality = delete_memory_custody(DeleteMemoryCustody { appended: Some(5), ..custody });
    let stale = delete_memory_custody(DeleteMemoryCustody { actual_seq: 8, appended: None, ..custody });
    let wrong_owner = delete_memory_custody(DeleteMemoryCustody { worktree: DeleteMemoryLineage { owner: "other", ..lineage }, ..custody });
    let empty = delete_memory_custody(DeleteMemoryCustody { lease: None, ..custody });
    assert(accepted == Ok(lease) && equality == Err(DeleteMemoryRefusal::Conflict) && stale == Err(DeleteMemoryRefusal::Sequence) && wrong_owner == Err(DeleteMemoryRefusal::Conflict) && empty == Err(DeleteMemoryRefusal::Conflict)); // checks agent_delete_memory_custody_rule with delete_settlement_client::memory_delete_refuses_sequence_before_custody_and_lease_equality in delete_settlement_rules::memory_delete_refuses_sequence_before_custody_and_lease_equality
}

pub fn memory_purge_receipt_requires_the_exact_slot_key_and_fence() {
    proof {
        reveal_strlit("agt");
        reveal_strlit("other");
        reveal_strlit("original");
        reveal_strlit("successor");
    }
    let receipt = DeleteMemoryReceipt { authority_fence: 6, slot: "agt", operation: "original", active_turn: None };
    let allowed = delete_memory_receipt(receipt, 6, "agt", "original");
    let wrong_fence = delete_memory_receipt(DeleteMemoryReceipt { authority_fence: 5, slot: "agt", operation: "original", active_turn: None }, 6, "agt", "original");
    let wrong_slot = delete_memory_receipt(DeleteMemoryReceipt { authority_fence: 6, slot: "other", operation: "original", active_turn: None }, 6, "agt", "original");
    let wrong_key = delete_memory_receipt(DeleteMemoryReceipt { authority_fence: 6, slot: "agt", operation: "successor", active_turn: None }, 6, "agt", "original");
    let turn = delete_memory_receipt(DeleteMemoryReceipt { authority_fence: 6, slot: "agt", operation: "original", active_turn: Some(1) }, 6, "agt", "original");
    assert(allowed && !wrong_fence && !wrong_slot && !wrong_key && !turn); // checks agent_delete_memory_receipt_rule with delete_settlement_client::memory_purge_receipt_requires_the_exact_slot_key_and_fence in delete_settlement_rules::memory_purge_receipt_requires_the_exact_slot_key_and_fence
}

pub fn memory_delete_log_successor_refuses_overflow() {
    let one = delete_memory_sequence(7);
    let end = delete_memory_sequence(u64::MAX - 1);
    let overflow = delete_memory_sequence(u64::MAX);
    assert(one == Some(8u64) && end == Some(u64::MAX) && overflow is None); // checks agent_delete_memory_sequence_rule with delete_settlement_client::memory_delete_log_successor_refuses_overflow in delete_settlement_rules::memory_delete_log_successor_refuses_overflow
}

pub fn memory_delete_publication_requires_whole_record_equality_and_valid_conversation() {
    let expected = (3u64, 4u64, 5u64, Some(6u64));
    let supplied = (3u64, 4u64, 5u64, Some(6u64));
    let wrong_event = (3u64, 4u64, 7u64, Some(6u64));
    let equal =
        |actual: &(u64, u64, u64, Option<u64>), target: &(u64, u64, u64, Option<u64>)| -> (answer: bool)
            ensures answer == (*actual == *target) { *actual == *target };
    let valid = |target: &(u64, u64, u64, Option<u64>)| -> (answer: bool)
        ensures answer == (target.0 == 3) { target.0 == 3 };
    let invalid = |target: &(u64, u64, u64, Option<u64>)| -> (answer: bool)
        ensures answer == (target.0 == 2) { target.0 == 2 };
    assert(equal.ensures((&supplied, &expected), true));
    assert(!equal.ensures((&wrong_event, &expected), true));
    assert(valid.ensures((&expected,), true));
    assert(!invalid.ensures((&expected,), true));
    let exact = delete_memory_projection(&supplied, &expected, equal, valid);
    let different = delete_memory_projection(&wrong_event, &expected, equal, valid);
    let corrupt = delete_memory_projection(&supplied, &expected, equal, invalid);
    assert(exact && !different && !corrupt); // checks agent_delete_memory_projection_rule with delete_settlement_client::memory_delete_publication_requires_whole_record_equality_and_valid_conversation in delete_settlement_rules::memory_delete_publication_requires_whole_record_equality_and_valid_conversation
}

/// Fixed inputs and the reached callback contracts determine one publication answer.
proof fn delete_memory_projection_has_one_answer<
    'a, T, E: Fn(&'a T, &'a T) -> bool, V: Fn(&'a T) -> bool,
>(
    observed: &'a T, expected: &'a T, equal: E, valid: V, one: bool, other: bool,
)
    requires
        equal.requires((observed, expected)), valid.requires((expected,)),
        agent_delete_one_projection_answer(observed, expected, equal, valid),
        agent_delete_memory_projection_rule(observed, expected, equal, valid, one),
        agent_delete_memory_projection_rule(observed, expected, equal, valid, other),
    ensures
        one == other,
{
}

pub fn memory_delete_witness_requires_exact_claim_log_and_removed_worktree(
    lease: &ActiveOpLease,
    later_lease: &ActiveOpLease,
    different_kind: &ActiveOpLease,
    different_phase: &ActiveOpLease,
    zero_fence: &ActiveOpLease,
    empty_key: &ActiveOpLease,
)
    requires
        lease_facts(lease) == ("delete"@, MajorOpKind::DeleteAgent, 6u64, None,
            "worker"@, 5_000i64, 45_000i64, OpExecPhase::Executing),
        lease_facts(later_lease) == ("delete"@, MajorOpKind::DeleteAgent, 6u64, None,
            "worker"@, 6_000i64, 45_000i64, OpExecPhase::Executing),
        lease_facts(different_kind) == ("delete"@, MajorOpKind::StopAgent, 6u64, None,
            "worker"@, 5_000i64, 45_000i64, OpExecPhase::Executing),
        lease_facts(different_phase) == ("delete"@, MajorOpKind::DeleteAgent, 6u64, None,
            "worker"@, 5_000i64, 45_000i64, OpExecPhase::FencingRollback),
        lease_facts(zero_fence) == ("delete"@, MajorOpKind::DeleteAgent, 0u64, None,
            "worker"@, 5_000i64, 45_000i64, OpExecPhase::Executing),
        lease_facts(empty_key) == (""@, MajorOpKind::DeleteAgent, 6u64, None,
            "worker"@, 5_000i64, 45_000i64, OpExecPhase::Executing),
{
    proof {
        reveal_strlit("delete");
        reveal_strlit("");
        reveal_strlit("published");
        reveal_strlit("other");
        reveal_strlit("agent");
        reveal_strlit("tree");
        reveal_strlit("workspace");
        reveal_strlit("sandbox");
        reveal_strlit("owner");
    }
    let parents = DeleteWitnessParents { workspace: "workspace", sandbox: "sandbox", owner: "owner" };
    let previous = DeleteWitnessAgent { status: AgentStatus::Deleting, revision: 7, worktree: "tree", parents, lease: Some(lease) };
    let terminal = DeleteWitnessAgent { status: AgentStatus::Deleted, revision: 8, worktree: "tree", parents, lease: None };
    let exact = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: previous, terminal: terminal, claim: lease, terminal_fence: 6,
    });
    let renewed = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: previous, terminal: terminal, claim: later_lease, terminal_fence: 6,
    });
    let wrong_status = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: DeleteWitnessAgent { status: AgentStatus::Stopping, ..previous }, terminal: terminal, claim: lease, terminal_fence: 6,
    });
    let absent_claim = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: DeleteWitnessAgent { lease: None, ..previous }, terminal: terminal, claim: lease, terminal_fence: 6,
    });
    let wrong_revision = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: previous, terminal: DeleteWitnessAgent { revision: 7, ..terminal }, claim: lease, terminal_fence: 6,
    });
    let wrong_tree = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: previous, terminal: DeleteWitnessAgent { worktree: "other", ..terminal }, claim: lease, terminal_fence: 6,
    });
    let wrong_workspace = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: previous, terminal: DeleteWitnessAgent { parents: DeleteWitnessParents { workspace: "other", ..parents }, ..terminal }, claim: lease, terminal_fence: 6,
    });
    let wrong_sandbox = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: previous, terminal: DeleteWitnessAgent { parents: DeleteWitnessParents { sandbox: "other", ..parents }, ..terminal }, claim: lease, terminal_fence: 6,
    });
    let wrong_owner = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: previous, terminal: DeleteWitnessAgent { parents: DeleteWitnessParents { owner: "other", ..parents }, ..terminal }, claim: lease, terminal_fence: 6,
    });
    let wrong_kind = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: DeleteWitnessAgent { lease: Some(different_kind), ..previous }, terminal: terminal, claim: different_kind, terminal_fence: 6,
    });
    let wrong_phase = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: DeleteWitnessAgent { lease: Some(different_phase), ..previous }, terminal: terminal, claim: different_phase, terminal_fence: 6,
    });
    let unfenced = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: DeleteWitnessAgent { lease: Some(zero_fence), ..previous }, terminal: terminal, claim: zero_fence, terminal_fence: 0,
    });
    let no_key = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: DeleteWitnessAgent { lease: Some(empty_key), ..previous }, terminal: terminal, claim: empty_key, terminal_fence: 6,
    });
    let wrong_fence = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: previous, terminal: terminal, claim: lease, terminal_fence: 7,
    });
    let still_deleting = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: previous, terminal: DeleteWitnessAgent { status: AgentStatus::Deleting, ..terminal }, claim: lease, terminal_fence: 6,
    });
    let terminal_lease = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous: previous, terminal: DeleteWitnessAgent { lease: Some(lease), ..terminal }, claim: lease, terminal_fence: 6,
    });
    assert(!wrong_status && !absent_claim && !wrong_revision && !wrong_tree && !wrong_workspace && !wrong_sandbox && !wrong_owner);
    assert(!wrong_kind && !wrong_phase && !unfenced && !no_key && !wrong_fence && !still_deleting && !terminal_lease);
    let log = DeleteWitnessLog { agent: "agent", sequence: 5, appended_at: "published", deleted: true };
    let exact_log = delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed: Some(log), agent: "agent", sequence: 5, deleted_at: Some("published"),
    });
    let wrong_time = delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed: Some(log), agent: "agent", sequence: 5, deleted_at: Some("other"),
    });
    let missing_log = delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed: None, agent: "agent", sequence: 5, deleted_at: Some("published"),
    });
    let wrong_agent = delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed: Some(DeleteWitnessLog { agent: "other", ..log }), agent: "agent", sequence: 5, deleted_at: Some("published"),
    });
    let wrong_sequence = delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed: Some(DeleteWitnessLog { sequence: 4, ..log }), agent: "agent", sequence: 5, deleted_at: Some("published"),
    });
    let wrong_event = delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed: Some(DeleteWitnessLog { deleted: false, ..log }), agent: "agent", sequence: 5, deleted_at: Some("published"),
    });
    let missing_time = delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed: Some(log), agent: "agent", sequence: 5, deleted_at: None,
    });
    assert(!missing_log && !wrong_agent && !wrong_sequence && !wrong_event && !missing_time);
    let removed = delete_memory_witness_evidence(DeleteWitnessCheck::Worktree {
        status: WorktreeStatus::Removed, agent: Some("agent"), expected_agent: "agent",
        parents: parents, expected_parents: parents,
    });
    let live = delete_memory_witness_evidence(DeleteWitnessCheck::Worktree {
        status: WorktreeStatus::Ready, agent: Some("agent"), expected_agent: "agent",
        parents: parents, expected_parents: parents,
    });
    let missing_binding = delete_memory_witness_evidence(DeleteWitnessCheck::Worktree {
        status: WorktreeStatus::Removed, agent: None, expected_agent: "agent",
        parents: parents, expected_parents: parents,
    });
    let wrong_binding = delete_memory_witness_evidence(DeleteWitnessCheck::Worktree {
        status: WorktreeStatus::Removed, agent: Some("other"), expected_agent: "agent",
        parents: parents, expected_parents: parents,
    });
    let foreign_workspace = delete_memory_witness_evidence(DeleteWitnessCheck::Worktree {
        status: WorktreeStatus::Removed, agent: Some("agent"), expected_agent: "agent",
        parents: DeleteWitnessParents { workspace: "other", ..parents }, expected_parents: parents,
    });
    let foreign_sandbox = delete_memory_witness_evidence(DeleteWitnessCheck::Worktree {
        status: WorktreeStatus::Removed, agent: Some("agent"), expected_agent: "agent",
        parents: DeleteWitnessParents { sandbox: "other", ..parents }, expected_parents: parents,
    });
    let foreign_owner = delete_memory_witness_evidence(DeleteWitnessCheck::Worktree {
        status: WorktreeStatus::Removed, agent: Some("agent"), expected_agent: "agent",
        parents: DeleteWitnessParents { owner: "other", ..parents }, expected_parents: parents,
    });
    assert(!missing_binding && !wrong_binding && !foreign_workspace && !foreign_sandbox && !foreign_owner);
    assert(exact && !renewed && exact_log && !wrong_time && removed && !live); // checks agent_delete_memory_witness_evidence_rule with delete_settlement_client::memory_delete_witness_requires_exact_claim_log_and_removed_worktree in delete_settlement_rules::memory_delete_witness_requires_exact_claim_log_and_removed_worktree
}

pub fn memory_records_only_the_deleting_to_deleted_witness() {
    let deleted = delete_memory_witness(AgentStatus::Deleting, AgentStatus::Deleted);
    let replay = delete_memory_witness(AgentStatus::Deleted, AgentStatus::Deleted);
    let outstanding = delete_memory_witness(AgentStatus::Deleting, AgentStatus::Deleting);
    assert(deleted && !replay && !outstanding); // checks agent_delete_memory_witness_rule with delete_settlement_client::memory_records_only_the_deleting_to_deleted_witness in delete_settlement_rules::memory_records_only_the_deleting_to_deleted_witness
}

} // verus!
