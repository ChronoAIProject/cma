//! Pure eligibility decisions for automatic maintenance using current observations.

use crate::first_message_shape::valid_first_message_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_spec.rs");

/// Reason for a quiet Sandbox pause.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InactivityPauseCause {
    #[default]
    Inactivity,
    /// Explicit operator request bypasses enablement grace only.
    OperatorInactivity,
    PlatformSpendStop,
}

impl InactivityPauseCause {
    // Rule — Only platform spend stop bypasses keep-alive preferences.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keep_alive_rule(self, result)))]
    pub const fn honours_keep_alive(self) -> bool {
        !matches!(self, Self::PlatformSpendStop)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuietRefusal {
    SandboxNotActive,
    InvalidRuntime,
    NoLiveAgents,
    AgentNotQuiet,
    MissingConversation,
    PendingAgentWork,
    PendingCommand,
    OpenSession,
    MissingLogEvidence,
    InvalidLogEvidence,
    RecentAgentActivity,
    InvalidActivityTime,
    PolicyChanged,
    RecentSandboxActivity,
}

// Rule — A valid policy and elapsed Sandbox activity threshold are necessary before inspecting the quiet roster.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inactivity_time_rule(now, last_activity, seconds, minimum, maximum, result)))]
#[allow(clippy::manual_range_contains)]
pub fn inactivity_time_refusal(
    now: Option<u64>,
    last_activity: Option<u64>,
    seconds: u64,
    minimum: u64,
    maximum: u64,
) -> Option<QuietRefusal> {
    let (Some(now), Some(last_activity)) = (now, last_activity) else {
        return Some(QuietRefusal::InvalidActivityTime);
    };
    if seconds < minimum || seconds > maximum {
        return Some(QuietRefusal::PolicyChanged);
    }
    if now <= last_activity.saturating_add(seconds) {
        Some(QuietRefusal::RecentSandboxActivity)
    } else {
        None
    }
}

// Rule — A quiet evaluation first requires an Active Sandbox, then a valid runtime, then a nonempty roster unless the caller has the spend-stop/empty-child exception.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quiet_header_rule(active, runtime_valid, live_count, allow_empty, result)))]
pub fn quiet_header(
    active: bool,
    runtime_valid: bool,
    live_count: usize,
    allow_empty: bool,
) -> Option<QuietRefusal> {
    if !active {
        return Some(QuietRefusal::SandboxNotActive);
    }
    if !runtime_valid {
        return Some(QuietRefusal::InvalidRuntime);
    }
    if live_count == 0 && !allow_empty {
        Some(QuietRefusal::NoLiveAgents)
    } else {
        None
    }
}

// Rule — The conversation must have nonblank bounded identity, positive runtime generation and a durable log head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_rule(identity, generation, last_seq, result)))]
pub fn complete_conversation(
    identity: Option<&str>,
    generation: Option<u64>,
    last_seq: u64,
) -> bool {
    match (identity, generation) {
        (Some(identity), Some(generation)) => {
            valid_first_message_text(identity, 512) && generation > 0 && last_seq > 0
        }
        _ => false,
    }
}

// Rule — Use the first refusal in the activity order: quiet status, conversation, all admitted work, commands, then owner sessions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quiet_agent_rule(quiet, conversation_complete, active_turn, work_pending, stop_requested, queued, command, session, result)))]
#[allow(clippy::too_many_arguments)]
pub fn quiet_agent(
    quiet: bool,
    conversation_complete: bool,
    active_turn: Option<u64>,
    work_pending: bool,
    stop_requested: bool,
    queued: bool,
    command: bool,
    session: bool,
) -> Option<QuietRefusal> {
    if !quiet {
        return Some(QuietRefusal::AgentNotQuiet);
    }
    if !conversation_complete {
        return Some(QuietRefusal::MissingConversation);
    }
    if active_turn.is_some() || work_pending || stop_requested || queued {
        return Some(QuietRefusal::PendingAgentWork);
    }
    if command {
        return Some(QuietRefusal::PendingCommand);
    }
    if session {
        return Some(QuietRefusal::OpenSession);
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogEvidence<'a> {
    pub agent: &'a str,
    pub seq: u64,
    pub appended_at: Option<u64>,
    /// Outer absence means no special activity time was stored; inner absence means invalid time.
    pub activity_at: Option<Option<u64>>,
}

// Rule — The exact newest log must carry valid activity evidence, and its threshold must have strictly elapsed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quiet_log_rule(agent, last_seq, log, now, seconds, result)))]
pub fn quiet_log(
    agent: &str,
    last_seq: u64,
    log: Option<LogEvidence<'_>>,
    now: u64,
    seconds: u64,
) -> Option<QuietRefusal> {
    let Some(log) = log else {
        return Some(QuietRefusal::MissingLogEvidence);
    };
    let Some(appended) = log.appended_at else {
        return Some(QuietRefusal::InvalidLogEvidence);
    };
    if log.agent != agent || log.seq != last_seq {
        return Some(QuietRefusal::InvalidLogEvidence);
    }
    let activity = match log.activity_at {
        Some(Some(time)) if time <= appended => time,
        Some(_) => return Some(QuietRefusal::InvalidLogEvidence),
        None => appended,
    };
    if now <= activity.saturating_add(seconds) {
        Some(QuietRefusal::RecentAgentActivity)
    } else {
        None
    }
}

// Rule — Require current Sandbox identity and a distinct roster entry before considering that Agent's activity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures roster_entry_rule(sandbox, agent_sandbox, distinct, result)))]
pub fn roster_entry_valid(sandbox: &str, agent_sandbox: &str, distinct: bool) -> bool {
    sandbox == agent_sandbox && distinct
}

// Rule — A pause is admitted only when it was checked at a known time and nothing refused it.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures unrefused_pause_rule(checked, admitted)))]
pub fn unrefused_pause<Refusal: Copy>(checked: Option<Option<Refusal>>) -> bool {
    matches!(checked, Some(None))
}

// Rule — The notice names the whole minutes of the threshold, rounded down.
#[cfg_attr(verus_keep_ghost, verus_spec(minutes => ensures idle_minutes_rule(seconds, minutes)))]
pub fn idle_minutes(seconds: u64) -> u64 {
    seconds / 60
}

// Rule — Normal eligibility or an Active runtime with a complete proved empty-child roster permits this final eligibility gate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_store_rule(eligible, live_count, proved_empty, active_runtime, result)))]
pub fn pause_store_eligible(
    eligible: bool,
    live_count: usize,
    proved_empty: bool,
    active_runtime: bool,
) -> bool {
    eligible || (live_count == 0 && proved_empty && active_runtime)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepAlivePolicy {
    ExplicitKeepAlive,
    CurrentGlobalPolicy,
    ReadLegacyPolicy,
}

// Rule — Explicit per-Sandbox keep-alive takes precedence. Global automatic policy otherwise supersedes historical preferences; the historical mode reads retained policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keep_alive_policy_rule(explicit, automatic, result)))]
pub fn keep_alive_policy(explicit: Option<bool>, automatic: bool) -> KeepAlivePolicy {
    if explicit == Some(true) {
        KeepAlivePolicy::ExplicitKeepAlive
    } else if automatic {
        KeepAlivePolicy::CurrentGlobalPolicy
    } else {
        KeepAlivePolicy::ReadLegacyPolicy
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentlessChild {
    Quiet,
    InvalidIdentity,
    PendingWork,
}

// Rule — A child in a proved agentless Sandbox must belong to the same owner and parent, must be terminal, and must have no admitted work or queued input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agentless_child_rule(parent, owner, child_parent, child_owner, live, settled, leased, active_turn, queued, result)))]
#[allow(clippy::too_many_arguments)]
pub fn agentless_child(
    parent: &str,
    owner: &str,
    child_parent: &str,
    child_owner: &str,
    live: bool,
    settled: bool,
    leased: bool,
    active_turn: Option<u64>,
    queued: bool,
) -> AgentlessChild {
    if parent != child_parent || owner != child_owner || live {
        AgentlessChild::InvalidIdentity
    } else if !settled || leased || active_turn.is_some() || queued {
        AgentlessChild::PendingWork
    } else {
        AgentlessChild::Quiet
    }
}

// Rule — The empty-child proof requires known activity strictly before the current inactivity window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_age_rule(now, at, threshold, result)))]
pub fn activity_old_enough(now: u64, at: u64, threshold: u64) -> bool {
    now > at.saturating_add(threshold)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyRefusal {
    Changed,
    InvalidTime,
    Grace,
}

// Rule — The saved enabled revision and interval must be current before considering the observation clock, then the grace start and operator bypass.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_policy_rule(expected, revision, requested_enabled, enabled, interval, current_interval, now, started, cause, result)))]
#[allow(clippy::too_many_arguments)]
pub fn pause_policy_refusal(
    expected: Option<u64>,
    revision: u64,
    requested_enabled: bool,
    enabled: bool,
    interval: u64,
    current_interval: u64,
    now: Option<u64>,
    started: Option<u64>,
    cause: InactivityPauseCause,
) -> Option<PolicyRefusal> {
    if matches!(expected, Some(expected) if expected != revision)
        || !requested_enabled
        || !enabled
        || revision == 0
        || interval != current_interval
    {
        return Some(PolicyRefusal::Changed);
    }
    let Some(now) = now else {
        return Some(PolicyRefusal::InvalidTime);
    };
    let Some(started) = started else {
        return Some(PolicyRefusal::Changed);
    };
    if !matches!(cause, InactivityPauseCause::OperatorInactivity)
        && now < started.saturating_add(current_interval)
    {
        Some(PolicyRefusal::Grace)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceSettlement<'a> {
    Pending,
    Ready(Option<&'a str>),
    Removed(Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentlessWorkspace<'a> {
    InvalidIdentity,
    PendingWork,
    MissingTime,
    Settled(&'a str),
}

// Rule — Only a current child Workspace with settled work and a recorded Ready or Removed time may contribute to an empty-Sandbox quiet proof.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agentless_workspace_rule(parent, owner, workspace_parent, workspace_owner, work_settled, settlement, result)))]
pub fn agentless_workspace<'a>(
    parent: &str,
    owner: &str,
    workspace_parent: &str,
    workspace_owner: &str,
    work_settled: bool,
    settlement: WorkspaceSettlement<'a>,
) -> AgentlessWorkspace<'a> {
    if parent != workspace_parent || owner != workspace_owner {
        return AgentlessWorkspace::InvalidIdentity;
    }
    if !work_settled {
        return AgentlessWorkspace::PendingWork;
    }
    match settlement {
        WorkspaceSettlement::Pending => AgentlessWorkspace::PendingWork,
        WorkspaceSettlement::Ready(Some(at)) | WorkspaceSettlement::Removed(Some(at)) => {
            AgentlessWorkspace::Settled(at)
        }
        WorkspaceSettlement::Ready(None) | WorkspaceSettlement::Removed(None) => {
            AgentlessWorkspace::MissingTime
        }
    }
}

// Rule — If strict session evidence was not already required, a Sandbox without live Agents requires its own owner-session observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_session_probe_rule(strict_sessions, live_agents, result)))]
pub fn owner_session_probe_required(strict_sessions: bool, live_agents: usize) -> bool {
    !strict_sessions && live_agents == 0
}
