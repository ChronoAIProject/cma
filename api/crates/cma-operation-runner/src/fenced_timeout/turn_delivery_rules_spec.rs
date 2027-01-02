verus! {

pub open spec fn turn_send_plan_result(
    kind: TurnInputKind, funded: bool, command: bool, trigger: bool, reconnect: bool,
    plan: TurnSendPlan,
) -> bool {
    let writer = match plan.writer {
        TurnWriter::Funded => funded,
        TurnWriter::ManagedContext => !funded && kind is RefreshContext,
        TurnWriter::Settings => !funded && kind is Configure,
        TurnWriter::Command => !funded && kind is Other && command,
        TurnWriter::Trigger => !funded && kind is Other && !command && trigger,
        TurnWriter::Direct => !funded && kind is Other && !command && !trigger,
    };
    writer && (plan.remember_writer <==> reconnect && (kind is Configure || kind is RefreshContext))
}

pub open spec fn turn_send_result_kind(
    kind: TurnInputKind, reply: TurnRuntimeWrite, result: TurnSendResult,
) -> bool {
    match result {
        TurnSendResult::Confirmed => reply is Confirmed,
        TurnSendResult::Rejected => reply is Unsupported && (kind is Configure || kind is RefreshContext),
        TurnSendResult::SourceDeferred => reply is AuthorityUnavailable,
        TurnSendResult::PreWrite => reply is NotWritten || (reply is Unsupported && kind is Other),
        TurnSendResult::Ambiguous => reply is Ambiguous,
    }
}

pub open spec fn turn_delivery_step_result(
    sequence: u64, record: Option<TurnDeliveryRecord<'_>>, send: TurnSendResult,
    step: TurnDeliveryStep<'_>,
) -> bool {
    let matches = record is Some && record->0.sequence == sequence;
    let observed = record->0;
    let received = observed.state is Confirmed || observed.state is Observed;
    let ambiguity = observed.state is RecoveryRequired && !(send is Confirmed);
    let rejected = observed.state is PreWriteFailed;
    let fresh = matches && !received && !ambiguity && !rejected;
    match step {
        TurnDeliveryStep::FenceReplaced => !matches,
        TurnDeliveryStep::RetainedReceipt => matches && received,
        TurnDeliveryStep::RetainedAmbiguity(detail) => matches && ambiguity && detail == observed.failure,
        TurnDeliveryStep::RetainedPreWrite(detail) => matches && rejected && detail == observed.failure,
        TurnDeliveryStep::RefuseTransition { write, refusal } =>
            fresh && turn_delivery_write_result(observed.input, send, write)
                && turn_delivery_transition_result(observed.state, write, Err(refusal)),
        TurnDeliveryStep::Publish(plan) => {
            &&& fresh
            &&& turn_delivery_transition_result(observed.state, plan.operation, Ok(()))
            &&& (plan.update_context <==> send is Confirmed && observed.input is RefreshContext)
            &&& turn_delivery_write_result(observed.input, send, plan.operation)
            &&& match plan.queued {
                TurnQueuedWrite::Deliver => send is Confirmed,
                TurnQueuedWrite::Retry => send is Rejected || send is PreWrite || send is SourceDeferred,
                TurnQueuedWrite::Recover => send is Ambiguous,
            }
            &&& match plan.rollback {
                TurnPreWriteRollback::Skip => send is Confirmed || send is Ambiguous,
                TurnPreWriteRollback::Original => send is Rejected || send is PreWrite,
                TurnPreWriteRollback::DeferredSource => send is SourceDeferred,
            }
        }
    }
}

pub open spec fn turn_delivery_write_result(
    input: TurnInputKind, send: TurnSendResult, write: TurnDeliveryWrite,
) -> bool {
    match write {
        TurnDeliveryWrite::ConfirmWrite => send is Confirmed && input is Other,
        TurnDeliveryWrite::ObserveExecution => send is Confirmed && !(input is Other),
        TurnDeliveryWrite::FailBeforeWrite => send is Rejected || send is PreWrite || send is SourceDeferred,
        TurnDeliveryWrite::RequireRecovery => send is Ambiguous,
    }
}

pub open spec fn turn_delivery_transition_result(
    state: TurnDeliveryState, write: TurnDeliveryWrite, result: Result<(), TurnDeliveryRefusal>,
) -> bool {
    let confirmation = state is Fenced || state is RecoveryRequired;
    let execution = confirmation || state is Confirmed;
    let failed_write = write is FailBeforeWrite || write is RequireRecovery;
    match result {
        Ok(()) => (write is ConfirmWrite && confirmation)
            || (write is ObserveExecution && execution) || (failed_write && state is Fenced),
        Err(TurnDeliveryRefusal::Write) => write is ConfirmWrite && !confirmation,
        Err(TurnDeliveryRefusal::Execution) => write is ObserveExecution && !execution,
        Err(TurnDeliveryRefusal::State) => failed_write && !(state is Fenced),
    }
}

pub open spec fn turn_queued_first(records: Seq<TurnQueuedRecord>, sequence: u64, index: int) -> bool {
    &&& 0 <= index < records.len()
    &&& records[index].sequence == sequence
    &&& forall |prior: int| 0 <= prior < index ==> (#[trigger] records[prior]).sequence != sequence
}

pub open spec fn turn_queued_allowed(record: TurnQueuedRecord, write: TurnQueuedWrite) -> bool {
    record.state is Fenced || (record.state is RecoveryRequired && write is Deliver)
}

pub open spec fn turn_queued_delivery_result(
    sequence: Option<u64>, records: Seq<TurnQueuedRecord>, write: TurnQueuedWrite,
    step: TurnQueuedDelivery,
) -> bool {
    match step {
        TurnQueuedDelivery::Unbound => sequence is None,
        TurnQueuedDelivery::Missing => sequence is Some && forall |i: int|
            0 <= i < records.len() ==> (#[trigger] records[i]).sequence != sequence->0,
        TurnQueuedDelivery::FenceReplaced => sequence is Some && exists |i: int|
            #[trigger] turn_queued_first(records, sequence->0, i)
                && !turn_queued_allowed(records[i], write),
        TurnQueuedDelivery::Apply(index) => sequence is Some
            && turn_queued_first(records, sequence->0, index as int)
            && turn_queued_allowed(records[index as int], write),
    }
}

pub open spec fn turn_delivery_finish_result(
    commit: TurnDeliveryCommit, send: TurnSendResult, step: TurnDeliveryFinish,
) -> bool {
    match step {
        TurnDeliveryFinish::Receipt => commit is Stored && send is Confirmed,
        TurnDeliveryFinish::InvalidRequest => commit is Stored && send is Rejected,
        TurnDeliveryFinish::RuntimeUnavailable => commit is Stored && (send is SourceDeferred || send is PreWrite),
        TurnDeliveryFinish::Ambiguous => commit is Stored && send is Ambiguous,
        TurnDeliveryFinish::Reread => commit is Conflict,
        TurnDeliveryFinish::Failed => commit is Failed,
    }
}

pub open spec fn turn_interrupt_resumes_result(status: cma_sandbox_domain::status::AgentStatus, resume: bool) -> bool {
    resume <==> status is WaitingApproval
}


pub open spec fn turn_commit_frame_result(
    current: u64, submitted: u64, last_sequence: u64, log_count: Option<u64>,
    result: Result<TurnCommitFrame, TurnFrameRefusal>,
) -> bool {
    let revision_fits = current != submitted || current < u64::MAX;
    let sequence = last_sequence as int + log_count->0 as int;
    let log_fits = log_count is Some && sequence <= u64::MAX;
    match result {
        Err(TurnFrameRefusal::RevisionOverflow) => !revision_fits,
        Err(TurnFrameRefusal::LogOverflow) => revision_fits && !log_fits,
        Ok(frame) => revision_fits && log_fits && frame.last_sequence as int == sequence
            && (if current == submitted {
                frame.revision_update is Some && frame.revision_update->0 as int == current as int + 1
            } else {
                frame.revision_update is None
            }),
    }
}

pub open spec fn turn_commit_candidate_result<E>(
    validation: Result<(), E>, generation: Option<u64>, result: Result<u64, TurnCandidateRefusal<E>>,
) -> bool {
    match result {
        Err(TurnCandidateRefusal::InvalidConversation(error)) => validation == Err::<(), E>(error),
        Err(TurnCandidateRefusal::MissingGeneration) => validation is Ok && generation is None,
        Ok(actual) => validation is Ok && generation == Some(actual),
    }
}

} // verus!
