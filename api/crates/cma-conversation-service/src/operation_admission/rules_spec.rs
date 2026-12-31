use cma_sandbox_domain::agent_operation::admission::operation_approval_id_spelling;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn approval_runtime_value_rule<D>(
    decision: AgentApprovalDecision,
    allow: D,
    deny: D,
    abort: D,
    result: D,
) -> bool {
    &&& decision is Allow ==> result == allow
    &&& decision is Deny ==> result == deny
    &&& decision is Abort ==> result == abort
}

pub open spec fn operation_agent_read_rule<A>(observed: Option<A>, result: Result<A, ()>) -> bool {
    match result {
        Ok(agent) => observed == Some(agent),
        Err(()) => observed is None,
    }
}

pub open spec fn trigger_readiness_current_rule(remaining: Option<u128>, result: bool) -> bool {
    result <==> remaining is Some && remaining->Some_0 != 0
}

pub open spec fn trigger_ready_without_dispatch_rule<D>(status: AgentStatus, dispatch: Option<D>, result: bool) -> bool {
    result <==> status is Ready && dispatch is None
}

pub open spec fn control_dispatch_result_rule<R>(receipt: Option<R>, result: Result<R, &'static str>) -> bool {
    match result {
        Ok(original) => receipt == Some(original),
        Err(detail) => receipt is None && detail@ == "a control or linear input was incorrectly queued"@,
    }
}

pub open spec fn positive_active_turn_rule(turn: Option<u64>, result: Option<u64>) -> bool {
    match result {
        Some(sequence) => sequence != 0 && turn == Some(sequence),
        None => turn is None || turn == Some(0u64),
    }
}

pub open spec fn no_recorded_turn_rule(turn: Option<u64>, result: bool) -> bool {
    result <==> !(turn is Some)
}

pub open spec fn recover_runtime_attachment_rule<C>(
    claim: Option<C>, refusal: AttachmentRefusal, result: bool,
) -> bool {
    match refusal {
        AttachmentRefusal::Unavailable => !result,
        _ => result <==> claim is Some,
    }
}

pub open spec fn agent_text_content_rule(text: &str, result: bool) -> bool {
    result <==> exists|i: int| 0 <= i < text@.len() && !(#[trigger] text@[i]).is_whitespace()
}

pub open spec fn agent_message_valid_rule(text: &str, limit: usize, result: bool) -> bool {
    result <==> text.spec_bytes().len() <= limit && agent_text_content_rule(text, true)
}

pub open spec fn runtime_coordinates_rule(
    conversation: Option<&str>, generation: Option<u64>, result: Result<(&str, u64), MissingRuntime>,
) -> bool {
    let configured = conversation is Some && agent_text_content_rule(conversation->Some_0, true);
    let positive = generation is Some && generation->Some_0 > 0;
    match result {
        Err(MissingRuntime::Conversation) => !configured,
        Err(MissingRuntime::Generation) => configured && !positive,
        Ok((recorded, counter)) => configured && positive
            && conversation == Some(recorded) && generation == Some(counter),
    }
}

pub open spec fn message_status_rule(status: AgentStatus, result: Option<MessageStatus>) -> bool {
    match result {
        Some(MessageStatus::Ready) => status is Ready,
        Some(MessageStatus::Paused) => status is Paused,
        None => !(status is Ready || status is Paused),
    }
}

pub open spec fn message_dispatch_rule(
    status: MessageStatus, parent_queues: bool, funded: bool, metadata_entries: usize,
    task_acceptance: bool, result: MessageDispatch,
) -> bool {
    let queue = parent_queues || status is Paused;
    let queue_can_persist = metadata_entries == 0 && !task_acceptance;
    match result {
        MessageDispatch::Direct => !queue,
        MessageDispatch::Queue => queue && !funded && queue_can_persist,
        MessageDispatch::FundingCheckpoint => queue && funded,
        MessageDispatch::QueueMetadata => queue && !funded && !queue_can_persist,
    }
}

pub open spec fn queue_admission_rule<C>(claim: Option<&C>, count: usize, maximum: usize, result: QueueAdmission) -> bool {
    match result {
        QueueAdmission::RefuseClaim => claim is Some,
        QueueAdmission::Full(limit) => claim is None && count >= maximum && limit == maximum,
        QueueAdmission::Admit => claim is None && count < maximum,
    }
}

pub open spec fn command_evidence_rule<E, A>(kind: CommandEvidence, evidence: Option<&E>, authority: Option<&A>, result: Result<(), &'static str>) -> bool {
    let unsupported = evidence is Some && authority is None;
    &&& result is Ok <==> !unsupported
    &&& result is Err ==> if kind is ExternalEvent {
        result->Err_0@ == "external events require durable command execution"@
    } else {
        result->Err_0@ == "task acceptance requires durable admission"@
    }
}

pub open spec fn message_route_rule(order: AgentInputOrder, result: MessageRoute) -> bool {
    match result {
        MessageRoute::Submit => order is Append || order is InterruptAfterTurn,
        MessageRoute::Linear(predecessor) => order == AgentInputOrder::AfterTurn { turn_sequence: predecessor },
        MessageRoute::Refuse(reason) => order is AfterLatestTurn && reason@ == "conditional input requires durable admission"@,
    }
}

pub open spec fn active_turn_rule(status: AgentStatus, allowed: &[AgentStatus], turn: Option<u64>, result: ActiveTurn) -> bool {
    let admitted = exists|i: int| 0 <= i < allowed@.len() && #[trigger] allowed@[i] == status;
    match result {
        ActiveTurn::RefuseStatus => !admitted,
        ActiveTurn::NoTurn => admitted && (turn is None || turn == Some(0u64)),
        ActiveTurn::Current(sequence) => admitted && sequence > 0 && turn == Some(sequence),
    }
}

pub open spec fn first_message_reservation_rule(boundary: FirstMessageBoundary, delivery: Option<FirstMessageDelivery>, result: Option<FirstMessageDelivery>) -> bool {
    let terminal = delivery is None || delivery == Some(FirstMessageDelivery::Completed)
        || delivery == Some(FirstMessageDelivery::Failed);
    let has_dispatch_evidence = delivery == Some(FirstMessageDelivery::WriteConfirmed)
        || delivery == Some(FirstMessageDelivery::ExecutionObserved);
    if terminal || (boundary is Dispatch && has_dispatch_evidence) {
        result is None
    } else {
        result == delivery
    }
}

pub open spec fn operation_available_rule(skills: &[AgentSkillInstallStatus], operation: Option<(u64, AgentOperationDelivery)>, result: DispatchGate) -> bool {
    let pending = exists|i: int| 0 <= i < skills@.len() && (#[trigger] skills@[i]) is Pending;
    match result {
        DispatchGate::SkillPending => pending,
        DispatchGate::InProgress(sequence) => !pending && operation == Some((sequence, AgentOperationDelivery::DispatchFenced)),
        DispatchGate::RecoveryRequired(sequence) => !pending && operation == Some((sequence, AgentOperationDelivery::RecoveryRequired)),
        DispatchGate::Available => !pending && !(operation is Some && (operation->Some_0).1 is DispatchFenced)
            && !(operation is Some && (operation->Some_0).1 is RecoveryRequired),
    }
}


pub open spec fn preferences_revision_rule(
    current: u64, authorized: Option<u64>, requested: Option<u64>, result: bool,
) -> bool {
    result <==> (!(authorized is Some) || authorized == Some(current))
        && (!(requested is Some) || requested == Some(current))
}

pub open spec fn preference_title_rule(
    current: Option<&str>, requested: &str, status: AgentStatus, generation: Option<u64>,
    revision: u64, result: PreferenceTitle,
) -> bool {
    let unchanged = current is Some && current->Some_0@ == requested@;
    let writable = generation is Some
        && (status is Starting || status is Ready || status is Working
            || status is WaitingApproval || status is Paused);
    match result {
        PreferenceTitle::Keep => unchanged,
        PreferenceTitle::StatusConflict => !unchanged && !writable,
        PreferenceTitle::Overflow => !unchanged && writable && revision as int == u64::MAX as int,
        PreferenceTitle::Write(next) => !unchanged && writable && next as int == revision as int + 1,
    }
}

pub open spec fn interrupt_status_rule(status: AgentStatus, result: Option<AgentStatus>) -> bool {
    if status is WaitingApproval { result == Some(AgentStatus::Working) } else { result is None }
}

pub open spec fn approval_entry_matches(requested: &str, entry: Option<ApprovalEntry<'_>>) -> bool {
    entry is Some && entry->Some_0.id@ == requested@
}

pub open spec fn pending_approval_rule(
    requested: &str,
    entries: &[Option<ApprovalEntry<'_>>],
    result: Option<(ApprovalEntry<'_>, bool)>,
) -> bool {
    match result {
        None => forall|i: int| 0 <= i < entries@.len() ==>
            !approval_entry_matches(requested, #[trigger] entries@[i]),
        Some((entry, remain)) => remain == (entries@.len() > 1)
            && entry.id@ == requested@
            && exists|index: int| 0 <= index < entries@.len() && #[trigger] entries@[index] == Some(entry)
                && forall|i: int| 0 <= i < index ==> !approval_entry_matches(requested, #[trigger] entries@[i]),
    }
}

pub open spec fn approval_requires_credit_rule(decision: AgentApprovalDecision, required: bool) -> bool {
    required <==> (decision is Allow || decision is Deny)
}

pub open spec fn claimed_message_effect_rule<E, C>(
    effect: Option<&E>,
    claim: Option<&C>,
    result: Result<Option<(&E, &C)>, ()>,
) -> bool {
    match result {
        Ok(None) => effect is None,
        Ok(Some((request, admitted))) => effect == Some(request) && claim == Some(admitted),
        Err(()) => effect is Some && claim is None,
    }
}

pub open spec fn capability_operation_result_rule(
    observed: Result<(), RuntimeCapability>,
    result: Result<(), AgentOperationError>,
) -> bool {
    match observed {
        Ok(()) => result == Ok(()),
        Err(capability) => result == Err(AgentOperationError::CapabilityUnsupported { capability }),
    }
}

pub open spec fn approval_id_operation_result_rule(
    approval_id: &str,
    result: &Result<(), AgentOperationError>,
) -> bool {
    let valid = operation_approval_id_spelling(approval_id@);
    match result {
        Ok(()) => valid,
        Err(AgentOperationError::InvalidRequest(detail)) => {
            !valid && detail@ == "invalid agent.operation.intent"@
        },
        _ => false,
    }
}

}
