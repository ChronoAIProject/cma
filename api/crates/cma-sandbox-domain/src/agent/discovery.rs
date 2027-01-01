//! Decide which Agents the work discovery offers, which of their tasks are pending and how their connection continues.

use crate::agent::lifecycle::agent_is_idle;
use crate::agent_connection_rules::{reconnect_custody, reconnect_incarnation};
use crate::agent_operation::{AgentOperationDelivery, AgentOperationKind};
use crate::agent_setting_record::AgentSettings;
use crate::first_message::delivery::delivery_ended;
use crate::first_message_shape::FirstMessageDelivery;
use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::queued_message::QueuedAgentMessage;
use crate::retained_operation_recovery::{retained_recovery, RecoveryAction, ReplayEvidence};
use crate::status::AgentStatus;
use crate::store::AgentStopReason;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("discovery_spec.rs");

/// The parts of a starting Agent that decide whether its startup can wait.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartingAgent<'a> {
    pub status: AgentStatus,
    pub stop: Option<&'a AgentStopReason>,
    pub lease: Option<&'a ActiveOpLease>,
    pub fence: u64,
    pub work_leased: bool,
    pub cleanup_debts: usize,
}

/// What a startup filter says about the Sandbox of one Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupScope<'a> {
    All,
    /// Holds whether the excluded set contains the Sandbox.
    Exclude(bool),
    Probe {
        wanted: &'a str,
        actual: &'a str,
    },
}

// Rule — A startup can wait while its Agent is starting without a stop request, nobody has claimed its current start operation, and no work lease or cleanup is open.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures holdable_startup_rule(agent, held)))]
pub fn holdable_startup(agent: StartingAgent<'_>) -> bool {
    let Some(lease) = agent.lease else {
        return false;
    };
    let held = lease.observe();
    matches!(agent.status, AgentStatus::Starting)
        && agent.stop.is_none()
        && matches!(held.kind, MajorOpKind::StartAgent)
        && held.fence == agent.fence
        && matches!(held.phase, OpExecPhase::Executing)
        && held.owner == "unclaimed"
        && !agent.work_leased
        && agent.cleanup_debts == 0
}

// Rule — An excluded Sandbox hides only a startup that can wait. A probe finds only such a startup, in the Sandbox it names.
#[cfg_attr(verus_keep_ghost, verus_spec(included => ensures startup_scope_rule(scope, agent, included)))]
pub fn startup_included(scope: StartupScope<'_>, agent: StartingAgent<'_>) -> bool {
    match scope {
        StartupScope::All => true,
        StartupScope::Exclude(listed) => !listed || !holdable_startup(agent),
        StartupScope::Probe { wanted, actual } => wanted == actual && holdable_startup(agent),
    }
}

// Rule — A stopping, restarting or deleting Agent waits for that operation. A starting Agent waits for its start until a stop is requested.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures pending_operation_rule(status, stop, kind)))]
pub fn pending_operation(
    status: AgentStatus,
    stop: Option<&AgentStopReason>,
) -> Option<MajorOpKind> {
    match status {
        AgentStatus::Starting => match stop {
            None => Some(MajorOpKind::StartAgent),
            Some(_) => None,
        },
        AgentStatus::Stopping => Some(MajorOpKind::StopAgent),
        AgentStatus::Restarting => Some(MajorOpKind::RestartAgent),
        AgentStatus::Deleting => Some(MajorOpKind::DeleteAgent),
        _ => None,
    }
}

/// The parts of an Agent that name its pending tasks.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WaitingAgent<'a> {
    pub status: AgentStatus,
    pub stop: Option<&'a AgentStopReason>,
    pub lease: Option<&'a ActiveOpLease>,
    pub fence: u64,
    /// Whether a pending skill has the operation that admitted it.
    pub skill_admitted: bool,
    pub first_message: Option<FirstMessageDelivery>,
}

/// The tasks that a pending Agent waits for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingTasks {
    pub operation: bool,
    pub skill: bool,
    pub first_message: bool,
    /// The Agent is under lifecycle control, so its revision belongs to the task.
    pub controlled: bool,
}

// Rule — An Agent is pending for its start, for the operation its status waits for under the current fence, or, when it is ready without a stop request, for an admitted skill or an open first message.
#[cfg_attr(verus_keep_ghost, verus_spec(tasks => ensures pending_tasks_rule(agent, tasks)))]
pub fn pending_tasks(agent: WaitingAgent<'_>) -> Option<PendingTasks> {
    let kind = pending_operation(agent.status, agent.stop);
    let operation = match (agent.lease, kind) {
        (Some(lease), Some(kind)) => {
            let held = lease.observe();
            held.fence == agent.fence
                && matches!(
                    (kind, held.kind),
                    (MajorOpKind::StartAgent, MajorOpKind::StartAgent)
                        | (MajorOpKind::StopAgent, MajorOpKind::StopAgent)
                        | (MajorOpKind::RestartAgent, MajorOpKind::RestartAgent)
                        | (MajorOpKind::DeleteAgent, MajorOpKind::DeleteAgent)
                )
        }
        _ => false,
    };
    let background = matches!(agent.status, AgentStatus::Ready) && agent.stop.is_none();
    let first_message = match agent.first_message {
        Some(state) => background && !delivery_ended(state),
        None => false,
    };
    let skill = background && agent.skill_admitted;
    if matches!(kind, Some(MajorOpKind::StartAgent)) || operation || skill || first_message {
        Some(PendingTasks {
            operation,
            skill,
            first_message,
            controlled: kind.is_some(),
        })
    } else {
        None
    }
}

/// The parts of an Agent that decide how its runtime connection continues.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ConnectedAgent<'a> {
    pub status: AgentStatus,
    pub stop: Option<&'a AgentStopReason>,
    pub lease: Option<&'a ActiveOpLease>,
    pub fence: u64,
    pub settled: bool,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub active_turn: Option<u64>,
    pub queued: &'a [QueuedAgentMessage],
    pub first_message: Option<FirstMessageDelivery>,
    pub operation: Option<(AgentOperationKind, AgentOperationDelivery)>,
    pub settings: &'a AgentSettings,
}

/// How the runtime connection of a live Agent continues.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionPlan<'a> {
    pub conversation: &'a str,
    pub generation: u64,
    pub recoverable: bool,
    pub active_work: bool,
    pub takes_context: bool,
}

// Rule — A live Agent with a stored conversation reconnects to exactly that one. Open work asks for the connection at once, and only an idle Agent with valid settings takes managed context.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures connection_plan_rule(agent, plan)))]
pub fn connection_plan(agent: ConnectedAgent<'_>) -> Option<ConnectionPlan<'_>> {
    if !agent.status.is_live() {
        return None;
    }
    let Some((conversation, generation)) =
        reconnect_incarnation(agent.conversation, agent.generation)
    else {
        return None;
    };
    let (operation, recovering) = match agent.operation {
        Some((kind, state)) => (
            Some(state),
            !matches!(
                retained_recovery(kind, state, ReplayEvidence::Pending),
                RecoveryAction::None
            ),
        ),
        None => (None, false),
    };
    let message_open = match agent.first_message {
        Some(state) => !delivery_ended(state),
        None => false,
    };
    let idle = agent_is_idle(
        agent.status,
        agent.settled,
        agent.stop,
        agent.active_turn,
        agent.queued,
        agent.first_message,
        operation,
    );
    Some(ConnectionPlan {
        conversation,
        generation,
        recoverable: reconnect_custody(agent.status, agent.stop, agent.lease, agent.fence),
        active_work: !matches!(agent.status, AgentStatus::Ready)
            || agent.active_turn.is_some()
            || recovering
            || message_open,
        takes_context: idle && agent.settings.validate().is_ok(),
    })
}
