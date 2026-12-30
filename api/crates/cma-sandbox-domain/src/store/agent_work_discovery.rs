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
    pub fn can_hold(agent: &Agent) -> bool {
        // An unreconciled lease or cleanup debt can represent an effect that
        // has already started. Keep these and explicit controls eligible.
        agent.status == AgentStatus::Starting
            && agent.requested_stop_reason.is_none()
            && agent.operation_lease().is_some_and(|lease| {
                lease.op_kind == MajorOpKind::StartAgent
                    && lease.op_fence == agent.operation_fence()
                    && lease.phase == OpExecPhase::Executing
                    && lease.owner_member == "unclaimed"
            })
            && agent.work.lease.is_none()
            && agent.work.cleanup_debt.is_empty()
    }

    pub fn includes(self, agent: &Agent) -> bool {
        match self {
            Self::All => true,
            Self::Exclude(sandboxes) => {
                !sandboxes.contains(&agent.sandbox_id) || !Self::can_hold(agent)
            }
            Self::Probe(sandbox_id) => &agent.sandbox_id == sandbox_id && Self::can_hold(agent),
        }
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
    pub fn from_agent(agent: &Agent) -> Option<Self> {
        let work = &agent.work;
        let kind = match agent.status {
            AgentStatus::Starting if agent.requested_stop_reason.is_none() => {
                Some(MajorOpKind::StartAgent)
            }
            AgentStatus::Stopping => Some(MajorOpKind::StopAgent),
            AgentStatus::Restarting => Some(MajorOpKind::RestartAgent),
            AgentStatus::Deleting => Some(MajorOpKind::DeleteAgent),
            _ => None,
        };
        let operation = agent
            .operation_lease()
            .filter(|lease| {
                Some(lease.op_kind) == kind && lease.op_fence == agent.operation_fence()
            })
            .map(|lease| {
                (
                    lease.op_kind,
                    lease.op_id.clone(),
                    lease.op_fence,
                    lease.phase,
                )
            });
        let background =
            agent.status == AgentStatus::Ready && agent.requested_stop_reason.is_none();
        let skill = work
            .pending_skill()
            .filter(|_| background)
            .and_then(|skill| skill.origin.as_ref())
            .map(|origin| (origin.operation_id.clone(), origin.originating_fence));
        let first_message = agent
            .conversation
            .first_message
            .as_ref()
            .filter(|first| background && !first.is_terminal())
            .map(|first| {
                (
                    first.origin_key.clone(),
                    first.attempt,
                    first.recovery_generation,
                    first.dispatch_generation,
                )
            });
        (kind == Some(MajorOpKind::StartAgent)
            || operation.is_some()
            || skill.is_some()
            || first_message.is_some())
        .then(|| Self {
            status: agent.status,
            operation,
            skill,
            first_message,
            ready_at: work.ready_at.clone(),
            attempts: work.attempts,
            next_fence: work.next_fence,
            control_revision: kind.map(|_| agent.revision),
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
    pub fn new(receiver_holds: &'a BTreeSet<AgentId>, startup: StartupWorkFilter<'a>) -> Self {
        Self {
            receiver_holds,
            startup,
            acquisition_cooldowns: None,
        }
    }
}
