use cma_operation_runner::fenced_timeout::{
    delete_agent_rules::DeleteClaimStore,
    delete_settlement_rules::*,
};
use cma_sandbox_domain::{
    lease::{lease_facts, ActiveOpLease, MajorOpKind},
    status::AgentStatus,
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

pub fn memory_purge_receipt_requires_the_exact_slot_key_and_fence() {
    let receipt = DeleteMemoryReceipt { authority_fence: 6, slot: "agt", operation: "original", active_turn: None };
    let allowed = delete_memory_receipt(receipt, 6, "agt", "original");
    let wrong_fence = delete_memory_receipt(DeleteMemoryReceipt { authority_fence: 5, slot: "agt", operation: "original", active_turn: None }, 6, "agt", "original");
    let wrong_slot = delete_memory_receipt(DeleteMemoryReceipt { authority_fence: 6, slot: "other", operation: "original", active_turn: None }, 6, "agt", "original");
    let wrong_key = delete_memory_receipt(DeleteMemoryReceipt { authority_fence: 6, slot: "agt", operation: "successor", active_turn: None }, 6, "agt", "original");
    let turn = delete_memory_receipt(DeleteMemoryReceipt { authority_fence: 6, slot: "agt", operation: "original", active_turn: Some(1) }, 6, "agt", "original");
    assert(allowed && !wrong_fence && !wrong_slot && !wrong_key && !turn); // checks agent_delete_memory_receipt_rule with delete_settlement_client::memory_purge_receipt_requires_the_exact_slot_key_and_fence in delete_settlement_rules::memory_purge_receipt_requires_the_exact_slot_key_and_fence
}

pub fn memory_records_only_the_deleting_to_deleted_witness() {
    let deleted = delete_memory_witness(AgentStatus::Deleting, AgentStatus::Deleted);
    let replay = delete_memory_witness(AgentStatus::Deleted, AgentStatus::Deleted);
    let outstanding = delete_memory_witness(AgentStatus::Deleting, AgentStatus::Deleting);
    assert(deleted && !replay && !outstanding); // checks agent_delete_memory_witness_rule with delete_settlement_client::memory_records_only_the_deleting_to_deleted_witness in delete_settlement_rules::memory_records_only_the_deleting_to_deleted_witness
}

} // verus!
