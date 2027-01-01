use cma_core_store::agent_log_segments::startup_failure::purged_message::rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn only_a_queued_message_of_a_failed_agent_waits() {
    let waiting = message_waits(AgentStatus::Failed, true);
    let ended = message_waits(AgentStatus::Failed, false);
    let starting = message_waits(AgentStatus::Starting, true);
    assert(waiting && !ended && !starting); // checks purged_message_rule with agent_purged_message_client::only_a_queued_message_of_a_failed_agent_waits in agent_purged_message::only_a_queued_message_of_a_failed_agent_waits
}

pub fn every_part_names_the_same_purge<'a>(agent: EndedAgent<'a>, name: &'a str, other: &'a str, action: &'a str, at: &'a str)
    requires agent.revision == 3, agent.fence == 4, agent.last_position == 2, name@.len() > 0, other@ != name@,
{
    let evidence = PurgeEvidence {
        agent,
        settled: SettledStartup { operation: Some(name), generation: Some(2), handed_on: Some(5) },
        receiver: OpenReceiver { origin: 4, sandbox: agent.sandbox, workspace: Some(agent.workspace), home: name, boot: name, generation: 7 },
        reserved: ReservedSlot { origin: Some(4), runtime: Some(name), epoch: Some(6), action: Some(action), slot: Some(agent.id) },
        purge: ObservedPurge {
            kind: Some("agent_slot"), runtime: Some(name), boot: Some(name), slot: Some(agent.id), fence: Some(5), survivors: Some(0),
            generation: Some(7), epoch: Some(6), member: Some(name), action: Some(action),
        },
        action,
        end: PublishedEnd {
            log_agent: agent.id, log_position: 2, log_change: Some((AgentStatus::Starting, AgentStatus::Failed)), log_at: at,
            event_sandbox: agent.sandbox, event_position: 1, event_change: Some((agent.id, AgentStatus::Starting, AgentStatus::Failed)), event_at: at,
            command_unavailable: true, failed_at: at,
        },
    };
    let equal = |recorded: &u8, settled: &u8| -> (same: bool) ensures same == (*recorded == *settled), { *recorded == *settled };
    let proved = purge_confirmed(Some(&1u8), &1u8, &evidence, equal);
    let unrecorded = purge_confirmed(None, &1u8, &evidence, equal);
    let changed = purge_confirmed(Some(&2u8), &1u8, &evidence, equal);
    let survived = purge_confirmed(Some(&1u8), &1u8, &PurgeEvidence { purge: ObservedPurge { survivors: Some(1), ..evidence.purge }, ..evidence }, equal);
    let rebooted = purge_confirmed(Some(&1u8), &1u8, &PurgeEvidence { purge: ObservedPurge { boot: Some(other), ..evidence.purge }, ..evidence }, equal);
    let older = purge_confirmed(Some(&1u8), &1u8, &PurgeEvidence { settled: SettledStartup { handed_on: Some(4), ..evidence.settled }, ..evidence }, equal);
    let later = purge_confirmed(Some(&1u8), &1u8, &PurgeEvidence { end: PublishedEnd { log_position: 3, ..evidence.end }, ..evidence }, equal);
    assert(proved && !unrecorded && !changed && !survived && !rebooted && !older && !later); // checks purge_confirmed_rule with agent_purged_message_client::every_part_names_the_same_purge in agent_purged_message::every_part_names_the_same_purge
}

/// The same inputs have one answer.
proof fn purge_confirmed_has_one_answer<D, Call3: FnOnce(&D, &D) -> bool>(
    recorded: Option<&D>, settled: &D, evidence: &PurgeEvidence<'_>, same: Call3, one: bool, other: bool,
)
    requires
        recorded matches Some(row) ==> cma_core_store::rules::answers_one_result_for(same, row, settled),
        purge_confirmed_rule(recorded, settled, evidence, same, one),
        purge_confirmed_rule(recorded, settled, evidence, same, other),
    ensures
        one == other,
{
}

}
