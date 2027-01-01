//! Records retained by the Agent command worker.

use cma_types::seconds_from_rfc3339;

use crate::agent_operation_delivery::AgentOperationDelivery;
use crate::command_failure_code::CommandFailureCode;
use crate::command_ledger::CommandClaim;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_work_spec.rs");

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CommandLease {
    pub claim: CommandClaim,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CommandDispatch {
    pub claim: CommandClaim,
    pub operation_sequence: u64,
    pub turn_sequence: u64,
    pub runtime_generation: u64,
    pub fenced_at: String,
    pub delivery: AgentOperationDelivery,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CommandFailure {
    pub code: CommandFailureCode,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CommandObservation {
    pub event_cursor: u64,
    pub delivery: AgentOperationDelivery,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct DeferredCommandAttempt {
    pub dispatch: CommandDispatch,
    pub fingerprint: String,
    pub failure_cursor: u64,
    pub failed_at: String,
    pub retry_after: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CommandWorkState {
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub deferred_attempts: Vec<DeferredCommandAttempt>,
    pub lease: Option<CommandLease>,
    pub dispatch: Option<CommandDispatch>,
    pub failure: Option<CommandFailure>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub observation: Option<CommandObservation>,
}

impl CommandLease {
    // formal: core — Read both UTC seconds and check the strict lease boundary. | command_work::command_lease_live
    pub fn live_at(&self, now: &str) -> bool {
        let now = seconds_from_rfc3339(now);
        let until = seconds_from_rfc3339(&self.expires_at);
        command_lease_live(now, until)
    }
}

// Rule — A lease is live only when both times parse and the observed second precedes expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures command_lease_live_rule(now, until, live)))]
pub fn command_lease_live(now: Option<u64>, until: Option<u64>) -> bool {
    matches!((now, until), (Some(now), Some(until)) if now < until)
}
