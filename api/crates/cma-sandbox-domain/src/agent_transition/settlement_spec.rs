use crate::status::{agent_edge, agent_transition_result};

verus! {

pub open spec fn agent_transition_fields_result(
    evidence: AgentTransitionEvidence, fields: AgentTransitionFields,
) -> bool {
    let ready = evidence.next is Ready && !evidence.has_ready_at;
    let stopped = evidence.next is Stopped;
    let deleted = evidence.next is Deleted;
    &&& (fields is Ready <==> ready)
    &&& (fields is Stopped <==> stopped)
    &&& (fields is Deleted <==> deleted)
    &&& (fields is Keep <==> !(ready || stopped || deleted))
    &&& (fields matches AgentTransitionFields::Stopped { reason } ==>
        evidence.reason matches Some(observed) && reason@ == observed@)
}

pub open spec fn agent_transition_frame_result(
    evidence: AgentTransitionEvidence,
    result: Result<AgentTransitionFrame, SandboxModelError>,
) -> bool {
    let stopped = evidence.next is Stopped;
    let reason_wrong = (stopped != (evidence.reason is Some))
        || (stopped && (evidence.requested_stop matches Some(requested)
            && !(evidence.reason matches Some(reason) && reason@ == requested@)));
    let edge = agent_edge(evidence.status, evidence.next);
    let incomplete_ready = evidence.next is Ready
        && (!evidence.has_conversation || !evidence.has_generation);
    let ready = !reason_wrong && edge && !incomplete_ready;
    match result {
        Ok(frame) => {
            &&& ready && evidence.revision < u64::MAX
            &&& frame.status == evidence.next
            &&& frame.revision as int == evidence.revision as int + 1
            &&& frame.updated_at@ == evidence.at@
            &&& agent_transition_fields_result(evidence, frame.fields)
        },
        Err(error) => {
            ||| reason_wrong && (error matches SandboxModelError::InvalidValue { field }
                    && field@ == "agent.stop_reason"@)
            ||| !reason_wrong && agent_transition_result(evidence.status, evidence.next, Err(error))
            ||| !reason_wrong && edge && incomplete_ready
                && (error matches SandboxModelError::InvalidValue { field }
                    && field@ == "agent.conversation_id"@)
            ||| ready && evidence.revision == u64::MAX
                && (error matches SandboxModelError::InvalidValue { field }
                    && field@ == "agent.revision"@)
        },
    }
}

pub open spec fn agent_work_settlement_result<T, L, N, O>(
    ready_at: T, settlement: AgentWorkSettlement<T, L, N, O>,
) -> bool {
    &&& settlement.ready_at == ready_at
    &&& settlement.attempts == 0
    &&& settlement.lease is None
    &&& settlement.cleanup_not_before is None
    &&& settlement.op_lease is None
}

}
