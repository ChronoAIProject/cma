//! Decide how one staged retained write and its commit are settled.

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
