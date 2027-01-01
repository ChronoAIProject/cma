//! Select the terminal operation for a checked owner settlement.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("settlement_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    Ready,
    Deferred,
    Blocked,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SettlementPlan<E> {
    Commit { settled: bool },
    Abort { result: Result<bool, E> },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures erasure_settlement_plan_rule(outcome, plan),
))]
pub fn settlement_plan<E>(outcome: Result<Removal, E>) -> SettlementPlan<E> {
    match outcome {
        Ok(Removal::Ready) => SettlementPlan::Commit { settled: true },
        Ok(Removal::Deferred) => SettlementPlan::Commit { settled: false },
        Ok(Removal::Blocked) => SettlementPlan::Abort { result: Ok(false) },
        Err(error) => SettlementPlan::Abort { result: Err(error) },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnerSettlementNext {
    ReadSandbox,
    Finish(Removal),
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_owner_settlement_next_rule(debts_closed, observed, unread, next),
))]
pub fn owner_settlement_next(
    debts_closed: bool,
    observed: Option<Removal>,
    unread: usize,
) -> OwnerSettlementNext {
    if !debts_closed {
        return OwnerSettlementNext::Finish(Removal::Blocked);
    }
    if let Some(outcome @ (Removal::Blocked | Removal::Deferred)) = observed {
        return OwnerSettlementNext::Finish(outcome);
    }
    if unread == 0 {
        OwnerSettlementNext::Finish(Removal::Ready)
    } else {
        OwnerSettlementNext::ReadSandbox
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures erasure_confirm_debt_removal_rule(expected, deleted, confirmed),
))]
pub fn confirm_debt_removal(expected: u64, deleted: u64) -> Option<u64> {
    if expected == deleted {
        Some(deleted)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementCredentialWork {
    LateKey { scheduled: bool },
    Supplements { settled: Option<bool> },
}

/// A newly scheduled late key defers removal until its debt settles.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures erasure_retirement_credential_outcome_rule(work, outcome),
))]
pub fn retirement_credential_outcome(work: RetirementCredentialWork) -> Removal {
    match work {
        RetirementCredentialWork::LateKey { scheduled: true } => Removal::Deferred,
        RetirementCredentialWork::Supplements {
            settled: None | Some(true),
        } => Removal::Ready,
        RetirementCredentialWork::LateKey { scheduled: false }
        | RetirementCredentialWork::Supplements {
            settled: Some(false),
        } => Removal::Blocked,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DebtRemovalEnd<E> {
    Commit(u64),
    Abort(Result<Option<u64>, E>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures erasure_debt_removal_end_rule(result, end),
))]
pub fn debt_removal_end<E>(result: Result<Option<u64>, E>) -> DebtRemovalEnd<E> {
    match result {
        Ok(Some(count)) => DebtRemovalEnd::Commit(count),
        Ok(None) => DebtRemovalEnd::Abort(Ok(None)),
        Err(error) => DebtRemovalEnd::Abort(Err(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DebtPageAfterRead {
    Empty,
    ReadLinked,
    CheckParents,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_debt_page_after_read_rule(identities, unread_linked, next),
))]
pub fn debt_page_after_read(identities: usize, unread_linked: usize) -> DebtPageAfterRead {
    if identities == 0 {
        DebtPageAfterRead::Empty
    } else if unread_linked > 0 {
        DebtPageAfterRead::ReadLinked
    } else {
        DebtPageAfterRead::CheckParents
    }
}
