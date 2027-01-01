//! Content-free evidence and fail-closed Sandbox inactivity decisions.

pub mod quiet;
pub mod refusal_form;

use cma_types::{seconds_from_rfc3339, AgentId, SandboxId};
use serde::{Deserialize, Serialize};

use crate::agent::Agent;
use crate::agent_log_records::AgentLogEntry;
use crate::pause::{idle_minutes, unrefused_pause};
use crate::sandbox::Sandbox;
use crate::status::AgentStatus;
use crate::SandboxModelError;
use quiet::{
    live_work, platform_stop_admitted, quiet_pause_refusal, timed_pause_refusal, PauseSubject,
};
use refusal_form::refusal_form;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxMaintenanceOutcome {
    Scheduled,
    AlreadyScheduled,
    NotEligible,
}

/// The newest durable log position without copying its potentially private payload.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxAgentLogActivity {
    pub agent_id: AgentId,
    pub seq: u64,
    pub appended_at: String,
    /// The last material activity when the store proved a quiet reconnection at this head.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub activity_at: Option<String>,
}

/// Everything needed to decide whether one live agent is quiet, and nothing else.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxAgentActivity {
    pub sandbox_id: SandboxId,
    pub agent_id: AgentId,
    pub status: AgentStatus,
    pub conversation_id: Option<String>,
    pub runtime_generation: Option<u64>,
    pub last_seq: u64,
    pub active_turn: Option<u64>,
    pub work_pending: bool,
    pub stop_requested: bool,
    pub queued_messages_present: bool,
    /// Durable user/channel/trigger activity observed outside the Agent log.
    /// The projection remains content-free; any positive value blocks pause.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub external_activity_present: bool,
    /// Open terminal or desktop leases associated with this Sandbox.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub open_terminal_or_desktop_session: bool,
    pub newest_log: Option<SandboxAgentLogActivity>,
}

impl SandboxAgentActivity {
    /// Project one live Agent and its newest durable log without message content.
    // formal: core — Ask for the open work of a live Agent, then copy the stored values beside it. | inactivity::quiet::live_work
    pub fn from_live_agent(
        agent: &Agent,
        newest_log: Option<&AgentLogEntry>,
    ) -> Result<Self, SandboxModelError> {
        let work = live_work(
            agent.status,
            agent.work.is_settled(),
            agent.work.lease.as_ref(),
            agent.requested_stop_reason.as_ref(),
            &agent.conversation.queued_messages,
        )
        .ok_or_else(|| SandboxModelError::invalid_value("sandbox.inactivity.live_agent"))?;
        Ok(Self {
            sandbox_id: agent.sandbox_id.clone(),
            agent_id: agent.id.clone(),
            status: agent.status,
            conversation_id: agent.conversation.conversation_id.clone(),
            runtime_generation: agent.conversation.runtime_generation,
            last_seq: agent.conversation.last_seq,
            active_turn: agent.conversation.active_turn,
            work_pending: work.pending,
            stop_requested: work.stop_requested,
            queued_messages_present: work.queued,
            external_activity_present: false,
            open_terminal_or_desktop_session: false,
            newest_log: newest_log.map(|entry| SandboxAgentLogActivity {
                agent_id: entry.agent_id.clone(),
                seq: entry.seq,
                appended_at: entry.appended_at.clone(),
                activity_at: None,
            }),
        })
    }
}

/// Fixed and content-free refusal from one inactivity evaluation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InactivityPauseRefusal {
    AlwaysOn,
    PendingControl,
    LegacyLogAgentCount,
    LegacyLogExpectedRows,
    LegacyLogRetainedRows,
    LegacyLogBytes,
    LegacyLogProofPending,
    LegacyLogProofByteLimit,
    LegacyLogProofAggregateBytes,
    OpenSession,
    SessionEvidenceUnclear,
    PendingWorkspaceWork,
    SandboxNotActive,
    InvalidRuntime,
    InvalidActivityTime,
    RecentSandboxActivity,
    RecentRuntimeActivity,
    RecentWorkspaceActivity,
    NoLiveAgents,
    InvalidAgentSet,
    AgentNotQuiet,
    MissingConversation,
    PendingAgentWork,
    PendingCommand,
    MissingLogEvidence,
    InvalidLogEvidence,
    InvalidStoredEvidence,
    RecentAgentActivity,
    PendingLegacyReuse,
    PolicyChanged,
    PolicyGrace,
    SpendStopLifted,
    EvidenceUnavailable,
}

impl Serialize for InactivityPauseRefusal {
    // formal: core — Write the tag of the refusal with its place in the order. | inactivity::refusal_form::refusal_form
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (place, tag) = refusal_form(*self);
        serializer.serialize_unit_variant("InactivityPauseRefusal", place, tag)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InactivityPausePreview {
    pub outcome: SandboxMaintenanceOutcome,
    pub refusal: Option<InactivityPauseRefusal>,
}

// formal: no decision — Borrow the name, the status and the runtime.
fn subject<Request>(sandbox: &Sandbox<Request>) -> PauseSubject<'_> {
    PauseSubject {
        sandbox: sandbox.id.as_str(),
        status: sandbox.status,
        runtime: sandbox.runtime.as_ref(),
    }
}

/// Decide from one complete projection of all live Agents at a single store read.
// formal: core — Pass the refusal of the check. | pause::unrefused_pause
pub fn is_inactivity_pause_candidate<Request>(
    sandbox: &Sandbox<Request>,
    live_agents: &[SandboxAgentActivity],
    now: &str,
    pause_after_seconds: u64,
    pause_bounds: (u64, u64),
) -> bool {
    unrefused_pause(Some(inactivity_pause_refusal(
        sandbox,
        live_agents,
        now,
        pause_after_seconds,
        pause_bounds,
    )))
}

// formal: core — Pass the stored Sandbox, its live Agents and the threshold with its bounds. | inactivity::quiet::timed_pause_refusal
pub fn inactivity_pause_refusal<Request>(
    sandbox: &Sandbox<Request>,
    live_agents: &[SandboxAgentActivity],
    now: &str,
    pause_after_seconds: u64,
    pause_bounds: (u64, u64),
) -> Option<InactivityPauseRefusal> {
    timed_pause_refusal(
        subject(sandbox),
        &sandbox.last_activity_at,
        live_agents,
        now,
        pause_after_seconds,
        pause_bounds,
    )
}

/// Quiet-pause eligibility without an inactivity threshold bound.
// formal: core — Pass the refusal at the given time, when that time can be read. | pause::unrefused_pause
pub fn is_quiet_pause_candidate<Request>(
    sandbox: &Sandbox<Request>,
    live_agents: &[SandboxAgentActivity],
    now: &str,
    idle_after_seconds: u64,
) -> bool {
    unrefused_pause(
        seconds_from_rfc3339(now)
            .map(|now| quiet_pause_refusal(subject(sandbox), live_agents, now, idle_after_seconds)),
    )
}

/// Pause eligibility under a platform spend stop (decision 26). Every live
/// Agent must be quiet exactly as for inactivity, with a zero threshold; an
/// Active Sandbox without live Agents is a candidate too. Keep-alive
/// preferences are the stores' to ignore for this cause; the stores also
/// refuse a Sandbox with pending Workspace work or, without live Agents, an
/// open owner session.
// formal: core — Pass the stored Sandbox and its live Agents at the given time. | inactivity::quiet::platform_stop_admitted
pub fn is_platform_stop_pause_candidate<Request>(
    sandbox: &Sandbox<Request>,
    live_agents: &[SandboxAgentActivity],
    now: &str,
) -> bool {
    platform_stop_admitted(subject(sandbox), live_agents, now)
}

/// The fixed owner-facing reason for a pause under a platform spend stop.
pub const PLATFORM_SPEND_PAUSE_NOTICE: &str = "Platform spend limit reached. Your work is saved; the Sandbox will be available again after the limit is raised.";

/// Compose the one notice stored for an inactivity pause.
// formal: core — Write the whole minutes into the fixed notice. | pause::idle_minutes
pub fn inactivity_pause_notice(pause_after_seconds: u64) -> String {
    let minutes = idle_minutes(pause_after_seconds);
    format!(
        "Your sandbox has been idle for {minutes} minutes and was paused. Send a message to continue."
    )
}
