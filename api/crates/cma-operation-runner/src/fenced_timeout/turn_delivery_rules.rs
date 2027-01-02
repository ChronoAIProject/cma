//! Select the existing writer and settle its result against the retained operation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_delivery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnInputKind {
    Configure,
    RefreshContext,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnWriter {
    Funded,
    ManagedContext,
    Settings,
    Command,
    Trigger,
    Direct,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnSendPlan {
    pub writer: TurnWriter,
    pub remember_writer: bool,
}

// Rule — Choose the highest-priority writer and remember a reconnect writer only for a context or settings input.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures turn_send_plan_result(kind, funded, command, trigger, reconnect, plan),
))]
pub fn turn_send_plan(
    kind: TurnInputKind,
    funded: bool,
    command: bool,
    trigger: bool,
    reconnect: bool,
) -> TurnSendPlan {
    use TurnInputKind::*;
    use TurnWriter::*;

    let writer = if funded {
        Funded
    } else {
        match kind {
            RefreshContext => ManagedContext,
            Configure => Settings,
            Other if command => Command,
            Other if trigger => Trigger,
            Other => Direct,
        }
    };
    TurnSendPlan {
        writer,
        remember_writer: reconnect && !matches!(kind, Other),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnRuntimeWrite {
    Confirmed,
    Unsupported,
    AuthorityUnavailable,
    NotWritten,
    Ambiguous,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnSendResult {
    Confirmed,
    Rejected,
    SourceDeferred,
    PreWrite,
    Ambiguous,
}

// Rule — Keep uncertain delivery distinct from refusal before write, including a deferred source and unsupported configuration.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_send_result_kind(kind, reply, result)))]
pub fn turn_classify_send(kind: TurnInputKind, reply: TurnRuntimeWrite) -> TurnSendResult {
    match reply {
        TurnRuntimeWrite::Confirmed => TurnSendResult::Confirmed,
        TurnRuntimeWrite::AuthorityUnavailable => TurnSendResult::SourceDeferred,
        TurnRuntimeWrite::Unsupported if !matches!(kind, TurnInputKind::Other) => {
            TurnSendResult::Rejected
        }
        TurnRuntimeWrite::Unsupported | TurnRuntimeWrite::NotWritten => TurnSendResult::PreWrite,
        TurnRuntimeWrite::Ambiguous => TurnSendResult::Ambiguous,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnDeliveryState {
    Fenced,
    Confirmed,
    Observed,
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnDeliveryRecord<'a> {
    pub sequence: u64,
    pub state: TurnDeliveryState,
    pub failure: Option<&'a str>,
    pub input: TurnInputKind,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnDeliveryWrite {
    ConfirmWrite,
    ObserveExecution,
    FailBeforeWrite,
    RequireRecovery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnQueuedWrite {
    Deliver,
    Retry,
    Recover,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnPreWriteRollback {
    Skip,
    Original,
    DeferredSource,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnDeliveryPublication {
    pub operation: TurnDeliveryWrite,
    pub queued: TurnQueuedWrite,
    pub rollback: TurnPreWriteRollback,
    pub update_context: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnDeliveryStep<'a> {
    FenceReplaced,
    RetainedReceipt,
    RetainedAmbiguity(Option<&'a str>),
    RetainedPreWrite(Option<&'a str>),
    Publish(TurnDeliveryPublication),
    RefuseTransition {
        write: TurnDeliveryWrite,
        refusal: TurnDeliveryRefusal,
    },
}

// Rule — Settle only the named operation. Retained success and terminal refusal outrank the new observation.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_delivery_step_result(sequence, record, send, step),
))]
pub fn turn_delivery_step<'a>(
    sequence: u64,
    record: Option<TurnDeliveryRecord<'a>>,
    send: TurnSendResult,
) -> TurnDeliveryStep<'a> {
    let Some(record) = record else {
        return TurnDeliveryStep::FenceReplaced;
    };
    if record.sequence != sequence {
        return TurnDeliveryStep::FenceReplaced;
    }
    match record.state {
        TurnDeliveryState::Confirmed | TurnDeliveryState::Observed => {
            return TurnDeliveryStep::RetainedReceipt;
        }
        TurnDeliveryState::RecoveryRequired if !matches!(send, TurnSendResult::Confirmed) => {
            return TurnDeliveryStep::RetainedAmbiguity(record.failure);
        }
        TurnDeliveryState::PreWriteFailed => {
            return TurnDeliveryStep::RetainedPreWrite(record.failure);
        }
        _ => {}
    }

    let (operation, queued, rollback) = match send {
        TurnSendResult::Confirmed => (
            if matches!(record.input, TurnInputKind::Other) {
                TurnDeliveryWrite::ConfirmWrite
            } else {
                TurnDeliveryWrite::ObserveExecution
            },
            TurnQueuedWrite::Deliver,
            TurnPreWriteRollback::Skip,
        ),
        TurnSendResult::Ambiguous => (
            TurnDeliveryWrite::RequireRecovery,
            TurnQueuedWrite::Recover,
            TurnPreWriteRollback::Skip,
        ),
        TurnSendResult::SourceDeferred => (
            TurnDeliveryWrite::FailBeforeWrite,
            TurnQueuedWrite::Retry,
            TurnPreWriteRollback::DeferredSource,
        ),
        TurnSendResult::Rejected | TurnSendResult::PreWrite => (
            TurnDeliveryWrite::FailBeforeWrite,
            TurnQueuedWrite::Retry,
            TurnPreWriteRollback::Original,
        ),
    };
    if let Err(refusal) = turn_delivery_transition(record.state, operation) {
        return TurnDeliveryStep::RefuseTransition {
            write: operation,
            refusal,
        };
    }
    TurnDeliveryStep::Publish(TurnDeliveryPublication {
        operation,
        queued,
        rollback,
        update_context: matches!(send, TurnSendResult::Confirmed)
            && matches!(record.input, TurnInputKind::RefreshContext),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnDeliveryRefusal {
    Write,
    Execution,
    State,
}

// Rule — Authorize the exact delivery mutation from the retained state, or name the field the original record method refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_delivery_transition_result(state, write, result),
))]
pub fn turn_delivery_transition(
    state: TurnDeliveryState,
    write: TurnDeliveryWrite,
) -> Result<(), TurnDeliveryRefusal> {
    match write {
        TurnDeliveryWrite::ConfirmWrite
            if !matches!(state, TurnDeliveryState::Fenced | TurnDeliveryState::RecoveryRequired) =>
        {
            Err(TurnDeliveryRefusal::Write)
        }
        TurnDeliveryWrite::ObserveExecution
            if !matches!(
                state,
                TurnDeliveryState::Fenced | TurnDeliveryState::Confirmed | TurnDeliveryState::RecoveryRequired
            ) =>
        {
            Err(TurnDeliveryRefusal::Execution)
        }
        TurnDeliveryWrite::FailBeforeWrite | TurnDeliveryWrite::RequireRecovery => {
            if matches!(state, TurnDeliveryState::Fenced) {
                Ok(())
            } else {
                Err(TurnDeliveryRefusal::State)
            }
        }
        _ => Ok(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnQueuedState {
    Fenced,
    RecoveryRequired,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnQueuedRecord {
    pub sequence: u64,
    pub state: TurnQueuedState,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnQueuedDelivery {
    Unbound,
    Missing,
    FenceReplaced,
    Apply(usize),
}

// Rule — The first queued record with the dispatched sequence alone can change. Only a confirmed send can settle a recovering record.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_queued_delivery_result(sequence, records@, write, step),
))]
pub fn turn_queued_delivery(
    sequence: Option<u64>,
    records: &[TurnQueuedRecord],
    write: TurnQueuedWrite,
) -> TurnQueuedDelivery {
    let Some(dispatched_sequence) = sequence else {
        return TurnQueuedDelivery::Unbound;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= records.len(),
            sequence == Some(dispatched_sequence),
            forall |prior: int| 0 <= prior < index ==> (#[trigger] records@[prior]).sequence != dispatched_sequence,
        decreases records.len() - index,
    ))]
    while index < records.len() {
        let record = records[index];
        if record.sequence == dispatched_sequence {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(record == records@[index as int]);
                assert(turn_queued_first(records@, dispatched_sequence, index as int));
            }
            if matches!(record.state, TurnQueuedState::Fenced)
                || (matches!(write, TurnQueuedWrite::Deliver)
                    && matches!(record.state, TurnQueuedState::RecoveryRequired))
            {
                return TurnQueuedDelivery::Apply(index);
            }
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!turn_queued_allowed(records@[index as int], write));
                assert(sequence is Some);
                assert(sequence->0 == dispatched_sequence);
                assert(exists |i: int| #[trigger] turn_queued_first(records@, sequence->0, i)
                    && !turn_queued_allowed(records@[i], write)) by {
                    let witness = index as int;
                    assert(turn_queued_first(records@, sequence->0, witness)
                        && !turn_queued_allowed(records@[witness], write));
                };
                assert(turn_queued_delivery_result(
                    sequence, records@, write, TurnQueuedDelivery::FenceReplaced,
                ));
            }
            return TurnQueuedDelivery::FenceReplaced;
        }
        index += 1;
    }
    TurnQueuedDelivery::Missing
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnDeliveryCommit {
    Stored,
    Conflict,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnDeliveryFinish {
    Receipt,
    InvalidRequest,
    RuntimeUnavailable,
    Ambiguous,
    Reread,
    Failed,
}

// Rule — Only a commit conflict restarts the durable read. A stored result returns the original send disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_delivery_finish_result(commit, send, step),
))]
pub fn turn_delivery_finish(
    commit: TurnDeliveryCommit,
    send: TurnSendResult,
) -> TurnDeliveryFinish {
    match commit {
        TurnDeliveryCommit::Conflict => TurnDeliveryFinish::Reread,
        TurnDeliveryCommit::Failed => TurnDeliveryFinish::Failed,
        TurnDeliveryCommit::Stored => match send {
            TurnSendResult::Confirmed => TurnDeliveryFinish::Receipt,
            TurnSendResult::Rejected => TurnDeliveryFinish::InvalidRequest,
            TurnSendResult::SourceDeferred | TurnSendResult::PreWrite => {
                TurnDeliveryFinish::RuntimeUnavailable
            }
            TurnSendResult::Ambiguous => TurnDeliveryFinish::Ambiguous,
        },
    }
}

// Rule — An Interrupt restores WaitingApproval on pre-write failure only if its fence resumed that wait.
#[cfg_attr(verus_keep_ghost, verus_spec(resume =>
    ensures turn_interrupt_resumes_result(status, resume),
))]
pub fn turn_interrupt_resumes(status: cma_sandbox_domain::status::AgentStatus) -> bool {
    matches!(
        status,
        cma_sandbox_domain::status::AgentStatus::WaitingApproval
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnCommitFrame {
    pub revision_update: Option<u64>,
    pub last_sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnFrameRefusal {
    RevisionOverflow,
    LogOverflow,
}

// Rule — If the mutation has not advanced its revision, advance it before counting the exact appended events.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_commit_frame_result(current, submitted, last_sequence, log_count, result),
))]
pub fn turn_commit_frame(
    current: u64,
    submitted: u64,
    last_sequence: u64,
    log_count: Option<u64>,
) -> Result<TurnCommitFrame, TurnFrameRefusal> {
    let revision_update = if submitted == current {
        match current.checked_add(1) {
            Some(next) => Some(next),
            None => return Err(TurnFrameRefusal::RevisionOverflow),
        }
    } else {
        None
    };
    let Some(log_count) = log_count else {
        return Err(TurnFrameRefusal::LogOverflow);
    };
    let Some(last_sequence) = last_sequence.checked_add(log_count) else {
        return Err(TurnFrameRefusal::LogOverflow);
    };
    Ok(TurnCommitFrame {
        revision_update,
        last_sequence,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnCandidateRefusal<E> {
    InvalidConversation(E),
    MissingGeneration,
}

// Rule — Preserve the conversation validation error before requiring the original runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_commit_candidate_result(validation, generation, result),
))]
pub fn turn_commit_candidate<E>(
    validation: Result<(), E>,
    generation: Option<u64>,
) -> Result<u64, TurnCandidateRefusal<E>> {
    match validation {
        Err(error) => Err(TurnCandidateRefusal::InvalidConversation(error)),
        Ok(()) => match generation {
            Some(generation) => Ok(generation),
            None => Err(TurnCandidateRefusal::MissingGeneration),
        },
    }
}
