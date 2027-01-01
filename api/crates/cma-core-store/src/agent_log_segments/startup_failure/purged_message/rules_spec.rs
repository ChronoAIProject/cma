verus! {

pub open spec fn purged_message_rule(status: AgentStatus, queued: bool, waits: bool) -> bool {
    waits <==> status is Failed && queued
}

pub open spec fn text_is(stored: Option<&str>, expected: Seq<char>) -> bool {
    stored matches Some(text) && text@ == expected
}

pub open spec fn number_is(stored: Option<i64>, expected: int) -> bool {
    stored matches Some(number) && number as int == expected
}

pub open spec fn text_named(stored: Option<&str>) -> bool {
    stored matches Some(text) && text@.len() > 0
}

pub open spec fn settlement_fits(agent: &EndedAgent<'_>, settled: &SettledStartup<'_>) -> bool {
    &&& text_named(settled.operation)
    &&& settled.generation matches Some(generation) && 0 < generation <= agent.revision
    &&& settled.handed_on matches Some(fence) && fence == agent.fence + 1
}

pub open spec fn receiver_fits(
    agent: &EndedAgent<'_>, receiver: &OpenReceiver<'_>, reserved: &ReservedSlot<'_>, action: Seq<char>,
) -> bool {
    &&& 0 < receiver.origin <= agent.fence && number_is(reserved.origin, receiver.origin as int)
    &&& receiver.sandbox@ == agent.sandbox@ && text_is(receiver.workspace, agent.workspace@)
    &&& receiver.home@.len() > 0 && receiver.boot@.len() > 0 && receiver.generation > 0
    &&& text_named(reserved.runtime) && (reserved.epoch matches Some(epoch) && epoch > 0)
    &&& text_is(reserved.action, action) && text_is(reserved.slot, agent.id@)
}

pub open spec fn purge_fits(evidence: &PurgeEvidence<'_>) -> bool {
    let purge = evidence.purge;
    &&& text_is(purge.kind, "agent_slot"@) && text_is(purge.slot, evidence.agent.id@)
    &&& evidence.reserved.runtime matches Some(runtime) && text_is(purge.runtime, runtime@)
    &&& text_is(purge.boot, evidence.receiver.boot@)
    &&& number_is(purge.generation, evidence.receiver.generation as int)
    &&& evidence.reserved.epoch matches Some(epoch) && number_is(purge.epoch, epoch as int)
    &&& evidence.settled.handed_on matches Some(fence) && number_is(purge.fence, fence as int)
    &&& text_is(purge.action, evidence.action@) && text_named(purge.member)
    &&& number_is(purge.survivors, 0)
}

pub open spec fn end_fits(agent: &EndedAgent<'_>, end: &PublishedEnd<'_>) -> bool {
    &&& end.log_agent@ == agent.id@ && 0 < end.log_position <= agent.last_position
    &&& end.log_change == Some((AgentStatus::Starting, AgentStatus::Failed))
    &&& end.event_sandbox@ == agent.sandbox@ && end.event_position > 0
    &&& end.event_change matches Some(change)
        && change.0@ == agent.id@ && change.1 is Starting && change.2 is Failed
    &&& end.command_unavailable && end.log_at@ == end.failed_at@ && end.event_at@ == end.failed_at@
}

#[verifier::prophetic]
pub open spec fn purge_confirmed_rule<D, F: FnOnce(&D, &D) -> bool>(
    recorded: Option<&D>, settled: &D, evidence: &PurgeEvidence<'_>, same: F, confirmed: bool,
) -> bool {
    let proved = settlement_fits(&evidence.agent, &evidence.settled)
        && receiver_fits(&evidence.agent, &evidence.receiver, &evidence.reserved, evidence.action@)
        && purge_fits(evidence)
        && end_fits(&evidence.agent, &evidence.end);
    match recorded {
        Some(recorded) if proved => same.ensures((recorded, settled), confirmed),
        _ => !confirmed,
    }
}

pub open spec fn startup_failed_rule(change: Option<(AgentStatus, AgentStatus)>, failed: bool) -> bool {
    failed == (change == Some((AgentStatus::Starting, AgentStatus::Failed)))
}

}
