use crate::agent::discovery::{
    holdable_startup, pending_tasks, startup_included, StartingAgent, StartupScope, WaitingAgent,
};
use crate::agent::Agent;
use crate::lease::{MajorOpKind, OpExecPhase};
use crate::status::AgentStatus;
use cma_types::{AgentId, SandboxId};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default)]
pub enum StartupWorkFilter<'a> {
    #[default]
    All,
    Exclude(&'a BTreeSet<SandboxId>),
    Probe(&'a SandboxId),
}

impl StartupWorkFilter<'_> {
    /// An unreconciled lease or cleanup debt can represent an effect that
    /// has already started. These and explicit controls stay eligible.
    // formal: core — Pass the status, the stop, the operation and the open work. | agent::discovery::holdable_startup
    pub fn can_hold(agent: &Agent) -> bool {
        holdable_startup(starting(agent))
    }

    // formal: core — Look the Sandbox up in the filter and pass the starting Agent. | agent::discovery::startup_included
    pub fn includes(self, agent: &Agent) -> bool {
        let scope = match self {
            Self::All => StartupScope::All,
            Self::Exclude(sandboxes) => {
                StartupScope::Exclude(sandboxes.contains(&agent.sandbox_id))
            }
            Self::Probe(sandbox_id) => StartupScope::Probe {
                wanted: sandbox_id.as_str(),
                actual: agent.sandbox_id.as_str(),
            },
        };
        startup_included(scope, starting(agent))
    }
}

// formal: no decision — Borrow the parts of the Agent that a startup filter reads.
fn starting(agent: &Agent) -> StartingAgent<'_> {
    StartingAgent {
        status: agent.status,
        stop: agent.requested_stop_reason.as_ref(),
        lease: agent.operation_lease(),
        fence: agent.operation_fence(),
        work_leased: agent.work.lease.is_some(),
        cleanup_debts: agent.work.cleanup_debt.len(),
    }
}

/// Identifies the pending task associated with a local acquisition refusal.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingAgentWork {
    pub status: AgentStatus,
    pub operation: Option<(MajorOpKind, String, u64, OpExecPhase)>,
    pub skill: Option<(String, u64)>,
    pub first_message: Option<(String, u32, u32, u64)>,
    pub ready_at: String,
    pub attempts: u32,
    pub next_fence: u64,
    pub control_revision: Option<u64>,
}

impl PendingAgentWork {
    // formal: core — Pass the open parts of the Agent and copy the evidence of each pending task. | agent::discovery::pending_tasks
    pub fn from_agent(agent: &Agent) -> Option<Self> {
        let work = &agent.work;
        let skill = work.pending_skill().and_then(|skill| skill.origin.as_ref());
        let first_message = agent.conversation.first_message.as_ref();
        let tasks = pending_tasks(WaitingAgent {
            status: agent.status,
            stop: agent.requested_stop_reason.as_ref(),
            lease: agent.operation_lease(),
            fence: agent.operation_fence(),
            skill_admitted: skill.is_some(),
            first_message: first_message.map(|first| first.state),
        })?;
        Some(Self {
            status: agent.status,
            operation: agent
                .operation_lease()
                .filter(|_| tasks.operation)
                .map(|lease| {
                    (
                        lease.op_kind,
                        lease.op_id.clone(),
                        lease.op_fence,
                        lease.phase,
                    )
                }),
            skill: skill
                .filter(|_| tasks.skill)
                .map(|origin| (origin.operation_id.clone(), origin.originating_fence)),
            first_message: first_message.filter(|_| tasks.first_message).map(|first| {
                (
                    first.origin_key.clone(),
                    first.attempt,
                    first.recovery_generation,
                    first.dispatch_generation,
                )
            }),
            ready_at: work.ready_at.clone(),
            attempts: work.attempts,
            next_fence: work.next_fence,
            control_revision: tasks.controlled.then_some(agent.revision),
        })
    }
}

/// Advisory filters applied to current work before the discovery result limit.
#[derive(Clone, Copy)]
pub struct AgentWorkDiscovery<'a> {
    pub receiver_holds: &'a BTreeSet<AgentId>,
    pub startup: StartupWorkFilter<'a>,
    pub acquisition_cooldowns: Option<&'a BTreeMap<AgentId, PendingAgentWork>>,
}

impl<'a> AgentWorkDiscovery<'a> {
    // formal: no decision — Keep the holds and the startup filter without cooldowns.
    pub fn new(receiver_holds: &'a BTreeSet<AgentId>, startup: StartupWorkFilter<'a>) -> Self {
        Self {
            receiver_holds,
            startup,
            acquisition_cooldowns: None,
        }
    }
}
