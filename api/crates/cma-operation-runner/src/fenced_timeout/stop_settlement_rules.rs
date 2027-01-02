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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopFence {
    Current,
    Stale,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopPublication {
    Recorded,
    MissingHistory,
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct StopSettlement {
    pub fence: StopFence,
    pub parents: Option<bool>,
    pub row_matched: Option<bool>,
    pub history: Option<StopPublication>,
    pub effect_fenced: bool,
    pub lineage_fenced: bool,
    pub keep_receipt: bool,
    pub removed: Option<StopFence>,
    pub companions: Option<StopFence>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopSettleStep {
    ReadParents,
    MatchRow,
    PublishHistory,
    FenceEffect,
    FenceLineage,
    RemoveReceipt,
    WriteCompanions,
    Stale,
    Superseded,
    SequenceConflict,
    Settled,
}

// Rule — Publish an exact Stop only under its original hierarchy and guarded Agent row. Fence the effect and lineage before the receipt and companion writes.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures stop_settlement_step_rule(facts, step)))]
pub fn stop_settlement_step(facts: &StopSettlement) -> StopSettleStep {
    match facts.fence {
        StopFence::Current => {}
        StopFence::Stale => return StopSettleStep::Stale,
        StopFence::Superseded => return StopSettleStep::Superseded,
    }
    match facts.parents {
        None => return StopSettleStep::ReadParents,
        Some(false) => return StopSettleStep::Superseded,
        Some(true) => {}
    }
    match facts.row_matched {
        None => return StopSettleStep::MatchRow,
        Some(false) => return StopSettleStep::Superseded,
        Some(true) => {}
    }
    match facts.history {
        None => return StopSettleStep::PublishHistory,
        Some(StopPublication::MissingHistory) => return StopSettleStep::SequenceConflict,
        Some(StopPublication::Conflict) => return StopSettleStep::Superseded,
        Some(StopPublication::Recorded) => {}
    }
    if !facts.effect_fenced {
        return StopSettleStep::FenceEffect;
    }
    if !facts.lineage_fenced {
        return StopSettleStep::FenceLineage;
    }
    if !facts.keep_receipt {
        match facts.removed {
            None => return StopSettleStep::RemoveReceipt,
            Some(StopFence::Stale) => return StopSettleStep::Stale,
            Some(StopFence::Superseded) => return StopSettleStep::Superseded,
            Some(StopFence::Current) => {}
        }
    }
    match facts.companions {
        None => StopSettleStep::WriteCompanions,
        Some(StopFence::Stale) => StopSettleStep::Stale,
        Some(StopFence::Superseded) => StopSettleStep::Superseded,
        Some(StopFence::Current) => StopSettleStep::Settled,
    }
}
