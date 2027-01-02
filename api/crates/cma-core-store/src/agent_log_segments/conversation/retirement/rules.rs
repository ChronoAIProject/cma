//! Decide when a segmented Agent may be retired, under which fence and against which row.

use crate::agent_log_codec::turn::LogEvent;
use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The last log entry of the retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClosingEntry<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub event: LogEvent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetirementFacts<'a> {
    /// The Agent that is closed.
    pub agent: &'a str,
    pub entry: Option<ClosingEntry<'a>>,
    /// The last log sequence of the next Agent.
    pub head: u64,
    /// The status of the next Agent.
    pub status: AgentStatus,
    /// The next Agent still has a turn.
    pub active_turn: bool,
    /// The operation of the lease that retires it.
    pub operation: Option<&'a [u8]>,
    /// The status that the row has now.
    pub stored_status: Option<&'a str>,
}

// Rule — These are the statuses of an Agent that is retired already.
#[cfg_attr(verus_keep_ghost, verus_spec(retired => ensures retired_status_rule(status, retired)))]
pub fn retired_status(status: &str) -> bool {
    status == "retired" || status == "deleted" || status == "removed"
}

// Rule — An Agent is closed once, by a named operation, with its own deletion as the last entry and without a turn.
#[cfg_attr(verus_keep_ghost, verus_spec(closes => ensures retirement_closes_rule(facts, closes)))]
pub fn retirement_closes(facts: RetirementFacts<'_>) -> bool {
    let ends = match facts.entry {
        Some(entry) => {
            entry.agent == facts.agent
                && entry.sequence == facts.head
                && matches!(entry.event, LogEvent::Deleted)
        }
        None => false,
    };
    let named = match facts.operation {
        Some(operation) => !operation.is_empty(),
        None => false,
    };
    let open = match facts.stored_status {
        Some(status) => !retired_status(status),
        None => true,
    };
    ends && matches!(facts.status, AgentStatus::Deleted) && !facts.active_turn && named && open
}

/// The fence of a stored lease document by its BSON type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceCell {
    Missing,
    Int32(i32),
    Int64(i64),
    Other,
}

/// The stored lease column by its BSON type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaseCell {
    Missing,
    Null,
    Record(FenceCell),
    Other,
}

/// The operation lease as the Agent row has it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredLease {
    /// Missing or null.
    Absent,
    Fence(i64),
    /// A lease without an integer fence.
    Unfenced,
    /// Not a document.
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceRefusal {
    InvalidFence,
    InvalidLease,
    Exhausted,
}

/// The fence that the row must still have and the one that the retirement takes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetirementFence {
    pub current: Option<i64>,
    pub next: i64,
}

// Rule — A retirement takes the fence after the stored one. A row without a lease starts at one.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures retirement_fence_rule(stored, fence)))]
pub fn retirement_fence(stored: StoredLease) -> Result<RetirementFence, FenceRefusal> {
    match stored {
        StoredLease::Absent => Ok(RetirementFence {
            current: None,
            next: 1,
        }),
        StoredLease::Fence(fence) if fence < 0 => Err(FenceRefusal::InvalidFence),
        StoredLease::Fence(i64::MAX) => Err(FenceRefusal::Exhausted),
        StoredLease::Fence(fence) => Ok(RetirementFence {
            current: Some(fence),
            next: fence + 1,
        }),
        StoredLease::Unfenced => Err(FenceRefusal::InvalidFence),
        StoredLease::Other => Err(FenceRefusal::InvalidLease),
    }
}

/// What the Agent row must still have when the retirement is written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetirementCondition {
    pub fence: (&'static str, Option<i64>),
    /// The row must have none of these statuses.
    pub closed: (&'static str, [&'static str; 3]),
}

// Rule — The write needs the fence that was read and a row that is not retired already.
#[cfg_attr(verus_keep_ghost, verus_spec(condition => ensures retirement_condition_rule(current, condition)))]
pub fn retirement_condition(current: Option<i64>) -> RetirementCondition {
    RetirementCondition {
        fence: ("op_lease.op_fence", current),
        closed: ("status", ["retired", "deleted", "removed"]),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetirementSettlement {
    /// The caller settles the operation itself.
    Unasked,
    Observed(i64),
    /// The revision does not fit the stored integer.
    Overflow,
}

// Rule — An asked settlement records exactly the revision of the retired Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(settlement => ensures retirement_settlement_rule(asked, revision, settlement)))]
pub fn retirement_settlement(asked: bool, revision: u64) -> RetirementSettlement {
    if !asked {
        RetirementSettlement::Unasked
    } else if revision > i64::MAX as u64 {
        RetirementSettlement::Overflow
    } else {
        RetirementSettlement::Observed(revision as i64)
    }
}

/// Rule — A missing and a null lease are both absent. A lease carries its fence in either integer width and is unfenced with any other one.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures retirement_stored_lease_rule(cell, stored)))]
pub fn lease_of(cell: LeaseCell) -> StoredLease {
    match cell {
        LeaseCell::Missing | LeaseCell::Null => StoredLease::Absent,
        LeaseCell::Record(FenceCell::Int32(fence)) => StoredLease::Fence(fence as i64),
        LeaseCell::Record(FenceCell::Int64(fence)) => StoredLease::Fence(fence),
        LeaseCell::Record(FenceCell::Missing | FenceCell::Other) => StoredLease::Unfenced,
        LeaseCell::Other => StoredLease::Other,
    }
}
