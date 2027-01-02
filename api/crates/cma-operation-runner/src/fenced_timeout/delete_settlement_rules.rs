//! Apply the Delete claim to its original lease and validate memory publication.

use cma_sandbox_domain::{lease::ActiveOpLease, status::AgentStatus};

use super::delete_agent_rules::{DeleteClaimStore, DeleteCustodyAction, delete_claim_custody};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delete_settlement_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteLeaseWrite<'a> {
    Assign {
        retained: &'a ActiveOpLease,
        member: String,
        expires_ms: i64,
    },
    Replace(ActiveOpLease),
    Hold,
    Invalid,
}

// Rule — Apply the exact Delete custody decision to the retained lease. First assignment writes only the member and expiry. Established custody uses the existing renewal, reacquisition or takeover lease.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures agent_delete_lease_write_rule(store, incumbent, member@, now_ms, duration_ms, write)))]
pub fn delete_lease_write<'a>(
    store: DeleteClaimStore,
    incumbent: &'a ActiveOpLease,
    member: String,
    now_ms: i64,
    duration_ms: i64,
) -> DeleteLeaseWrite<'a> {
    let observation = incumbent.observe();
    let action = delete_claim_custody(store, &observation, member.as_str(), now_ms, duration_ms);
    let replacement = match action {
        DeleteCustodyAction::Start { expires_ms } => {
            return DeleteLeaseWrite::Assign {
                retained: incumbent,
                member,
                expires_ms,
            };
        }
        DeleteCustodyAction::Renew => incumbent.renew(now_ms),
        DeleteCustodyAction::Reacquire => incumbent.reacquire_expired(now_ms),
        DeleteCustodyAction::TakeOver => incumbent.take_over(member, now_ms),
        DeleteCustodyAction::Hold => return DeleteLeaseWrite::Hold,
        DeleteCustodyAction::Invalid => return DeleteLeaseWrite::Invalid,
    };
    match replacement {
        Some(lease) => DeleteLeaseWrite::Replace(lease),
        None => DeleteLeaseWrite::Hold,
    }
}

/// The actual receipt identities and the retained turn under the memory lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeleteMemoryReceipt<'a> {
    pub authority_fence: u64,
    pub slot: &'a str,
    pub operation: &'a str,
    pub active_turn: Option<u64>,
}

// Rule — Memory can publish only the purge receipt of the exact held fence, Agent and original operation, with no active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures agent_delete_memory_receipt_rule(receipt, fence, slot, operation, allowed)))]
pub fn delete_memory_receipt(
    receipt: DeleteMemoryReceipt<'_>,
    fence: u64,
    slot: &str,
    operation: &str,
) -> bool {
    receipt.authority_fence == fence
        && receipt.slot == slot
        && receipt.operation == operation
        && receipt.active_turn.is_none()
}

// Rule — Record a terminal Delete witness only for the transition from Deleting to Deleted.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures agent_delete_memory_witness_rule(current, next, record)))]
pub fn delete_memory_witness(current: AgentStatus, next: AgentStatus) -> bool {
    matches!(
        (current, next),
        (AgentStatus::Deleting, AgentStatus::Deleted)
    )
}
