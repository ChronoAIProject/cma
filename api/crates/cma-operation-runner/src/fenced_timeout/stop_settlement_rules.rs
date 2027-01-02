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
pub struct StopSettlement<Row> {
    pub fence: StopFence,
    pub parents: Option<bool>,
    pub guarded_row: Option<Option<Row>>,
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
pub fn stop_settlement_step<Row>(facts: &StopSettlement<Row>) -> StopSettleStep {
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
    match &facts.guarded_row {
        None => return StopSettleStep::MatchRow,
        Some(None) => return StopSettleStep::Superseded,
        Some(Some(_)) => {}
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopWorktree {
    Creating,
    ReadyOrFailed,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct MemoryStop {
    pub owner: Option<bool>,
    pub owner_settled: bool,
    pub idle: Option<bool>,
    pub stopped: bool,
    pub worktree: StopWorktree,
    pub worktree_failed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryStopStep {
    SettleOwner,
    CheckIdle,
    StopAgent,
    FailWorktree,
    CheckProjection,
    Conflict,
}

// Rule — An authenticated memory Stop settles its owner turn before checking quiescence and fails only a Creating Worktree before matching the projection.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures stop_memory_step_rule(facts, step)))]
pub fn memory_stop_step(facts: &MemoryStop) -> MemoryStopStep {
    match facts.owner {
        None => return MemoryStopStep::Conflict,
        Some(true) if !facts.owner_settled => return MemoryStopStep::SettleOwner,
        Some(true) => {}
        Some(false) => {}
    }
    match facts.idle {
        None => return MemoryStopStep::CheckIdle,
        Some(false) => return MemoryStopStep::Conflict,
        Some(true) => {}
    }
    if !facts.stopped {
        return MemoryStopStep::StopAgent;
    }
    match facts.worktree {
        StopWorktree::Creating if !facts.worktree_failed => MemoryStopStep::FailWorktree,
        StopWorktree::Creating | StopWorktree::ReadyOrFailed => MemoryStopStep::CheckProjection,
        StopWorktree::Other => MemoryStopStep::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopCompanion {
    FailWorktree,
    AppendEvent,
    Superseded,
}

// Rule — A Creating Worktree must be failed before the terminal Sandbox event. Any refused Worktree write supersedes the transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures stop_companion_rule(creating, failed, step)))]
pub fn stop_companion(creating: bool, failed: Option<bool>) -> StopCompanion {
    if !creating {
        return StopCompanion::AppendEvent;
    }
    match failed {
        None => StopCompanion::FailWorktree,
        Some(true) => StopCompanion::AppendEvent,
        Some(false) => StopCompanion::Superseded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReadback<T> {
    ReadAt(T),
    Applied,
    Unconfirmed,
}

// Rule — A lost Stop commit requires its causal operation time and comparison of the exact stopped Agent after matching settlement witnesses.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires stop_readback_comparison(time, expected, observed, same),
    ensures stop_readback_rule(time, expected, observed, same, step)
))]
pub fn stop_readback<'a, T, A, F: FnOnce(&'a A, &'a A) -> bool>(
    time: Option<T>,
    expected: &'a A,
    observed: Option<Option<&'a A>>,
    same: F,
) -> StopReadback<T> {
    let Some(time) = time else {
        return StopReadback::Unconfirmed;
    };
    match observed {
        None => StopReadback::ReadAt(time),
        Some(Some(stored)) if same(stored, expected) => StopReadback::Applied,
        Some(_) => StopReadback::Unconfirmed,
    }
}
