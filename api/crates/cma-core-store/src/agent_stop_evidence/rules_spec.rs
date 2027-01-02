verus! {

pub open spec fn reply_evidence_rule(
    agent: &StoppedAgent<'_>, lease: &LeaseObservation<'_>, effect: &str, reply: &Option<StopReply<'_>>, completed: StopTime<'_>,
    result: Option<StopEvidence<'_>>,
) -> bool {
    let answer = reply->0;
    let proved = {
        &&& reply is Some && completed.seconds is Some
        &&& answer.effect.sandbox@ == agent.sandbox@ && answer.effect.slot@ == agent.agent@ && answer.effect.effect@ == effect@
        &&& answer.effect.workspace is Some && answer.effect.workspace->0@ == agent.workspace@
        &&& 0 < lease.origin <= lease.fence
        &&& answer.effect.origin_fence == lease.origin && answer.effect.authority_fence == lease.fence
        &&& answer.effect.live_processes == 0
        &&& answer.generation > 0 && answer.boot@.len() > 0 && answer.home@.len() > 0
    };
    match result {
        Some(evidence) => {
            &&& proved
            &&& evidence.agent@ == agent.agent@ && evidence.workspace@ == agent.workspace@ && evidence.sandbox@ == agent.sandbox@
            &&& evidence.generation == answer.generation && evidence.home@ == answer.home@ && evidence.boot@ == answer.boot@
            &&& evidence.operation@ == lease.id@ && evidence.fence == lease.origin
            &&& evidence.completed@ == completed.text@ && evidence.completed_at == completed.seconds
        },
        None => !proved,
    }
}

pub open spec fn owner_stop_rule(
    agent: &StoppedAgent<'_>, lease: &LeaseObservation<'_>, effect: &str, reply: &Option<StopReply<'_>>, completed: StopTime<'_>,
    result: Option<StopEvidence<'_>>,
) -> bool {
    let running = {
        &&& lease.kind is StopAgent && lease.phase is Executing
        &&& agent.trimmed is Some && agent.trimmed->0@.len() > 0
    };
    if running { reply_evidence_rule(agent, lease, effect, reply, completed, result) } else { result is None }
}

pub open spec fn stop_acknowledged_rule(
    agent: &StoppedAgent<'_>, stored: &StoredStop<'_>, proved: &Option<StopEvidence<'_>>, result: bool,
) -> bool {
    let reason = if agent.requested is Some { agent.requested } else { agent.reason };
    result <==> {
        &&& proved is Some
        &&& crate::agent_restart_predecessor::rules::evidence_rule(&proved->0, &stored.evidence, true)
        &&& crate::agent_control_lineage::rules::lineage_text_rule(reason, "owner", true)
        &&& agent.status is Stopped ==> crate::agent_control_lineage::rules::lineage_text_rule(agent.stopped_at, stored.evidence.completed, true)
        &&& stored.worktree@ == agent.worktree@
        &&& crate::agent_control_lineage::rules::lineage_text_rule(agent.conversation, stored.conversation, true)
    }
}

pub open spec fn rollback_reserved_rule(reservation: &RollbackReservation<'_>, lease: &LeaseObservation<'_>, effect: &str, result: bool) -> bool {
    result <==> {
        &&& lease.kind is RestartAgent && lease.phase is FencingRollback
        &&& lease.id@.len() > 0 && reservation.operation@ == lease.id@
        &&& 0 < lease.origin && reservation.origin == lease.origin
        &&& reservation.origin <= reservation.write
        &&& reservation.write + 1 == reservation.authority && reservation.authority == lease.fence
        &&& reservation.effect@ == effect@
    }
}

pub open spec fn owner_rest_rule(agent: &StoppedAgent<'_>, conversation: &KeptConversation<'_>, completed: StopTime<'_>, result: bool) -> bool {
    result <==> {
        &&& agent.status is Stopped
        &&& crate::agent_control_lineage::rules::lineage_text_rule(agent.reason, "owner", true)
        &&& agent.requested is None && agent.operation is None
        &&& crate::agent_control_lineage::rules::lineage_text_rule(agent.stopped_at, completed.text, true)
        &&& conversation.trimmed@.len() > 0
        &&& crate::agent_control_lineage::rules::lineage_text_rule(agent.conversation, conversation.text, true)
    }
}

pub open spec fn rollback_stop_rule(
    agent: &StoppedAgent<'_>, lease: &LeaseObservation<'_>, effect: &str, reservation: &RollbackReservation<'_>,
    settled: &SettledRestart<'_>, conversation: &KeptConversation<'_>, reply: &Option<StopReply<'_>>, completed: StopTime<'_>,
    result: Option<StopEvidence<'_>>,
) -> bool {
    let settled_here = {
        &&& owner_rest_rule(agent, conversation, completed, true)
        &&& rollback_reserved_rule(reservation, lease, effect, true)
        &&& agent.fence == lease.fence
        &&& settled.operation@ == lease.id@ && settled.fence == lease.fence
        &&& 0 < settled.revision <= agent.revision
    };
    if settled_here { reply_evidence_rule(agent, lease, effect, reply, completed, result) } else { result is None }
}

#[verifier::prophetic]
pub open spec fn stop_source_rule<V, R, A: FnOnce(V) -> R, B: FnOnce() -> R>(stored: Option<V>, acknowledged: A, rolled_back: B, result: R) -> bool {
    match stored {
        Some(value) => acknowledged.ensures((value,), result),
        None => rolled_back.ensures((), result),
    }
}

pub open spec fn required_value_rule<V, E>(stored: Option<V>, missing: E, result: Result<V, E>) -> bool {
    match stored {
        Some(value) => result == Ok::<V, E>(value),
        None => result == Err::<V, E>(missing),
    }
}

}
