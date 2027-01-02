use cma_operation_runner::fenced_timeout::{
    delete_agent_rules::DeleteClaimStore,
    delete_settlement_rules::*,
};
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
    let stale = delete_lease_write(DeleteClaimStore::Memory, lease, owner.clone(), 5_099, 5_000);
    let foreign = delete_lease_write(DeleteClaimStore::Mongo, lease, foreign_member, 5_099, 5_000);
    let renewed = delete_lease_write(DeleteClaimStore::Mongo, lease, owner, 5_099, 5_000);
    let replaced = delete_lease_write(DeleteClaimStore::Mongo, lease, replacement, 5_100, 5_000);
    assert(stale is Hold && foreign is Hold && (renewed matches DeleteLeaseWrite::Replace(next) && lease_facts(&next).2 == 1 && lease_facts(&next).6 == 45_100) && (replaced matches DeleteLeaseWrite::Replace(next) && lease_facts(&next).2 == 2 && lease_facts(&next).3 == Some(1u64) && lease_facts(&next).4 == "other"@ && lease_facts(&next).6 == 45_100)); // checks agent_delete_lease_write_rule with delete_settlement_client::claim_keeps_the_original_deadline_and_effect_fence in delete_settlement_rules::claim_keeps_the_original_deadline_and_effect_fence
}

pub fn memory_delete_claims_at_both_ready_and_lease_equality() {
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
    let exact = delete_memory_projection(&supplied, &expected,
        |actual: &(u64, u64, u64, Option<u64>), target: &(u64, u64, u64, Option<u64>)| -> (answer: bool)
            ensures answer == (actual.2 == target.2) { actual.2 == target.2 },
        |target: &(u64, u64, u64, Option<u64>)| -> (answer: bool)
            ensures answer == (target.0 == 3) { target.0 == 3 },
    );
    let different = delete_memory_projection(&wrong_event, &expected,
        |actual: &(u64, u64, u64, Option<u64>), target: &(u64, u64, u64, Option<u64>)| -> (answer: bool)
            ensures answer == (actual.2 == target.2) { actual.2 == target.2 },
        |target: &(u64, u64, u64, Option<u64>)| -> (answer: bool)
            ensures answer == (target.0 == 3) { target.0 == 3 },
    );
    let corrupt = delete_memory_projection(&supplied, &expected,
        |actual: &(u64, u64, u64, Option<u64>), target: &(u64, u64, u64, Option<u64>)| -> (answer: bool)
            ensures answer == (actual.2 == target.2) { actual.2 == target.2 },
        |target: &(u64, u64, u64, Option<u64>)| -> (answer: bool)
            ensures answer == (target.0 == 2) { target.0 == 2 },
    );
    assert(exact && !different && !corrupt); // checks agent_delete_memory_projection_rule with delete_settlement_client::memory_delete_publication_requires_whole_record_equality_and_valid_conversation in delete_settlement_rules::memory_delete_publication_requires_whole_record_equality_and_valid_conversation
}

pub fn memory_delete_witness_requires_exact_claim_log_and_removed_worktree(
    lease: &ActiveOpLease, later_lease: &ActiveOpLease,
)
    requires
        lease_facts(lease) == ("delete"@, MajorOpKind::DeleteAgent, 6u64, None,
            "worker"@, 5_000i64, 45_000i64, cma_sandbox_domain::OpExecPhase::Executing),
        lease_facts(later_lease) == ("delete"@, MajorOpKind::DeleteAgent, 6u64, None,
            "worker"@, 6_000i64, 45_000i64, cma_sandbox_domain::OpExecPhase::Executing),
{
    let parents = DeleteWitnessParents { workspace: "workspace", sandbox: "sandbox", owner: "owner" };
    let previous = DeleteWitnessAgent { status: AgentStatus::Deleting, revision: 7, worktree: "tree", parents, lease: Some(lease) };
    let terminal = DeleteWitnessAgent { status: AgentStatus::Deleted, revision: 8, worktree: "tree", parents, lease: None };
    let exact = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous, terminal, claim: lease, terminal_fence: 6,
    });
    let renewed = delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous, terminal, claim: later_lease, terminal_fence: 6,
    });
    let log = DeleteWitnessLog { agent: "agent", sequence: 5, appended_at: "published", deleted: true };
    let exact_log = delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed: Some(log), agent: "agent", sequence: 5, deleted_at: Some("published"),
    });
    let wrong_time = delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed: Some(log), agent: "agent", sequence: 5, deleted_at: Some("other"),
    });
    let removed = delete_memory_witness_evidence(DeleteWitnessCheck::Worktree {
        status: WorktreeStatus::Removed, agent: Some("agent"), expected_agent: "agent",
        parents, expected_parents: parents,
    });
    let live = delete_memory_witness_evidence(DeleteWitnessCheck::Worktree {
        status: WorktreeStatus::Ready, agent: Some("agent"), expected_agent: "agent",
        parents, expected_parents: parents,
    });
    assert(exact && !renewed && exact_log && !wrong_time && removed && !live); // checks agent_delete_memory_witness_evidence_rule with delete_settlement_client::memory_delete_witness_requires_exact_claim_log_and_removed_worktree in delete_settlement_rules::memory_delete_witness_requires_exact_claim_log_and_removed_worktree
}

pub fn memory_records_only_the_deleting_to_deleted_witness() {
    let deleted = delete_memory_witness(AgentStatus::Deleting, AgentStatus::Deleted);
    let replay = delete_memory_witness(AgentStatus::Deleted, AgentStatus::Deleted);
    let outstanding = delete_memory_witness(AgentStatus::Deleting, AgentStatus::Deleting);
    assert(deleted && !replay && !outstanding); // checks agent_delete_memory_witness_rule with delete_settlement_client::memory_records_only_the_deleting_to_deleted_witness in delete_settlement_rules::memory_records_only_the_deleting_to_deleted_witness
}

} // verus!
