//! Rules for committing a claimed debt together with its local custody.

use cma_types::{CompensationDebtKind, OutboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_custody_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustodyWriteRoute {
    Ordinary,
    CallerTransaction,
    StartCustody,
}

// Rule — Only settled Home or credential debts need an independent custody transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures custody_write_route_rule(status, kind, caller_tx, route)))]
pub fn custody_write_route(
    status: OutboxStatus,
    kind: Option<&str>,
    caller_tx: bool,
) -> CustodyWriteRoute {
    let custody = match kind {
        Some(kind) => kind == "credential_revoke" || kind == "home_storage_release",
        None => false,
    };
    if !matches!(status, OutboxStatus::Settled) || !custody {
        CustodyWriteRoute::Ordinary
    } else if caller_tx {
        CustodyWriteRoute::CallerTransaction
    } else {
        CustodyWriteRoute::StartCustody
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CustodyParentEffect {
    Home,
    Credential,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CustodyInvalidPayload {
    Home,
    Credential,
}

// Rule — A changed payload refuses before the Home or credential parent effect.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures custody_parent_effect_rule(kind, invalid, route)))]
pub fn custody_parent_effect(
    kind: CompensationDebtKind,
    invalid: bool,
) -> Result<CustodyParentEffect, CustodyInvalidPayload> {
    match (
        matches!(kind, CompensationDebtKind::HomeStorageRelease),
        invalid,
    ) {
        (true, true) => Err(CustodyInvalidPayload::Home),
        (true, false) => Ok(CustodyParentEffect::Home),
        (false, true) => Err(CustodyInvalidPayload::Credential),
        (false, false) => Ok(CustodyParentEffect::Credential),
    }
}

// Rule — Only one matched write confirms that the claim or parent is still current.
#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures custody_write_matched_rule(count, applied)))]
pub fn custody_write_matched(count: u64) -> bool {
    count == 1
}

// Rule — An attempt can be retried only if at least one attempt remains in the original budget.
#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures custody_attempt_left_rule(attempt, budget, retry)))]
pub fn custody_attempt_left(attempt: usize, budget: usize) -> bool {
    attempt.saturating_add(1) < budget
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum CustodyCommit<E> {
    Confirmed,
    Retry(E),
    Unknown(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum CustodyCommitRoute<E> {
    Applied,
    Retry,
    ReadBack(E),
    Fail(E),
}

// Rule — Read back an unknown commit, retry only a retryable commit within budget, and preserve the original errors.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures custody_commit_route_rule(commit, retry, route)))]
pub fn custody_commit_route<E>(commit: CustodyCommit<E>, retry: bool) -> CustodyCommitRoute<E> {
    match commit {
        CustodyCommit::Confirmed => CustodyCommitRoute::Applied,
        CustodyCommit::Retry(_) if retry => CustodyCommitRoute::Retry,
        CustodyCommit::Unknown(error) => CustodyCommitRoute::ReadBack(error),
        CustodyCommit::Retry(error) | CustodyCommit::Failed(error) => {
            CustodyCommitRoute::Fail(error)
        }
    }
}

// Rule — Failed readback of an unknown commit returns that original commit error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_exact_readback_rule(found, error, result)))]
pub fn custody_exact_readback<E>(found: bool, error: E) -> Result<(), E> {
    if found {
        Ok(())
    } else {
        Err(error)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum CustodyStageAbort<E> {
    NotCurrent,
    Superseded,
    Transient(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum CustodyAbortRoute<E> {
    Superseded,
    Retry,
    Fail(E),
}

// Rule — A superseded stage returns supersession. A confirmed transient body error retries only within budget.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures custody_abort_route_rule(staged, retry, route)))]
pub fn custody_abort_route<E>(staged: CustodyStageAbort<E>, retry: bool) -> CustodyAbortRoute<E> {
    match staged {
        CustodyStageAbort::NotCurrent | CustodyStageAbort::Superseded => {
            CustodyAbortRoute::Superseded
        }
        CustodyStageAbort::Transient(_) if retry => CustodyAbortRoute::Retry,
        CustodyStageAbort::Transient(error) | CustodyStageAbort::Failed(error) => {
            CustodyAbortRoute::Fail(error)
        }
    }
}

// Rule — Each of the two existing persisted authority fields independently establishes credential lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(lineage => ensures custody_lineage_rule(issuance, supplement, lineage)))]
pub fn custody_lineage(issuance: bool, supplement: bool) -> bool {
    issuance || supplement
}

// Rule — A stored supplement without authorization from its parent's original seal is unlinked.
#[cfg_attr(verus_keep_ghost, verus_spec(unlinked => ensures custody_supplement_unlinked_rule(authorized, unlinked)))]
pub fn custody_supplement_unlinked(authorized: bool) -> bool {
    !authorized
}
