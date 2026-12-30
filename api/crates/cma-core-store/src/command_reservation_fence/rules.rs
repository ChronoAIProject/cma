#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LeaseField {
    Absent,
    Integer(i64),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ParentReader {
    Ordinary,
    AccessGrant,
    Corrupt,
    StaleClaim,
}

// Rule — A fenced reservation checks the persisted lease before decoding the retained parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_parent_rule(expected, field, result)))]
pub fn parent_reader(expected: Option<u64>, field: LeaseField) -> ParentReader {
    let Some(expected) = expected else {
        return ParentReader::Ordinary;
    };
    let observed = match field {
        LeaseField::Absent => 0,
        LeaseField::Integer(value) if value > 0 => value as u64,
        _ => return ParentReader::Corrupt,
    };
    if observed == expected {
        ParentReader::AccessGrant
    } else {
        ParentReader::StaleClaim
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AdmissionCaller<'a>(pub &'a str);

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredOwner<'a>(pub &'a str);

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ParentState {
    pub startup_pending: bool,
    pub is_message: bool,
    pub has_lease_fence: bool,
    pub sandbox_active: bool,
    pub operation_in_flight: bool,
    pub followup_pending: bool,
    pub agent_available: bool,
    pub has_policy: bool,
    pub schema_supported: bool,
    pub maintenance: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ParentFencePlan {
    Read,
    Write,
    RefuseRead,
    RefuseWrite,
}

// Rule — Only an ordinary owner message with stable unguarded lineage can use a read fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_fence_rule(state, caller, owner, result)))]
pub fn parent_fence(
    state: ParentState,
    caller: Option<AdmissionCaller<'_>>,
    owner: StoredOwner<'_>,
) -> ParentFencePlan {
    let must_write = state.startup_pending
        || !state.is_message
        || state.has_lease_fence
        || !state.sandbox_active
        || state.operation_in_flight
        || state.followup_pending
        || !state.agent_available
        || state.has_policy
        || !matches!(caller, Some(caller) if caller.0 == owner.0);
    match (must_write, state.schema_supported && !state.maintenance) {
        (false, true) => ParentFencePlan::Read,
        (true, true) => ParentFencePlan::Write,
        (false, false) => ParentFencePlan::RefuseRead,
        (true, false) => ParentFencePlan::RefuseWrite,
    }
}

// Rule — A guarded reservation write must match exactly one row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == reservation_match_rule(count)))]
pub fn write_matched(count: u64) -> bool {
    count == 1
}
