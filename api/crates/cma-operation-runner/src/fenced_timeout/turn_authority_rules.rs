//! Exact authority selection and snapshot revalidation for a retained Turn.

use super::turn_rules::{turn_authority, AuthorityCheck, AuthorityStep, PolicyStamp};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_authority_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TurnAuthority<R, C> {
    Resource(R),
    CreditInterrupt(C),
}

// Rule — An exhausted window refuses before either authority is read. Otherwise use the actual authority alone.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires current_authority_answers(authority, remaining, resource, credit),
    ensures current_authority_rule(authority, remaining, resource, credit, expired, result)
))]
pub fn current_turn_authority<'a, R, C, E>(
    authority: &'a TurnAuthority<R, C>,
    remaining: u128,
    resource: impl FnOnce(&'a R) -> Result<(), E>,
    credit: impl FnOnce(&'a C) -> Result<(), E>,
    expired: E,
) -> Result<(), E> {
    let window = AuthorityCheck::Window {
        remaining,
        credit: matches!(authority, TurnAuthority::CreditInterrupt(_)),
    };
    match (turn_authority(window), authority) {
        (AuthorityStep::Resource, TurnAuthority::Resource(value)) => resource(value),
        (AuthorityStep::Credit, TurnAuthority::CreditInterrupt(value)) => credit(value),
        _ => Err(expired),
    }
}

// Rule — The original credit queue must have two parsed timestamps with the observation strictly before the deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires live_credit_window(now, deadline, live),
    ensures credit_turn_window_rule(now, deadline, expired, result)
))]
pub fn credit_turn_window<E>(
    now: Option<u64>,
    deadline: Option<u64>,
    live: bool,
    expired: E,
) -> Result<(), E> {
    if live {
        Ok(())
    } else {
        Err(expired)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotPolicy<'a> {
    pub sandbox: &'a str,
    pub created_at: &'a str,
    pub revision: Option<u64>,
}

// Rule — Revalidate current authority, original policy, observed then original scope, lineage and the selected credit target in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires snapshot_answers(authority, current, policy, observed, original, scope, ancestry, target),
    ensures snapshot_rule(authority, current, policy, observed, original, scope, ancestry, target, conflict, result)
))]
#[allow(clippy::too_many_arguments)]
pub fn validate_turn_snapshot<'a, 'snapshot, R, C, S, E>(
    authority: &'a TurnAuthority<R, C>,
    current: Result<(), E>,
    policy: impl FnOnce() -> (SnapshotPolicy<'snapshot>, SnapshotPolicy<'snapshot>),
    observed: impl FnOnce() -> Result<S, E>,
    original: impl FnOnce() -> Result<S, E>,
    scope: impl FnOnce(S, S) -> bool,
    ancestry: impl FnOnce() -> bool,
    target: impl FnOnce(&'a C) -> Result<(), E>,
    conflict: E,
) -> Result<(), E> {
    if let Err(error) = current {
        return Err(error);
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost read_policy = policy; }
    let stamps = policy();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(read_policy.ensures((), stamps)); }
    let (expected, current) = stamps;
    let policy = AuthorityCheck::Policy {
        original: PolicyStamp {
            sandbox: expected.sandbox,
            created_at: expected.created_at,
            revision: expected.revision.unwrap_or(0),
        },
        current: PolicyStamp {
            sandbox: current.sandbox,
            created_at: current.created_at,
            revision: current.revision.unwrap_or(0),
        },
    };
    if !matches!(turn_authority(policy), AuthorityStep::ReadScope) {
        return Err(conflict);
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(snapshot_policy_matches(stamps.0, stamps.1));
        assert(turn_observation(observed));
    }
    let observed = match observed() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(turn_observation(original)); }
    let original = match original() {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(scope_answer(scope, original, observed)); }
    let scope = AuthorityCheck::Scope { exact: scope(original, observed) };
    if !matches!(turn_authority(scope), AuthorityStep::CheckLineage) {
        return Err(conflict);
    }
    let lineage = AuthorityCheck::Lineage {
        exact: ancestry(),
        credit: matches!(authority, TurnAuthority::CreditInterrupt(_)),
    };
    match (turn_authority(lineage), authority) {
        (AuthorityStep::Accept, TurnAuthority::Resource(_)) => Ok(()),
        (AuthorityStep::Credit, TurnAuthority::CreditInterrupt(value)) => target(value),
        _ => Err(conflict),
    }
}
