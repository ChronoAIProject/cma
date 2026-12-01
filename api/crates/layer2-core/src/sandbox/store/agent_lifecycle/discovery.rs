use crate::ids::{AgentId, SandboxId};
use crate::sandbox::{Agent, AgentStatus, AgentWorkStep};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default)]
pub enum StartupWorkFilter<'a> {
    #[default]
    All,
    Exclude(&'a BTreeSet<SandboxId>),
    Probe(&'a SandboxId),
}

impl StartupWorkFilter<'_> {
    pub const STEPS: [AgentWorkStep; 6] = [
        AgentWorkStep::InstallSkill,
        AgentWorkStep::AddWorktree,
        AgentWorkStep::MaterializeHome,
        AgentWorkStep::OpenConversation,
        AgentWorkStep::PublishReady,
        AgentWorkStep::PublishConnection,
    ];

    pub fn can_hold(agent: &Agent) -> bool {
        // An unreconciled lease or cleanup debt can represent an effect that
        // has already started. Keep these and explicit controls eligible.
        Self::STEPS.contains(&agent.work.step)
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
    pub step: AgentWorkStep,
    pub status: AgentStatus,
    pub ready_at: String,
    pub attempts: u32,
    pub next_fence: u64,
    pub control_revision: Option<u64>,
}

impl PendingAgentWork {
    pub fn from_agent(agent: &Agent) -> Option<Self> {
        let work = &agent.work;
        let startup =
            agent.status == AgentStatus::Starting && agent.requested_stop_reason.is_none();
        (startup || work.step.is_pending()).then(|| Self {
            step: work.step,
            status: agent.status,
            ready_at: work.ready_at.clone(),
            attempts: work.attempts,
            next_fence: work.next_fence,
            control_revision: (startup || !AgentWorkStep::RECEIVER_PACED.contains(&work.step))
                .then_some(agent.revision),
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
