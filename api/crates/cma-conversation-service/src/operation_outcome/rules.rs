//! Decide whether the reply may still settle the original durable operation.

pub use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_FAILURE_DETAIL_BYTES: usize = 4 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettlementOrigin {
    Operation,
    FirstMessage,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ObservedSettlementError<E> {
    MissingOrCorrupt(E),
    LogCapacity(E),
    Other(E),
}

// Rule — Both paths keep missing and corrupt errors. Only ordinary settlement keeps the log-capacity error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settlement_error_route_rule(origin, observed, result)))]
pub fn settlement_error_route<E>(
    origin: SettlementOrigin,
    observed: ObservedSettlementError<E>,
) -> Result<E, E> {
    match observed {
        ObservedSettlementError::MissingOrCorrupt(error) => Ok(error),
        ObservedSettlementError::LogCapacity(error)
            if matches!(origin, SettlementOrigin::Operation) =>
        {
            Ok(error)
        }
        ObservedSettlementError::LogCapacity(error) | ObservedSettlementError::Other(error) => {
            Err(error)
        }
    }
}

// Rule — Retain the longest UTF-8 prefix of the original detail within 4096 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_failure_detail_rule(detail, result)))]
pub fn operation_failure_detail(detail: &str) -> String {
    let bytes = detail.as_bytes();
    if bytes.len() <= MAX_FAILURE_DETAIL_BYTES {
        return detail.to_owned();
    }
    let mut end = MAX_FAILURE_DETAIL_BYTES;
    // On UTF-8 input, each 0x80..0xc0 byte lies inside a character.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= MAX_FAILURE_DETAIL_BYTES < bytes.len(),
            forall|index: int| end < index <= MAX_FAILURE_DETAIL_BYTES
                ==> 128 <= #[trigger] bytes@[index] < 192,
        decreases end,
    ))]
    while end > 0 && (128..192).contains(&bytes[end]) {
        end -= 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        encode_utf8_valid_utf8(detail@);
        is_char_boundary_start_end_of_seq(bytes@);
        is_char_boundary_iff_not_is_continuation_byte(bytes@, end as int);
    }
    detail.split_at(end).0.to_owned()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchCompletion {
    Complete,
    DeliveryAmbiguous,
    OutcomeUnavailable,
    Failed,
}

// Rule — Reconnect only when the original writer's delivery or durable outcome remains uncertain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconnect_after_dispatch_rule(completion, result)))]
pub fn reconnect_after_dispatch(completion: DispatchCompletion) -> bool {
    matches!(
        completion,
        DispatchCompletion::DeliveryAmbiguous | DispatchCompletion::OutcomeUnavailable
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriterInput {
    Configure,
    RefreshContext,
    Other,
}

// Rule — Keep the actual writer for settings and managed context writes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retain_reconnect_writer_rule(input, result)))]
pub fn retain_reconnect_writer(input: WriterInput) -> bool {
    matches!(input, WriterInput::Configure | WriterInput::RefreshContext)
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettlementIntent {
    Settings,
    ManagedContext(u64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SendClassification<D> {
    SourceDeferred(D),
    Rejected(D),
    PreWrite(D),
    Confirmed,
    Ambiguous(D),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RuntimeRefusal<D> {
    ResolveFunded(D),
    PreWrite(D),
}

// Rule — A runtime refusal needs reconciliation only for an operation carrying funding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_refusal_rule(funded, detail, result)))]
pub fn runtime_refusal<D>(funded: bool, detail: D) -> RuntimeRefusal<D> {
    if funded {
        RuntimeRefusal::ResolveFunded(detail)
    } else {
        RuntimeRefusal::PreWrite(detail)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdapterReply<D, E> {
    Unsupported(D),
    AuthorityUnavailable(D),
    PreWrite(E),
    Confirmed,
    Ambiguous(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SendDetail<D, E> {
    Message(D),
    Unsupported(D),
    Adapter(E),
}

// Rule — Refuse unsupported settings operations explicitly and preserve each adapter error and confirmed write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures classify_adapter_reply_rule(input, reply, result)))]
pub fn classify_adapter_reply<D, E>(
    input: WriterInput,
    reply: AdapterReply<D, E>,
) -> SendClassification<SendDetail<D, E>> {
    match reply {
        AdapterReply::Unsupported(detail)
            if matches!(input, WriterInput::Configure | WriterInput::RefreshContext) =>
        {
            SendClassification::Rejected(SendDetail::Message(detail))
        }
        AdapterReply::Unsupported(detail) => {
            SendClassification::PreWrite(SendDetail::Unsupported(detail))
        }
        AdapterReply::AuthorityUnavailable(detail) => {
            SendClassification::SourceDeferred(SendDetail::Message(detail))
        }
        AdapterReply::PreWrite(error) => SendClassification::PreWrite(SendDetail::Adapter(error)),
        AdapterReply::Confirmed => SendClassification::Confirmed,
        AdapterReply::Ambiguous(error) => SendClassification::Ambiguous(SendDetail::Adapter(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rollback {
    None,
    PreWrite,
    Deferred,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettledFailure {
    InvalidRequest,
    Unavailable,
    Ambiguous,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SettlementPlan<'a, D> {
    pub reply: WriteReply,
    pub detail: Option<&'a D>,
    pub rollback: Rollback,
    pub result: Result<(), SettledFailure>,
}

// Rule — Keep the write evidence, rollback choice, failure detail and final response from the same observed send.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settlement_plan_rule(send, result)))]
pub fn settlement_plan<D>(send: &SendClassification<D>) -> SettlementPlan<'_, D> {
    let (reply, detail, rollback, result) = match send {
        SendClassification::Confirmed => (WriteReply::Confirmed, None, Rollback::None, Ok(())),
        SendClassification::Ambiguous(detail) => (
            WriteReply::Ambiguous, Some(detail), Rollback::None, Err(SettledFailure::Ambiguous),
        ),
        SendClassification::Rejected(detail) => (
            WriteReply::Unwritten, Some(detail), Rollback::PreWrite, Err(SettledFailure::InvalidRequest),
        ),
        SendClassification::PreWrite(detail) => (
            WriteReply::Unwritten, Some(detail), Rollback::PreWrite, Err(SettledFailure::Unavailable),
        ),
        SendClassification::SourceDeferred(detail) => (
            WriteReply::Unwritten, Some(detail), Rollback::Deferred, Err(SettledFailure::Unavailable),
        ),
    };
    SettlementPlan { reply, detail, rollback, result }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SettlementEffect<'a, D> {
    ConfirmWrite,
    ObserveSettings,
    ObserveContext(u64),
    FailBeforeWrite(&'a D),
    RequireRecovery(&'a D),
}

// Rule — Only confirmation advances delivery. Retain the exact managed revision or failure detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settlement_effect_rule(reply, intent, result)))]
pub fn settlement_effect<D>(
    reply: &SendClassification<D>,
    intent: SettlementIntent,
) -> SettlementEffect<'_, D> {
    match reply {
        SendClassification::Confirmed => match intent {
            SettlementIntent::Settings => SettlementEffect::ObserveSettings,
            SettlementIntent::ManagedContext(revision) => SettlementEffect::ObserveContext(revision),
            SettlementIntent::Other => SettlementEffect::ConfirmWrite,
        },
        SendClassification::SourceDeferred(detail)
        | SendClassification::Rejected(detail)
        | SendClassification::PreWrite(detail) => SettlementEffect::FailBeforeWrite(detail),
        SendClassification::Ambiguous(detail) => SettlementEffect::RequireRecovery(detail),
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

// Rule — A settlement receipt uses the requested sequence and the retained operation's turn and delivery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settled_receipt_fields_rule(operation_sequence, retained, result)))]
pub fn settled_receipt_fields(
    operation_sequence: u64,
    retained: Option<(u64, AgentOperationDelivery)>,
) -> Option<(u64, u64, AgentOperationDelivery)> {
    match retained {
        Some((turn, delivery)) => Some((operation_sequence, turn, delivery)),
        None => None,
    }
}
