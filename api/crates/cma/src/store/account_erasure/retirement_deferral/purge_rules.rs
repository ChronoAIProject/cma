//! Select prerequisite reads and compare the retained retirement deadline.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("purge_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PurgeNext {
    ReadCredentials,
    Qualify,
    Block,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures erasure_purge_next_rule(sealed, credentials_required, action),
))]
pub fn purge_next(sealed: bool, credentials_required: Option<bool>) -> PurgeNext {
    if sealed {
        return PurgeNext::Qualify;
    }
    match credentials_required {
        None => PurgeNext::ReadCredentials,
        Some(false) => PurgeNext::Qualify,
        Some(true) => PurgeNext::Block,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(due =>
    ensures erasure_purge_deadline_rule(deadline, now, due),
))]
pub fn purge_deadline_due(deadline: Option<i64>, now: Option<i64>) -> bool {
    matches!((deadline, now), (Some(deadline), Some(now)) if deadline <= now)
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures erasure_purge_admission_rule(expected, revision, retired, debts_clear, due, admitted),
))]
pub fn purge_is_admitted(
    expected: u64,
    revision: u64,
    retired: bool,
    debts_clear: bool,
    due: bool,
) -> bool {
    expected == revision && retired && debts_clear && due
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurgeOutcome {
    Purged,
    Deferred,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UnknownPurgeAction {
    ReadSandbox,
    Confirmed,
    Unresolved,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures erasure_unknown_purge_rule(outcome, present, action),
))]
pub fn unknown_purge_action(outcome: PurgeOutcome, present: Option<bool>) -> UnknownPurgeAction {
    match (outcome, present) {
        (PurgeOutcome::Purged, None) => UnknownPurgeAction::ReadSandbox,
        (PurgeOutcome::Purged, Some(false)) => UnknownPurgeAction::Confirmed,
        _ => UnknownPurgeAction::Unresolved,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(claim =>
    ensures erasure_retired_purge_claim_rule(retired, owner, expected_owner, lease_matches, retire_kind, deadline, claim),
))]
pub fn retired_claim_deadline<'a>(
    retired: bool,
    owner: &str,
    expected_owner: &str,
    lease_matches: bool,
    retire_kind: bool,
    deadline: Option<&'a str>,
) -> Option<&'a str> {
    if retired && owner == expected_owner && lease_matches && retire_kind {
        deadline
    } else {
        None
    }
}
