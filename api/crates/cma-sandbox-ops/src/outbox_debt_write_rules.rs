//! Decide how a cleanup debt is stored, resolved and handed to a retirement.

use cma_types::OutboxStatus;

use crate::outbox_retire_plan_rules::RetirementResourceKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_debt_write_rules_spec.rs");

// Rule — A lease qualifies only with one of the texts that its step allows.
#[cfg_attr(verus_keep_ghost, verus_spec(listed => ensures debt_lease_text_rule(allowed@, stored, listed)))]
pub fn debt_lease_text(allowed: &[&str], stored: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= allowed.len(),
        forall|i: int| 0 <= i < index ==> (#[trigger] allowed@[i])@ != stored@,
        decreases allowed.len() - index,
    ))]
    while index < allowed.len() {
        if allowed[index] == stored {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DebtParentRead {
    Itself,
    Sandbox,
    Foreign,
}

// Rule — A Workspace or an Agent must name the Sandbox of its debt, and that Sandbox is then read as well.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures debt_parent_read_rule(kind, stored, sandbox, read)))]
pub fn debt_parent_read(
    kind: RetirementResourceKind,
    stored: Option<&str>,
    sandbox: &str,
) -> DebtParentRead {
    if matches!(kind, RetirementResourceKind::Sandbox) {
        return DebtParentRead::Itself;
    }
    match stored {
        Some(stored) if stored == sandbox => DebtParentRead::Sandbox,
        _ => DebtParentRead::Foreign,
    }
}

// Rule — An earlier row is looked for unless the caller's complete key list lacks the key.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures debt_row_lookup_rule(listed, read)))]
pub fn debt_row_lookup(listed: Option<bool>) -> bool {
    !matches!(listed, Some(false))
}

// Rule — A guard stands when it was inserted now or is still open.
#[cfg_attr(verus_keep_ghost, verus_spec(stands => ensures guard_debt_stands_rule(existing, stands)))]
pub fn guard_debt_stands(existing: Option<OutboxStatus>) -> bool {
    matches!(existing, None | Some(OutboxStatus::GuardPending))
}

// Rule — A payable debt never takes the place of an open guard.
#[cfg_attr(verus_keep_ghost, verus_spec(stands => ensures payable_debt_stands_rule(existing, stands)))]
pub fn payable_debt_stands(existing: Option<OutboxStatus>) -> bool {
    !matches!(existing, Some(OutboxStatus::GuardPending))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuardResolutionWrite {
    Write(OutboxStatus),
    Kept,
    Superseded,
}

// Rule — An open guard is resolved once. A repeat must carry the same resolution in a phase that it leads to.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures guard_resolution_write_rule(recorded, current, due_at_ms, write)))]
pub fn guard_resolution_write(
    recorded: Option<bool>,
    current: OutboxStatus,
    due_at_ms: Option<i64>,
) -> GuardResolutionWrite {
    match recorded {
        None => {
            if !matches!(current, OutboxStatus::GuardPending) {
                GuardResolutionWrite::Superseded
            } else if due_at_ms.is_some() {
                GuardResolutionWrite::Write(OutboxStatus::Pending)
            } else {
                GuardResolutionWrite::Write(OutboxStatus::Settled)
            }
        }
        Some(false) => GuardResolutionWrite::Superseded,
        Some(true) => match (due_at_ms, current) {
            (Some(_), OutboxStatus::GuardPending) => GuardResolutionWrite::Superseded,
            (Some(_), _) => GuardResolutionWrite::Kept,
            (None, OutboxStatus::Settled) => GuardResolutionWrite::Kept,
            (None, _) => GuardResolutionWrite::Superseded,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MintDispatch {
    Reserve,
    Existing,
    Conflict,
    Superseded,
}

// Rule — An open guard reserves one dispatch. The same request is recognized, a different one refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(dispatch => ensures mint_dispatch_rule(current, recorded, dispatch)))]
pub fn mint_dispatch(current: OutboxStatus, recorded: Option<bool>) -> MintDispatch {
    if !matches!(current, OutboxStatus::GuardPending) {
        return MintDispatch::Superseded;
    }
    match recorded {
        None => MintDispatch::Reserve,
        Some(true) => MintDispatch::Existing,
        Some(false) => MintDispatch::Conflict,
    }
}

// Rule — A dispatch needs half a lease, because a takeover cannot send it again.
#[cfg_attr(verus_keep_ghost, verus_spec(left => ensures dispatch_time_left_rule(lease_ms, left)))]
pub fn dispatch_time_left(lease_ms: i64) -> i64 {
    if lease_ms <= 0 {
        return 0;
    }
    lease_ms / 2
}

// Rule — Success clears a guard only with the exact request that the guard recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(clears => ensures mint_clears_guard_rule(recorded, clears)))]
pub fn mint_clears_guard(recorded: Option<bool>) -> bool {
    matches!(recorded, Some(true))
}

// Rule — A rollback may act on a guard only after the owner slot is recorded as released.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures rollback_slot_released_rule(released, ready)))]
pub fn rollback_slot_released(released: Option<bool>) -> bool {
    matches!(released, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RollbackGuard {
    Activate { due_at_ms: i64 },
    NeverDispatched,
}

// Rule — A rollback revokes a recorded request at once and closes a guard that never had one.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures rollback_guard_rule(recorded, now_ms, guard)))]
pub fn rollback_guard(recorded: bool, now_ms: i64) -> RollbackGuard {
    if recorded {
        RollbackGuard::Activate { due_at_ms: now_ms }
    } else {
        RollbackGuard::NeverDispatched
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreemptionProof {
    Direct,
    Stored,
    Superseded,
}

// Rule — A retirement follows the guard's fence directly, or it must prove every fence in between.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures preemption_proof_rule(recorded, write_fence, retire_fence, proved)))]
pub fn preemption_proof(recorded: bool, write_fence: u64, retire_fence: u64) -> PreemptionProof {
    if recorded {
        PreemptionProof::Stored
    } else if write_fence.checked_add(1) == Some(retire_fence) {
        PreemptionProof::Direct
    } else {
        PreemptionProof::Superseded
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuardHandover<M> {
    Transfer(M),
    NeverDispatched,
}

// Rule — A retirement takes over a recorded request and closes a guard that never had one.
#[cfg_attr(verus_keep_ghost, verus_spec(handover => ensures guard_handover_rule(recorded, handover)))]
pub fn guard_handover<M>(recorded: Option<M>) -> GuardHandover<M> {
    match recorded {
        Some(mint) => GuardHandover::Transfer(mint),
        None => GuardHandover::NeverDispatched,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HomeAllocationRecord {
    PreparedHome,
    OwnSandbox,
}

// Rule — Only the pool's own account keeps its Home in a prepared reservation. Every other owner has a Sandbox row.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures home_allocation_record_rule(owner, pool, record)))]
pub fn home_allocation_record(owner: &str, pool: &str) -> HomeAllocationRecord {
    if owner == pool {
        HomeAllocationRecord::PreparedHome
    } else {
        HomeAllocationRecord::OwnSandbox
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DebtBatch {
    Empty,
    Together,
    EachAlone,
}

// Rule — Without a debt and without a seal nothing is stored. Several debts are first tried as one insert when the stored keys are listed.
#[cfg_attr(verus_keep_ghost, verus_spec(batch => ensures debt_batch_rule(debts, sealed, listed, batch)))]
pub fn debt_batch(debts: usize, sealed: bool, listed: bool) -> DebtBatch {
    if debts == 0 && !sealed {
        DebtBatch::Empty
    } else if debts > 1 && listed {
        DebtBatch::Together
    } else {
        DebtBatch::EachAlone
    }
}

// Rule — Only a bulk candidate whose every key was checked and found new goes into one insert.
#[cfg_attr(verus_keep_ghost, verus_spec(together => ensures debt_batch_together_rule(batch, debts, conflicts@, together)))]
pub fn debt_batch_together(batch: DebtBatch, debts: usize, conflicts: &[bool]) -> bool {
    if !matches!(batch, DebtBatch::Together) || conflicts.len() != debts {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= conflicts.len(),
        forall|i: int| 0 <= i < index ==> !(#[trigger] conflicts@[i]),
        decreases conflicts.len() - index,
    ))]
    while index < conflicts.len() {
        if conflicts[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CredentialSealWrite {
    Write,
    Kept,
    Conflict,
}

// Rule — A credential debt is sealed once. A repeat must carry the same authority.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures credential_seal_write_rule(stored, write)))]
pub fn credential_seal_write(stored: Option<bool>) -> CredentialSealWrite {
    match stored {
        None => CredentialSealWrite::Write,
        Some(true) => CredentialSealWrite::Kept,
        Some(false) => CredentialSealWrite::Conflict,
    }
}
