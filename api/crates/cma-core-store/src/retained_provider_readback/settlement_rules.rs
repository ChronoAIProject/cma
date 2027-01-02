//! Decide how one staged retained write and its commit are settled.

use crate::rules::retained_text;
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::Confirmed;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("settlement_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StagedWrite<T, E> {
    Commit(T),
    Abort(Result<Confirmed<T>, E>),
}

/// Rule — Only an applied write is committed. Every other result is kept and its transaction aborts.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures staged_write_rule(staged, step)))]
pub fn staged_write<T, E>(staged: Result<Confirmed<T>, E>) -> StagedWrite<T, E> {
    match staged {
        Ok(Confirmed::Applied(value)) => StagedWrite::Commit(value),
        kept => StagedWrite::Abort(kept),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StagedTerminal<T, E> {
    Commit(T),
    Abort(Result<Confirmed<()>, E>),
}

/// Rule — Commit only an applied terminal write with its actual publication data.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures staged_terminal_rule(staged, terminal, step)
))]
pub fn staged_terminal<T, E>(
    staged: Result<Confirmed<()>, E>,
    terminal: Option<T>,
) -> StagedTerminal<T, E> {
    match (staged, terminal) {
        (Ok(Confirmed::Applied(())), Some(value)) => StagedTerminal::Commit(value),
        (kept, _) => StagedTerminal::Abort(kept),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SettledCommit<E> {
    Applied,
    ReadBack(E),
    Unavailable(E),
}

/// Rule — Only an unknown commit is read back. A retry or a failure is unavailable and never becomes another send.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures settled_commit_rule(commit, settled)))]
pub fn settled_commit<E>(commit: CommitResolution<E>) -> SettledCommit<E> {
    match commit {
        CommitResolution::Committed => SettledCommit::Applied,
        CommitResolution::Unknown(error) => SettledCommit::ReadBack(error),
        CommitResolution::Retry(error) => SettledCommit::Unavailable(error),
        CommitResolution::Failed(error) => SettledCommit::Unavailable(error),
    }
}

/// Rule — Permit readback needs the exact permit and any required stop. Dispatch keeps query-only readback.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures retained_permit_commit_rule(compared, confirmed)
))]
pub fn retained_permit_commit_matches(compared: Option<(bool, Option<bool>)>) -> bool {
    match compared {
        Some((permit_matches, required_stop_matches)) => {
            permit_matches && required_stop_matches.unwrap_or(true)
        }
        None => true,
    }
}

// Rule — An unanswered commit becomes a replay of its original result only when the returned row confirms all required evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_readback_replay_rule(compared, value, original_error, result)
))]
pub fn retained_readback_replay<T, E>(
    compared: Option<(bool, Option<bool>)>,
    value: T,
    original_error: E,
) -> Result<Confirmed<T>, E> {
    match compared {
        None | Some((true, None | Some(true))) => Ok(Confirmed::Replayed(value)),
        _ => Err(original_error),
    }
}

/// The exact terminal predicate prepared by a Revive writer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveTerminalBinding<'a> {
    pub sandbox: &'a str,
    pub operation: &'a str,
    pub kind: &'a str,
    pub lease_fence: i64,
    pub receipt_fence: i64,
    pub fingerprint: &'a str,
    pub status: &'a str,
    pub phase: &'a str,
}

/// Scalar values projected from the majority postimage, with the terminal receipt's field count.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveTerminalWitness<'a> {
    pub sandbox: Option<&'a str>,
    pub operation: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub lease_fence: Option<i64>,
    pub receipt_fence: Option<i64>,
    pub fingerprint: Option<&'a str>,
    pub receipt_fields: usize,
    pub status: Option<&'a str>,
    pub record_status: Option<&'a str>,
    pub committed_phase: Option<&'a str>,
    pub lease_phase: Option<&'a str>,
}

// Rule — Confirm the exact Sandbox, lease, terminal receipt, status and phase of the original Revive write.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures revive_terminal_commit_rule(expected, stored, confirmed)
))]
pub fn revive_terminal_commit_matches(
    expected: Option<ReviveTerminalBinding<'_>>,
    stored: ReviveTerminalWitness<'_>,
) -> bool {
    let Some(expected) = expected else {
        return false;
    };
    stored.receipt_fields == 2
        && matches!(stored.lease_fence, Some(fence) if fence == expected.lease_fence)
        && matches!(stored.receipt_fence, Some(fence) if fence == expected.receipt_fence)
        && retained_text(stored.sandbox, expected.sandbox).is_ok()
        && retained_text(stored.operation, expected.operation).is_ok()
        && retained_text(stored.kind, expected.kind).is_ok()
        && retained_text(stored.fingerprint, expected.fingerprint).is_ok()
        && retained_text(stored.status, expected.status).is_ok()
        && retained_text(stored.record_status, expected.status).is_ok()
        && retained_text(stored.committed_phase, expected.phase).is_ok()
        && retained_text(stored.lease_phase, expected.phase).is_ok()
}
