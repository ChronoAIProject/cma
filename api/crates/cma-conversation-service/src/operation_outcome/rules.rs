//! Decide whether the reply may still settle the original durable operation.

pub use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredOutcome<'a> {
    pub sequence: u64,
    pub delivery: AgentOperationDelivery,
    pub detail: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteReply {
    Confirmed,
    Unwritten,
    Ambiguous,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    Replaced,
    AlreadyWritten,
    Recovering(Option<&'a str>),
    Unwritten(Option<&'a str>),
    ApplyReply,
}

// Rule — A reply is applied only to the same sequence. Preserve prior delivery and allow a confirmation to resolve uncertainty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durable_outcome_rule(sequence, stored, reply, result)))]
pub fn durable_outcome<'a>(sequence: u64, stored: Option<StoredOutcome<'a>>, reply: WriteReply) -> Outcome<'a> {
    let Some(record) = stored else { return Outcome::Replaced; };
    if record.sequence != sequence {
        return Outcome::Replaced;
    }
    match record.delivery {
        AgentOperationDelivery::WriteConfirmed | AgentOperationDelivery::ExecutionObserved => Outcome::AlreadyWritten,
        AgentOperationDelivery::RecoveryRequired if !matches!(reply, WriteReply::Confirmed) => Outcome::Recovering(record.detail),
        AgentOperationDelivery::PreWriteFailed => Outcome::Unwritten(record.detail),
        _ => Outcome::ApplyReply,
    }
}
