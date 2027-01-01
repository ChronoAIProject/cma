//! Which stored receipt proves that a completed Purge ended the startup of an Agent.
use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Only a queued message of a failed Agent can still wait for the end of its startup.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures purged_message_rule(status, queued, waits)))]
pub fn message_waits(status: AgentStatus, queued: bool) -> bool {
    matches!(status, AgentStatus::Failed) && queued
}

/// The failed Agent, with the counters that bound what its receipt may name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EndedAgent<'a> {
    pub id: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub revision: u64,
    pub fence: u64,
    pub last_position: u64,
}

/// The operation that settled the startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SettledStartup<'a> {
    pub operation: Option<&'a str>,
    pub generation: Option<i64>,
    /// The higher fence that the failed startup handed on.
    pub handed_on: Option<u64>,
}

/// The receiver of the original Open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenReceiver<'a> {
    pub origin: u64,
    pub sandbox: &'a str,
    pub workspace: Option<&'a str>,
    pub home: &'a str,
    pub boot: &'a str,
    pub generation: u64,
}

/// What was reserved before the Purge was sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReservedSlot<'a> {
    pub origin: Option<i64>,
    pub runtime: Option<&'a str>,
    pub epoch: Option<i64>,
    pub action: Option<&'a str>,
    pub slot: Option<&'a str>,
}

/// What the receiver answered to the Purge.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedPurge<'a> {
    pub kind: Option<&'a str>,
    pub runtime: Option<&'a str>,
    pub boot: Option<&'a str>,
    pub slot: Option<&'a str>,
    pub fence: Option<i64>,
    pub survivors: Option<i64>,
    pub generation: Option<i64>,
    pub epoch: Option<i64>,
    pub member: Option<&'a str>,
    pub action: Option<&'a str>,
}

/// The log row, the event and the command failure that ended the startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublishedEnd<'a> {
    pub log_agent: &'a str,
    pub log_position: u64,
    pub log_change: Option<(AgentStatus, AgentStatus)>,
    pub log_at: &'a str,
    pub event_sandbox: &'a str,
    pub event_position: u64,
    pub event_change: Option<(&'a str, AgentStatus, AgentStatus)>,
    pub event_at: &'a str,
    /// The command failed because its Agent is unavailable.
    pub command_unavailable: bool,
    pub failed_at: &'a str,
}

/// Everything that the receipt of a completed Purge names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PurgeEvidence<'a> {
    pub agent: EndedAgent<'a>,
    pub settled: SettledStartup<'a>,
    pub receiver: OpenReceiver<'a>,
    pub reserved: ReservedSlot<'a>,
    pub purge: ObservedPurge<'a>,
    /// The key of the Purge, derived from the settled operation and the original fence.
    pub action: &'a str,
    pub end: PublishedEnd<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == text_is(stored, expected@)))]
fn stored_text(stored: Option<&str>, expected: &str) -> bool {
    match stored {
        Some(stored) => stored == expected,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == number_is(stored, expected as int)))]
fn stored_number(stored: Option<i64>, expected: u64) -> bool {
    match stored {
        Some(stored) => stored >= 0 && stored as u64 == expected,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures named == text_named(stored)))]
fn stored_name(stored: Option<&str>) -> bool {
    match stored {
        Some(stored) => !stored.is_empty(),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(failed => ensures
    failed == (change == Some((AgentStatus::Starting, AgentStatus::Failed)))
))]
fn startup_failed(change: Option<(AgentStatus, AgentStatus)>) -> bool {
    matches!(change, Some((AgentStatus::Starting, AgentStatus::Failed)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures fits == settlement_fits(agent, settled)))]
fn settled_by(agent: &EndedAgent<'_>, settled: &SettledStartup<'_>) -> bool {
    let generation = match settled.generation {
        Some(generation) => generation > 0 && generation as u64 <= agent.revision,
        None => false,
    };
    let handed_on = match settled.handed_on {
        Some(fence) => agent.fence < u64::MAX && fence == agent.fence + 1,
        None => false,
    };
    stored_name(settled.operation) && generation && handed_on
}

#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures fits == receiver_fits(agent, receiver, reserved, action@)))]
fn opened_by(
    agent: &EndedAgent<'_>,
    receiver: &OpenReceiver<'_>,
    reserved: &ReservedSlot<'_>,
    action: &str,
) -> bool {
    let epoch = match reserved.epoch {
        Some(epoch) => epoch > 0,
        None => false,
    };
    receiver.origin > 0
        && receiver.origin <= agent.fence
        && stored_number(reserved.origin, receiver.origin)
        && receiver.sandbox == agent.sandbox
        && stored_text(receiver.workspace, agent.workspace)
        && !receiver.home.is_empty()
        && !receiver.boot.is_empty()
        && receiver.generation > 0
        && stored_name(reserved.runtime)
        && epoch
        && stored_text(reserved.action, action)
        && stored_text(reserved.slot, agent.id)
}

#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures fits == purge_fits(evidence)))]
fn purged_slot(evidence: &PurgeEvidence<'_>) -> bool {
    let purge = &evidence.purge;
    let runtime = match evidence.reserved.runtime {
        Some(runtime) => stored_text(purge.runtime, runtime),
        None => false,
    };
    let epoch = match (purge.epoch, evidence.reserved.epoch) {
        (Some(observed), Some(reserved)) => observed == reserved,
        _ => false,
    };
    let fence = match evidence.settled.handed_on {
        Some(fence) => stored_number(purge.fence, fence),
        None => false,
    };
    stored_text(purge.kind, "agent_slot")
        && runtime
        && epoch
        && fence
        && stored_text(purge.boot, evidence.receiver.boot)
        && stored_number(purge.generation, evidence.receiver.generation)
        && stored_text(purge.slot, evidence.agent.id)
        && stored_text(purge.action, evidence.action)
        && stored_name(purge.member)
        && stored_number(purge.survivors, 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures fits == end_fits(agent, end)))]
fn published_end(agent: &EndedAgent<'_>, end: &PublishedEnd<'_>) -> bool {
    let event = match end.event_change {
        Some((id, from, to)) => id == agent.id && startup_failed(Some((from, to))),
        None => false,
    };
    end.log_agent == agent.id
        && end.log_position > 0
        && end.log_position <= agent.last_position
        && startup_failed(end.log_change)
        && end.event_sandbox == agent.sandbox
        && end.event_position > 0
        && event
        && end.command_unavailable
        && end.log_at == end.failed_at
        && end.event_at == end.failed_at
}

/// A receipt proves a completed Purge only when every part names the same Agent, operation and
/// receiver, and the row still holds the settlement that the receipt recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires recorded matches Some(row) ==> crate::rules::answers_one_result_for(same, row, settled),
    ensures purge_confirmed_rule(recorded, settled, evidence, same, confirmed),
))]
pub fn purge_confirmed<D>(
    recorded: Option<&D>,
    settled: &D,
    evidence: &PurgeEvidence<'_>,
    same: impl FnOnce(&D, &D) -> bool,
) -> bool {
    let Some(recorded) = recorded else {
        return false;
    };
    settled_by(&evidence.agent, &evidence.settled)
        && opened_by(
            &evidence.agent,
            &evidence.receiver,
            &evidence.reserved,
            evidence.action,
        )
        && purged_slot(evidence)
        && published_end(&evidence.agent, &evidence.end)
        && same(recorded, settled)
}
