//! Select the original retirement mint-guard transfer or fallback.

use cma_types::OutboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_retire_plan_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetirementPlanLink<'a> {
    pub operation: &'a str,
    pub fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum ObservedMintGuard<'a> {
    Unresolved,
    NeverReserved(Option<RetirementPlanLink<'a>>),
    RollbackActivated,
    ClearedOnSuccess,
    Transferred,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MintGuardTransferRoute {
    Fresh,
    Preserve,
    WriteSuccessor,
    MissingSuccessfulMint,
    FallBack,
    Superseded,
}

// Rule — Only the exact persisted guard phase, original mint and retirement link admit bulk transfer.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures mint_guard_transfer_route_rule(status, guard, original_mint, retirement, route)))]
pub fn mint_guard_transfer_route(
    status: OutboxStatus,
    guard: ObservedMintGuard<'_>,
    original_mint: bool,
    retirement: RetirementPlanLink<'_>,
) -> MintGuardTransferRoute {
    match (status, guard) {
        (OutboxStatus::GuardPending, ObservedMintGuard::Unresolved) => {
            MintGuardTransferRoute::Fresh
        }
        (OutboxStatus::Settled, ObservedMintGuard::NeverReserved(recorded)) if !original_mint => {
            let compatible = match recorded {
                None => true,
                Some(link) => {
                    link.operation == retirement.operation && link.fence == retirement.fence
                }
            };
            if compatible {
                MintGuardTransferRoute::Preserve
            } else {
                MintGuardTransferRoute::Superseded
            }
        }
        (
            OutboxStatus::Pending | OutboxStatus::Settled | OutboxStatus::DeadLetter,
            ObservedMintGuard::RollbackActivated,
        ) => {
            if original_mint {
                MintGuardTransferRoute::Preserve
            } else {
                MintGuardTransferRoute::Superseded
            }
        }
        (OutboxStatus::Settled, ObservedMintGuard::ClearedOnSuccess) if original_mint => {
            MintGuardTransferRoute::WriteSuccessor
        }
        (OutboxStatus::Settled, ObservedMintGuard::ClearedOnSuccess) => {
            MintGuardTransferRoute::MissingSuccessfulMint
        }
        (OutboxStatus::Settled, ObservedMintGuard::Transferred) => MintGuardTransferRoute::FallBack,
        _ => MintGuardTransferRoute::Superseded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreshGuardTransfer {
    FallBack,
    Superseded,
    Transfer,
    NeverReserved,
}

// Rule — Preemption uses the sequential path. A fresh bulk transfer must be the immediate fence successor.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures fresh_guard_transfer_rule(preempted, original_mint, write_fence, retire_fence, route)))]
pub fn fresh_guard_transfer(
    preempted: bool,
    original_mint: bool,
    write_fence: u64,
    retire_fence: u64,
) -> FreshGuardTransfer {
    if preempted {
        FreshGuardTransfer::FallBack
    } else if write_fence.checked_add(1) != Some(retire_fence) {
        FreshGuardTransfer::Superseded
    } else if original_mint {
        FreshGuardTransfer::Transfer
    } else {
        FreshGuardTransfer::NeverReserved
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetirementMintTarget<'a> {
    pub operation: &'a str,
    pub provider: &'a str,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementTargetRoute {
    Preserve,
    AlreadyGuarded,
    Conflict,
}

// Rule — Preserve other targets and consume only a target identical to the guard's original mint.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retirement_target_route_rule(key, guarded, candidate, route)))]
pub fn retirement_target_route(
    key: &str,
    guarded: Option<RetirementMintTarget<'_>>,
    candidate: Option<RetirementMintTarget<'_>>,
) -> RetirementTargetRoute {
    let Some(candidate) = candidate else {
        return RetirementTargetRoute::Preserve;
    };
    if candidate.operation != key {
        return RetirementTargetRoute::Preserve;
    }
    match guarded {
        Some(original)
            if original.operation == candidate.operation
                && original.provider == candidate.provider
                && original.digest == candidate.digest =>
        {
            RetirementTargetRoute::AlreadyGuarded
        }
        _ => RetirementTargetRoute::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingRetirementPlan {
    Empty,
    Validate,
    FallBack,
}

// Rule — An empty batch without a seal completes before checking prefetched custody data.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures pending_retirement_plan_rule(count, seal, parent, known, route)))]
pub fn pending_retirement_plan(
    count: usize,
    seal: bool,
    parent: bool,
    known: bool,
) -> PendingRetirementPlan {
    if count == 0 && !seal {
        PendingRetirementPlan::Empty
    } else if parent && known {
        PendingRetirementPlan::Validate
    } else {
        PendingRetirementPlan::FallBack
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementResourceKind {
    Sandbox,
    Workspace,
    Agent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetirementOriginIdentity<'a> {
    pub kind: RetirementResourceKind,
    pub resource: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementParentScope {
    InvalidResource,
    Superseded,
    Current,
}

// Rule — A prefetched parent must belong to the exact Sandbox resource before lease validation.
#[cfg_attr(verus_keep_ghost, verus_spec(scope => ensures retirement_parent_scope_rule(origin, parent, scope)))]
pub fn retirement_parent_scope(
    origin: RetirementOriginIdentity<'_>,
    parent: Option<&str>,
) -> RetirementParentScope {
    if !matches!(origin.kind, RetirementResourceKind::Sandbox) {
        RetirementParentScope::InvalidResource
    } else if parent != Some(origin.resource) {
        RetirementParentScope::Superseded
    } else {
        RetirementParentScope::Current
    }
}

// Rule — The guard and retirement must retain resource, owner and Sandbox and advance a released owner-slot fence.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures retirement_guard_lineage_rule(source, retirement, write, admitted_fence, owner_slot_released, admitted)))]
pub fn retirement_guard_lineage(
    source: RetirementOriginIdentity<'_>,
    retirement: RetirementOriginIdentity<'_>,
    write: u64,
    admitted_fence: u64,
    owner_slot_released: Option<bool>,
) -> bool {
    let kind = match (source.kind, retirement.kind) {
        (RetirementResourceKind::Sandbox, RetirementResourceKind::Sandbox)
        | (RetirementResourceKind::Workspace, RetirementResourceKind::Workspace)
        | (RetirementResourceKind::Agent, RetirementResourceKind::Agent) => true,
        _ => false,
    };
    crate::outbox_debt_rules::linked_guard_scope(
        kind && source.resource == retirement.resource,
        source.owner == retirement.owner,
        source.sandbox == retirement.sandbox,
        write,
        admitted_fence,
    ) && owner_slot_released == Some(true)
}

// Rule — A present seal is consumed by the first credential intent and retained for any other intent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_seal_selection_rule(kind, seal, result)))]
pub fn retirement_seal_selection<S>(
    kind: cma_types::CompensationDebtKind,
    seal: Option<S>,
) -> (Option<S>, Option<S>) {
    if matches!(kind, cma_types::CompensationDebtKind::CredentialRevoke) {
        (seal, None)
    } else {
        (None, seal)
    }
}

// Rule — A prefetched or already planned key falls back before making a duplicate insertion.
#[cfg_attr(verus_keep_ghost, verus_spec(conflict => ensures retirement_key_conflict_rule(known, planned, conflict)))]
pub fn retirement_key_conflict(known: bool, planned: bool) -> bool {
    known || planned
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetirementSuccessorWrite {
    Write,
    Keep,
    Conflict,
}

// Rule — Write a missing successor, keep the identical marker and refuse a different one.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retirement_successor_write_rule(observed, route)))]
pub fn retirement_successor_write(observed: Option<bool>) -> RetirementSuccessorWrite {
    match observed {
        None => RetirementSuccessorWrite::Write,
        Some(true) => RetirementSuccessorWrite::Keep,
        Some(false) => RetirementSuccessorWrite::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetireGuardInsert {
    None,
    Insert,
    FallBack,
}

// Rule — A successor is created only for nonempty targets and no known debt at its exact key.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retire_guard_insert_rule(targets, known, route)))]
pub fn retire_guard_insert(targets: usize, known: bool) -> RetireGuardInsert {
    if targets == 0 {
        RetireGuardInsert::None
    } else if known {
        RetireGuardInsert::FallBack
    } else {
        RetireGuardInsert::Insert
    }
}

// Rule — Record a successful guard link before a successor insert and resolve a fresh guard after that insert.
#[cfg_attr(verus_keep_ghost, verus_spec(writes => ensures retirement_guard_write_order_rule(link, insert, resolution, writes)))]
pub fn retirement_guard_write_order<W>(
    link: Option<W>,
    insert: Option<W>,
    resolution: Option<W>,
) -> Vec<W> {
    let mut writes = Vec::with_capacity(2);
    if let Some(link) = link {
        writes.push(link);
    }
    if let Some(insert) = insert {
        writes.push(insert);
    }
    if let Some(resolution) = resolution {
        writes.push(resolution);
    }
    writes
}

// Rule — Bulk guard transfer can use only all three original prefetched inputs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_prefetched_guard_rule(parent, guard, keys, result)))]
pub fn retirement_prefetched_guard<P, G, K>(
    parent: Option<P>,
    guard: Option<G>,
    keys: Option<K>,
) -> Option<(P, G, K)> {
    Some((parent?, guard?, keys?))
}

// Rule — A pending batch can be used only when no credential seal was left unused.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_finished_batch_rule(unused_seal, writes, plan)))]
pub fn retirement_finished_batch<W>(unused_seal: bool, writes: Vec<W>) -> Option<Vec<W>> {
    if unused_seal {
        None
    } else {
        Some(writes)
    }
}
