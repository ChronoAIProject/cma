verus! {

pub open spec fn recovery_owner_rule(agent: &str, owner: &str, observed: Option<(&str, &str)>, result: bool) -> bool {
    result <==> observed is Some && (agent@, owner@) == ((observed->Some_0).0@, (observed->Some_0).1@)
}

pub open spec fn recovery_turn_rule(status: AgentStatus, previous_turn: Option<u64>, result: RecoveryTurn) -> bool {
    match result {
        RecoveryTurn::ResetWorking(turn) => status is Working && turn == previous_turn,
        RecoveryTurn::ResetReady => status is Ready,
        RecoveryTurn::Refuse => !(status is Working || status is Ready),
    }
}

pub open spec fn first_message_refusal_rule(refusal: AdmissionRefusal, result: FirstMessageRefusal) -> bool {
    match result {
        FirstMessageRefusal::Budget(reason) => refusal == AdmissionRefusal::Budget(reason),
        FirstMessageRefusal::SessionCapacity => refusal == AdmissionRefusal::Capacity(CapacityKind::ActiveSessions),
        FirstMessageRefusal::Invalid => !(refusal is Budget) && refusal != AdmissionRefusal::Capacity(CapacityKind::ActiveSessions),
    }
}

pub open spec fn first_message_worker_rule(worker: Worker<'_>, lease: Option<Lease<'_>>, result: bool) -> bool {
    match lease {
        None => !result,
        Some(stored) => result == (stored.kind == MajorOpKind::Turn && stored.phase == OpExecPhase::Executing
            && stored.owner@ == worker.holder@ && stored.fence == worker.fence),
    }
}

pub open spec fn first_message_fence_rule(current: Option<Dispatch<'_>>, expected: Dispatch<'_>, result: bool) -> bool {
    match current {
        None => !result,
        Some(record) => result == (record.state == FirstMessageDelivery::DispatchFenced
            && record.payload@ == expected.payload@
            && record.recovery_generation == expected.recovery_generation
            && record.attempt == expected.attempt
            && record.fence_sequence == expected.fence_sequence
            && record.dispatch_generation == expected.dispatch_generation),
    }
}

pub open spec fn first_message_entry_rule<R, B>(
    retained: Option<(R, Option<B>)>,
    result: FirstMessageEntry<R, B>,
) -> bool {
    match result {
        FirstMessageEntry::NotConfigured => retained is None,
        FirstMessageEntry::Common(record, binding) => retained == Some((record, Some(binding))),
        FirstMessageEntry::Legacy(record) => retained == Some((record, None)),
    }
}

pub open spec fn first_message_route_rule(record: Dispatch<'_>, worker: Worker<'_>, result: DispatchPlan) -> bool {
    match result {
        DispatchPlan::Fence => record.state is Queued,
        DispatchPlan::InProgress => record.state is DispatchFenced && record.dispatch_generation == worker.fence,
        DispatchPlan::FenceAbandoned => record.state is DispatchFenced && record.dispatch_generation != worker.fence,
        DispatchPlan::Recover => record.state is RecoveryRequired,
        DispatchPlan::Accepted => record.state is WriteConfirmed || record.state is ExecutionObserved
            || record.state is Completed || record.state is Failed,
    }
}


pub open spec fn first_message_write_admission_rule(
    status: AgentStatus,
    turn: Option<u64>,
    operation: Option<(u64, AgentOperationDelivery)>,
    result: FirstMessageWriteAdmission,
) -> bool {
    let idle = status is Ready && turn is None;
    let unresolved = operation is Some &&
        ((operation->Some_0).1 is DispatchFenced || (operation->Some_0).1 is RecoveryRequired);
    match result {
        FirstMessageWriteAdmission::StatusConflict(actual) => !(status is Ready) && actual == status,
        FirstMessageWriteAdmission::ActiveTurn => status is Ready && turn is Some,
        FirstMessageWriteAdmission::InProgress(sequence) => idle
            && operation == Some((sequence, AgentOperationDelivery::DispatchFenced)),
        FirstMessageWriteAdmission::RecoveryRequired(sequence) => idle
            && operation == Some((sequence, AgentOperationDelivery::RecoveryRequired)),
        FirstMessageWriteAdmission::Ready => idle && !unresolved,
    }
}

pub open spec fn first_message_sequence_rule(last: u64, previous: Option<u64>, result: SequencePlan) -> bool {
    match result {
        SequencePlan::SequenceOverflow => last == u64::MAX,
        SequencePlan::TurnOverflow => last as int + 1 == u64::MAX as int,
        SequencePlan::Reuse { fence, turn } => last as int + 2 <= u64::MAX as int
            && fence as int == last as int + 1 && previous == Some(turn),
        SequencePlan::Start { fence, turn } => previous is None
            && fence as int == last as int + 1 && turn as int == last as int + 2,
    }
}

pub open spec fn first_message_prompt_rule(
    conversation: &str,
    generation: u64,
    admitted_turn: Option<u64>,
    result: Option<(&str, u64, u64)>,
) -> bool {
    match result {
        None => admitted_turn is None,
        Some((selected, clock, turn)) => selected@ == conversation@ && clock == generation
            && admitted_turn == Some(turn),
    }
}

pub open spec fn first_message_settlement_rule<'a>(
    current: Option<Dispatch<'_>>, expected: Dispatch<'_>, work: (AgentStatus, Option<u64>),
    send: SendResult<'a>, result: Settlement<'a>,
) -> bool {
    let record = current->Some_0;
    let same = record.payload@ == expected.payload@ && record.recovery_generation == expected.recovery_generation;
    let pending = current is Some && same && record.state is DispatchFenced;
    match result {
        Settlement::Missing => current is None,
        Settlement::Changed => current is Some && !same,
        Settlement::AlreadyAccepted => current is Some && same &&
            (record.state is WriteConfirmed || record.state is ExecutionObserved || record.state is Completed || record.state is Failed),
        Settlement::AlreadyRecovering => current is Some && same && record.state is RecoveryRequired,
        Settlement::AlreadyQueued => current is Some && same && record.state is Queued,
        Settlement::ConfirmWrite => pending && send is Confirmed,
        Settlement::Retry { reset_turn } => pending && send is PreWrite &&
            reset_turn == (work.0 is Working && work.1 == record.turn_sequence),
        Settlement::Recover(detail) => pending && send == SendResult::Ambiguous(detail),
    }
}

pub open spec fn trigger_delivery_rule<B>(
    sequence: u64, binding: Option<&B>, first: TriggerFence, operation: Option<TriggerOperation>, result: TriggerProjection,
) -> bool {
    let awaiting = binding is Some && first.sequence == sequence
        && !(first.state is Completed || first.state is Failed || first.state is ExecutionObserved);
    let exact = operation is Some && operation->Some_0.sequence == sequence && first.turn == Some(operation->Some_0.turn);
    let delivery = operation->Some_0.delivery;
    match result {
        TriggerProjection::Ignore => !awaiting || exact && delivery is DispatchFenced,
        TriggerProjection::Conflict => awaiting && !exact,
        TriggerProjection::ConfirmWrite => awaiting && exact && delivery is WriteConfirmed,
        TriggerProjection::ObserveExecution => awaiting && exact && delivery is ExecutionObserved,
        TriggerProjection::FailBeforeWrite => awaiting && exact && delivery is PreWriteFailed,
        TriggerProjection::Recover => awaiting && exact && delivery is RecoveryRequired,
        TriggerProjection::FailRuntimeLost => awaiting && exact && delivery is RuntimeLost,
    }
}

pub open spec fn trigger_first_fence_rule<T>(
    operation: Option<(u64, u64)>,
    first: Option<T>,
    claim_fence: u64,
    result: Option<TriggerDispatchFence<T>>,
) -> bool {
    match result {
        None => operation is None || first is None,
        Some(fence) => operation == Some((fence.turn_sequence, fence.operation_sequence))
            && first == Some(fence.first) && claim_fence == fence.claim_fence,
    }
}

pub open spec fn abandoned_first_message_record_rule<R>(
    retained: Option<R>,
    result: Result<R, &str>,
) -> bool {
    match result {
        Ok(record) => retained == Some(record),
        Err(reason) => retained is None && reason@ == "first message disappeared"@,
    }
}

}
