//! Terminal Stop history and receipt custody.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stop_settlement_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopHistory {
    RevisionConflict,
    SequenceConflict,
    Stopped { revision: u64, sequence: u64 },
}

// Rule — Publish one Stopped entry, with revision exhaustion taking precedence over sequence exhaustion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_history_result(revision, sequence, result)))]
pub fn stop_history(revision: u64, sequence: u64) -> StopHistory {
    let Some(revision) = revision.checked_add(1) else {
        return StopHistory::RevisionConflict;
    };
    let Some(sequence) = sequence.checked_add(1) else {
        return StopHistory::SequenceConflict;
    };
    StopHistory::Stopped { revision, sequence }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Owner,
    BindingRetired,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReceiptPlan {
    Refuse,
    KeepOwnerAcknowledgement,
    RemoveOwnerAcknowledgement,
}

// Rule — Only Owner or BindingRetired can close the scoped Stop. Preserve the acknowledgement only for an owner's retained conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures stop_receipt_plan_result(reason, conversation, plan)
))]
pub fn stop_receipt_plan(
    reason: Option<StopReason>,
    conversation: Option<&str>,
) -> StopReceiptPlan {
    match reason {
        Some(StopReason::Owner) if conversation.is_some() => {
            StopReceiptPlan::KeepOwnerAcknowledgement
        }
        Some(StopReason::Owner | StopReason::BindingRetired) => {
            StopReceiptPlan::RemoveOwnerAcknowledgement
        }
        _ => StopReceiptPlan::Refuse,
    }
}

// Rule — A receipt authenticates this Stop only when its exact action and slot are empty under the current fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stop_slot_result(agent, effect, fence, slot, action, authority, live_processes, result)
))]
pub fn stop_slot(
    agent: &str,
    effect: &str,
    fence: u64,
    slot: &str,
    action: &str,
    authority: u64,
    live_processes: u32,
) -> bool {
    authority == fence && slot == agent && action == effect && live_processes == 0
}
