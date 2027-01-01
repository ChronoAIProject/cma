//! Which claimed startup is refused because its parents changed before its Agent was opened.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::agent_log_segments::startup_failure::scope_answer::rules::ScopeAnswer;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    OpExecPhase,
};

/// Only a running startup that has touched no runtime can be refused without a rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures startup_refusal_admission_rule(kind, phase, untouched, admitted),
))]
pub fn refusal_admitted(kind: MajorOpKind, phase: OpExecPhase, untouched: bool) -> bool {
    matches!(kind, MajorOpKind::StartAgent) && matches!(phase, OpExecPhase::Executing) && untouched
}

/// A renewal moves the end of a lease. Every other fact names its operation.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures startup_operation_rule(stored, claimed, same),
))]
pub fn same_operation(stored: &LeaseObservation<'_>, claimed: &LeaseObservation<'_>) -> bool {
    stored.id == claimed.id
        && stored.kind as u8 == claimed.kind as u8
        && stored.fence == claimed.fence
        && stored.origin == claimed.origin
        && stored.owner == claimed.owner
        && stored.phase as u8 == claimed.phase as u8
        && stored.deadline_ms == claimed.deadline_ms
}

/// A startup is unopened while it touched no runtime, holds the lease of its claim and its record is
/// the claimed one. The record is compared only for its own lease.
#[cfg_attr(verus_keep_ghost, verus_spec(unopened =>
    requires crate::rules::answers_one_result(same_record),
    ensures startup_unopened_rule(untouched, stored, claimed, same_record, unopened),
))]
pub fn unopened_startup<E>(
    untouched: bool,
    stored: Option<&LeaseObservation<'_>>,
    claimed: &LeaseObservation<'_>,
    same_record: impl FnOnce() -> Result<bool, E>,
) -> Result<bool, E> {
    match stored {
        Some(stored) if untouched && same_operation(stored, claimed) => same_record(),
        _ => Ok(false),
    }
}

/// The facts of a Sandbox and a Workspace that never change below a running startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentIdentity<'a, R, H> {
    pub sandbox: &'a str,
    pub sandbox_created: &'a str,
    pub sandbox_fence: Option<u64>,
    pub runtime: Option<&'a R>,
    pub generation: u64,
    pub home: &'a H,
    pub workspace: &'a str,
    pub workspace_name: &'a str,
    pub workspace_created: &'a str,
    pub workspace_fence: Option<u64>,
}

/// The parents are the claimed ones only with a runtime and with every fact unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires held.runtime matches Some(stored) ==> claimed.runtime matches Some(named)
            ==> crate::rules::answers_one_result_for(same.0, stored, named),
        crate::rules::answers_one_result_for(same.1, held.home, claimed.home),
    ensures startup_parent_identity_rule(held, claimed, same, matches),
))]
pub fn same_parents<R, H>(
    held: &ParentIdentity<'_, R, H>,
    claimed: &ParentIdentity<'_, R, H>,
    same: (impl FnOnce(&R, &R) -> bool, impl FnOnce(&H, &H) -> bool),
) -> bool {
    let named = held.sandbox == claimed.sandbox
        && held.sandbox_created == claimed.sandbox_created
        && held.sandbox_fence == claimed.sandbox_fence
        && held.generation == claimed.generation
        && held.workspace == claimed.workspace
        && held.workspace_name == claimed.workspace_name
        && held.workspace_created == claimed.workspace_created
        && held.workspace_fence == claimed.workspace_fence;
    let bound = match (held.runtime, claimed.runtime) {
        (Some(held), Some(claimed)) => (same.0)(held, claimed),
        _ => false,
    };
    named && bound && (same.1)(held.home, claimed.home)
}

/// Whose Workspace a startup found, and the commit that its Worktree was made from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Lineage<'a> {
    pub claimed_parents: bool,
    pub owner: &'a str,
    pub agent_owner: &'a str,
    pub commit: Option<&'a str>,
    pub base: &'a str,
}

/// What a startup makes of the parents that it found.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineageStep {
    /// The startup goes on.
    Keep,
    /// The parents changed between two attempts of this refusal.
    Conflict,
    Reject,
}

/// A startup is refused below a Workspace of another owner or of another commit. A repeated attempt
/// must see the parents of the first one.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires found matches Some((_, parents)) ==> refused matches Some(earlier)
            ==> crate::rules::answers_one_result_for(same, earlier, parents),
    ensures startup_found_parents_rule(found, refused, same, step),
))]
pub fn lineage_step<P>(
    found: Option<(&Lineage<'_>, &P)>,
    refused: Option<&P>,
    same: impl FnOnce(&P, &P) -> bool,
) -> LineageStep {
    if let Some((lineage, parents)) = found {
        if !lineage.claimed_parents {
            return LineageStep::Keep;
        }
        let compatible =
            lineage.base == "" || matches!(lineage.commit, Some(commit) if commit == lineage.base);
        if lineage.owner != lineage.agent_owner || !compatible {
            return match refused {
                Some(refused) if !same(refused, parents) => LineageStep::Conflict,
                _ => LineageStep::Reject,
            };
        }
    }
    match refused {
        Some(_) => LineageStep::Conflict,
        None => LineageStep::Keep,
    }
}

/// The durable first command of a startup with its hold.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartedCommand<'a, R> {
    pub receipt: Option<&'a R>,
    pub hold: Option<&'a str>,
}

/// A refused startup may fail only its own first command, and only while that command waits.
#[cfg_attr(verus_keep_ghost, verus_spec(waits =>
    requires stored.receipt matches Some(held) ==> claimed.receipt matches Some(named)
            ==> crate::rules::answers_one_result_for(same, held, named),
    ensures startup_waiting_command_rule(stored, claimed, pending, same, waits),
))]
pub fn command_waits<R>(
    stored: &StartedCommand<'_, R>,
    claimed: &StartedCommand<'_, R>,
    pending: bool,
    same: impl FnOnce(&R, &R) -> bool,
) -> bool {
    let held = match (stored.hold, claimed.hold) {
        (None, None) => true,
        (Some(stored), Some(claimed)) => stored == claimed,
        _ => false,
    };
    held && match (stored.receipt, claimed.receipt) {
        (None, None) => true,
        (Some(stored), Some(claimed)) => pending && same(stored, claimed),
        _ => false,
    }
}

/// How a refusal ends its transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RefusalEnd<E> {
    Commit,
    /// Abort. The startup goes on.
    Keep,
    /// Start again, but only after a confirmed abort.
    Repeat(E),
    /// Abort and report the error.
    Fail(E),
}

/// Only a written refusal of a current operation is committed. A write conflict may start again
/// while an attempt is left.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    requires written matches Err(error) ==> crate::rules::answers_one_result_to(conflicting, &error),
        attempt < usize::MAX,
    ensures startup_refusal_end_rule(written, conflicting, attempt, attempts, end),
))]
pub fn refusal_end<E>(
    written: Result<bool, E>,
    conflicting: impl FnOnce(&E) -> bool,
    attempt: usize,
    attempts: usize,
) -> ScopeAnswer<RefusalEnd<E>> {
    match written {
        Ok(true) => ScopeAnswer::IfCurrent {
            current: RefusalEnd::Commit,
            lapsed: RefusalEnd::Keep,
        },
        Ok(false) => ScopeAnswer::Final(RefusalEnd::Keep),
        Err(error) => {
            if attempt + 1 < attempts && conflicting(&error) {
                ScopeAnswer::Final(RefusalEnd::Repeat(error))
            } else {
                ScopeAnswer::Final(RefusalEnd::Fail(error))
            }
        }
    }
}
