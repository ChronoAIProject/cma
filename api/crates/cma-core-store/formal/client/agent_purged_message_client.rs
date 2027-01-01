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

pub fn a_stored_text_is_the_expected_one(name: &str, other: &str)
    requires name@ != other@,
{
    let own = stored_text(Some(name), name);
    let foreign = stored_text(Some(other), name);
    let missing = stored_text(None, name);
    assert(own && !foreign && !missing); // checks text_is with agent_purged_message_client::a_stored_text_is_the_expected_one in agent_purged_message::every_part_names_the_same_purge
}

pub fn a_stored_number_is_the_expected_one() {
    let own = stored_number(Some(4), 4);
    let foreign = stored_number(Some(5), 4);
    let negative = stored_number(Some(-4), 4);
    let missing = stored_number(None, 4);
    assert(own && !foreign && !negative && !missing); // checks number_is with agent_purged_message_client::a_stored_number_is_the_expected_one in agent_purged_message::every_part_names_the_same_purge
}

pub fn a_stored_name_has_a_letter(name: &str, empty: &str)
    requires name@.len() > 0, empty@.len() == 0,
{
    let named = stored_name(Some(name));
    let blank = stored_name(Some(empty));
    let missing = stored_name(None);
    assert(named && !blank && !missing); // checks text_named with agent_purged_message_client::a_stored_name_has_a_letter in agent_purged_message::every_part_names_the_same_purge
}

pub fn only_a_starting_agent_fails_its_startup() {
    let own = startup_failed(Some((AgentStatus::Starting, AgentStatus::Failed)));
    let ready = startup_failed(Some((AgentStatus::Ready, AgentStatus::Failed)));
    let stopped = startup_failed(Some((AgentStatus::Starting, AgentStatus::Stopped)));
    let none = startup_failed(None);
    assert(own && !ready && !stopped && !none); // checks startup_failed_rule with agent_purged_message_client::only_a_starting_agent_fails_its_startup in agent_purged_message::every_part_names_the_same_purge
}

pub fn a_settlement_hands_on_the_next_fence(agent: EndedAgent<'_>, name: &str)
    requires agent.revision == 3, agent.fence == 4, name@.len() > 0,
{
    let settled = SettledStartup { operation: Some(name), generation: Some(2), handed_on: Some(5) };
    let own = settled_by(&agent, &settled);
    let unnamed = settled_by(&agent, &SettledStartup { operation: None, ..settled });
    let first = settled_by(&agent, &SettledStartup { generation: Some(0), ..settled });
    let future = settled_by(&agent, &SettledStartup { generation: Some(4), ..settled });
    let same = settled_by(&agent, &SettledStartup { handed_on: Some(4), ..settled });
    let skipped = settled_by(&agent, &SettledStartup { handed_on: Some(6), ..settled });
    assert(own && !unnamed && !first && !future && !same && !skipped); // checks settlement_fits with agent_purged_message_client::a_settlement_hands_on_the_next_fence in agent_purged_message::every_part_names_the_same_purge
}

pub fn the_receiver_belongs_to_the_reserved_slot<'a>(agent: EndedAgent<'a>, name: &'a str, other: &'a str, empty: &'a str, action: &'a str)
    requires agent.fence == 4, name@.len() > 0, empty@.len() == 0, other@ != agent.sandbox@, other@ != agent.id@,
{
    let receiver = OpenReceiver { origin: 4, sandbox: agent.sandbox, workspace: Some(agent.workspace), home: name, boot: name, generation: 7 };
    let reserved = ReservedSlot { origin: Some(4), runtime: Some(name), epoch: Some(6), action: Some(action), slot: Some(agent.id) };
    let own = opened_by(&agent, &receiver, &reserved, action);
    let foreign = opened_by(&agent, &OpenReceiver { sandbox: other, ..receiver }, &reserved, action);
    let unbooted = opened_by(&agent, &OpenReceiver { boot: empty, ..receiver }, &reserved, action);
    let later = opened_by(&agent, &OpenReceiver { origin: 5, ..receiver }, &ReservedSlot { origin: Some(5), ..reserved }, action);
    let moved = opened_by(&agent, &receiver, &ReservedSlot { slot: Some(other), ..reserved }, action);
    assert(own && !foreign && !unbooted && !later && !moved); // checks receiver_fits with agent_purged_message_client::the_receiver_belongs_to_the_reserved_slot in agent_purged_message::every_part_names_the_same_purge
}

pub fn a_purge_leaves_no_process<'a>(agent: EndedAgent<'a>, name: &'a str, other: &'a str, action: &'a str, at: &'a str)
    requires name@.len() > 0, other@ != name@,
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
            log_agent: agent.id, log_position: 2, log_change: None, log_at: at, event_sandbox: agent.sandbox, event_position: 1,
            event_change: None, event_at: at, command_unavailable: true, failed_at: at,
        },
    };
    let own = purged_slot(&evidence);
    let survived = purged_slot(&PurgeEvidence { purge: ObservedPurge { survivors: Some(1), ..evidence.purge }, ..evidence });
    let rebooted = purged_slot(&PurgeEvidence { purge: ObservedPurge { boot: Some(other), ..evidence.purge }, ..evidence });
    let refenced = purged_slot(&PurgeEvidence { purge: ObservedPurge { fence: Some(4), ..evidence.purge }, ..evidence });
    assert(own && !survived && !rebooted && !refenced); // checks purge_fits with agent_purged_message_client::a_purge_leaves_no_process in agent_purged_message::every_part_names_the_same_purge
}

pub fn the_end_is_published_at_one_time<'a>(agent: EndedAgent<'a>, other: &'a str, at: &'a str, later: &'a str)
    requires agent.last_position == 2, other@ != agent.id@, later@ != at@,
{
    let end = PublishedEnd {
        log_agent: agent.id, log_position: 2, log_change: Some((AgentStatus::Starting, AgentStatus::Failed)), log_at: at,
        event_sandbox: agent.sandbox, event_position: 1, event_change: Some((agent.id, AgentStatus::Starting, AgentStatus::Failed)), event_at: at,
        command_unavailable: true, failed_at: at,
    };
    let own = published_end(&agent, &end);
    let delayed = published_end(&agent, &PublishedEnd { log_at: later, ..end });
    let foreign = published_end(&agent, &PublishedEnd { event_change: Some((other, AgentStatus::Starting, AgentStatus::Failed)), ..end });
    let ahead = published_end(&agent, &PublishedEnd { log_position: 3, ..end });
    assert(own && !delayed && !foreign && !ahead); // checks end_fits with agent_purged_message_client::the_end_is_published_at_one_time in agent_purged_message::every_part_names_the_same_purge
}

}
