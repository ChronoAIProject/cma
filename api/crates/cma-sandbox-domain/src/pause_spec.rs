use crate::first_message_shape::first_message_text_matches;

verus! {
pub open spec fn keep_alive_rule(cause: InactivityPauseCause, result: bool) -> bool { result == (cause != InactivityPauseCause::PlatformSpendStop) }
pub open spec fn elapsed_strict(now: u64, at: u64, seconds: u64) -> bool { now as int > at as int + seconds as int }
pub open spec fn inactivity_time_rule(now: Option<u64>, at: Option<u64>, seconds: u64, minimum: u64, maximum: u64, r: Option<QuietRefusal>) -> bool {
    let timed = now.is_some() && at.is_some();
    let threshold = minimum <= seconds && seconds <= maximum;
    if !timed { r == Some(QuietRefusal::InvalidActivityTime) } else if !threshold { r == Some(QuietRefusal::PolicyChanged) } else if elapsed_strict(now.unwrap(), at.unwrap(), seconds) { r.is_none() } else { r == Some(QuietRefusal::RecentSandboxActivity) }
}
pub open spec fn quiet_header_rule(active: bool, runtime_valid: bool, live_count: usize, allow_empty: bool, r: Option<QuietRefusal>) -> bool {
    match r { None => active && runtime_valid && (live_count > 0 || allow_empty), Some(QuietRefusal::SandboxNotActive) => !active, Some(QuietRefusal::InvalidRuntime) => active && !runtime_valid, Some(QuietRefusal::NoLiveAgents) => active && runtime_valid && live_count == 0 && !allow_empty, _ => false }
}
pub open spec fn conversation_rule(identity: Option<&str>, generation: Option<u64>, last_seq: u64, r: bool) -> bool {
    r == (
        identity is Some && first_message_text_matches(identity->0, 512, true)
        && generation is Some && generation->0 > 0 && last_seq > 0
    )
}
pub open spec fn quiet_agent_rule(quiet: bool, conversation_complete: bool, active_turn: Option<u64>, work_pending: bool, stop_requested: bool, queued: bool, command: bool, session: bool, r: Option<QuietRefusal>) -> bool {
    let work = active_turn.is_some() || work_pending || stop_requested || queued;
    let clear = quiet && conversation_complete && !work;
    match r {
        None => clear && !command && !session,
        Some(QuietRefusal::AgentNotQuiet) => !quiet,
        Some(QuietRefusal::MissingConversation) => quiet && !conversation_complete,
        Some(QuietRefusal::PendingAgentWork) => quiet && conversation_complete && work,
        Some(QuietRefusal::PendingCommand) => clear && command,
        Some(QuietRefusal::OpenSession) => clear && !command && session,
        _ => false,
    }
}
pub open spec fn log_qualified(agent: &str, last_seq: u64, log: LogEvidence) -> bool {
    log.agent@ == agent@ && log.seq == last_seq && log.appended_at.is_some() && (log.activity_at.is_none() || (log.activity_at.unwrap().is_some() && log.activity_at.unwrap().unwrap() <= log.appended_at.unwrap()))
}
pub open spec fn activity_time(log: LogEvidence) -> u64 { if log.activity_at.is_none() { log.appended_at.unwrap() } else { log.activity_at.unwrap().unwrap() } }
pub open spec fn quiet_log_rule(agent: &str, last_seq: u64, log: Option<LogEvidence>, now: u64, seconds: u64, r: Option<QuietRefusal>) -> bool {
    match r {
        None => log.is_some() && log_qualified(agent, last_seq, log.unwrap()) && elapsed_strict(now, activity_time(log.unwrap()), seconds),
        Some(QuietRefusal::MissingLogEvidence) => log.is_none(),
        Some(QuietRefusal::InvalidLogEvidence) => log.is_some() && !log_qualified(agent, last_seq, log.unwrap()),
        Some(QuietRefusal::RecentAgentActivity) => log.is_some() && log_qualified(agent, last_seq, log.unwrap()) && !elapsed_strict(now, activity_time(log.unwrap()), seconds),
        _ => false,
    }
}
pub open spec fn roster_entry_rule(sandbox: &str, agent_sandbox: &str, distinct: bool, r: bool) -> bool { r == (sandbox@ == agent_sandbox@ && distinct) }
pub open spec fn pause_store_rule(eligible: bool, live_count: usize, proved_empty: bool, active_runtime: bool, r: bool) -> bool { r == (eligible || (live_count == 0 && proved_empty && active_runtime)) }
}
verus! {
pub open spec fn keep_alive_policy_rule(explicit: Option<bool>, automatic: bool, r: KeepAlivePolicy) -> bool {
    match r { KeepAlivePolicy::ExplicitKeepAlive => explicit == Some(true), KeepAlivePolicy::CurrentGlobalPolicy => explicit != Some(true) && automatic, KeepAlivePolicy::ReadLegacyPolicy => explicit != Some(true) && !automatic }
}
pub open spec fn agentless_child_rule(parent: &str, owner: &str, child_parent: &str, child_owner: &str, live: bool, settled: bool, leased: bool, active_turn: Option<u64>, queued: bool, r: AgentlessChild) -> bool {
    let identity = parent@ == child_parent@ && owner@ == child_owner@ && !live;
    let work = !settled || leased || active_turn.is_some() || queued;
    match r { AgentlessChild::InvalidIdentity => !identity, AgentlessChild::PendingWork => identity && work, AgentlessChild::Quiet => identity && !work }
}
pub open spec fn activity_age_rule(now: u64, at: u64, threshold: u64, r: bool) -> bool { r == (now as int > at as int + threshold as int) }
}
verus! {
pub open spec fn pause_policy_rule(expected: Option<u64>, revision: u64, requested_enabled: bool, enabled: bool, interval: u64, current_interval: u64, now: Option<u64>, started: Option<u64>, cause: InactivityPauseCause, r: Option<PolicyRefusal>) -> bool {
    let current = (expected.is_none() || expected == Some(revision)) && revision > 0 && requested_enabled && enabled && interval == current_interval;
    let until = if started.unwrap() as int + current_interval as int > u64::MAX as int { u64::MAX as int } else { started.unwrap() as int + current_interval as int };
    let elapsed = now.unwrap() as int >= until;
    if !current { r == Some(PolicyRefusal::Changed) }
    else if now.is_none() { r == Some(PolicyRefusal::InvalidTime) }
    else if started.is_none() { r == Some(PolicyRefusal::Changed) }
    else if cause != InactivityPauseCause::OperatorInactivity && !elapsed { r == Some(PolicyRefusal::Grace) }
    else { r.is_none() }
}
}

verus! {
pub open spec fn agentless_workspace_rule(parent: &str, owner: &str, workspace_parent: &str, workspace_owner: &str, work_settled: bool, settlement: WorkspaceSettlement, result: AgentlessWorkspace) -> bool {
    let same = parent@ == workspace_parent@ && owner@ == workspace_owner@;
    let complete = work_settled && settlement != WorkspaceSettlement::Pending;
    match result {
        AgentlessWorkspace::InvalidIdentity => !same,
        AgentlessWorkspace::PendingWork => same && !complete,
        AgentlessWorkspace::MissingTime => same && complete && (settlement == WorkspaceSettlement::Ready(None) || settlement == WorkspaceSettlement::Removed(None)),
        AgentlessWorkspace::Settled(at) => same && complete && match settlement {
            WorkspaceSettlement::Ready(Some(recorded)) | WorkspaceSettlement::Removed(Some(recorded)) => at@ == recorded@,
            _ => false,
        },
    }
}
pub open spec fn owner_session_probe_rule(strict_sessions: bool, live_agents: usize, result: bool) -> bool {
    result == (!strict_sessions && live_agents == 0)
}
pub open spec fn unrefused_pause_rule<Refusal>(checked: Option<Option<Refusal>>, admitted: bool) -> bool {
    admitted <==> checked is Some && checked->0 is None
}
pub open spec fn idle_minutes_rule(seconds: u64, minutes: u64) -> bool {
    minutes * 60 <= seconds && seconds < minutes * 60 + 60
}
}
