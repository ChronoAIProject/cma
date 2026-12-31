//! Decide whether the reply may still settle the original durable operation.

pub use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriterInput {
    Configure,
    RefreshContext,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DispatchWriter<C, T> {
    Funded,
    ManagedContext,
    Settings,
    Command(C),
    Trigger(T),
    Default,
}

// Rule — Funding takes precedence. Dedicated input guards come before scoped authorities, and command authority comes before Trigger authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_writer_rule(input, funded, command, trigger, result)))]
pub fn dispatch_writer<C, T>(
    input: WriterInput,
    funded: bool,
    command: Option<C>,
    trigger: Option<T>,
) -> DispatchWriter<C, T> {
    if funded {
        return DispatchWriter::Funded;
    }
    match input {
        WriterInput::RefreshContext => DispatchWriter::ManagedContext,
        WriterInput::Configure => DispatchWriter::Settings,
        WriterInput::Other => match (command, trigger) {
            (Some(authority), _) => DispatchWriter::Command(authority),
            (None, Some(authority)) => DispatchWriter::Trigger(authority),
            (None, None) => DispatchWriter::Default,
        },
    }
}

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
