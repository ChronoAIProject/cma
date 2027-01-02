//! Decide when a segmented Agent may be retired, under which fence and against which row.

use crate::agent_log_codec::turn::LogEvent;
use cma_sandbox_domain::status::AgentStatus;

pub use cma_kit_mongo::guarded::rules::{
    lease_of, retired_status, retirement_condition, retirement_fence, FenceCell, FenceRefusal,
    LeaseCell, RetirementCondition,
    RetirementFence, StoredLease,
};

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
