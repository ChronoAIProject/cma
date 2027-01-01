//! Proved order of the checks before a quiet Sandbox is paused.

use super::{InactivityPauseRefusal, SandboxAgentActivity};
use crate::pause::{
    complete_conversation, inactivity_time_refusal, quiet_agent, quiet_header, quiet_log,
    roster_entry_valid, LogEvidence, QuietRefusal,
};
use crate::runtime_binding::RuntimeBinding;
use crate::status::{AgentStatus, SandboxStatus};
use cma_types::{nonblank, seconds_from_rfc3339};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("quiet_spec.rs");

/// The stored parts of a Sandbox that a quiet pause looks at.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct PauseSubject<'a> {
    pub sandbox: &'a str,
    pub status: SandboxStatus,
    pub runtime: Option<&'a RuntimeBinding>,
}

/// What one live Agent still has to do.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveWork {
    pub pending: bool,
    pub stop_requested: bool,
    pub queued: bool,
}

/// The seconds of a stored time, when that time can be read.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures seconds == time_of(text@)))]
pub(crate) fn read_time(text: &str) -> Option<u64> {
    let seconds = seconds_from_rfc3339(text);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(timestamp(vstd::utf8::encode_utf8(text@), seconds));
        assert(timestamp(vstd::utf8::encode_utf8(text@), time_of(text@)));
    }
    seconds
}

// Rule — Each quiet refusal is stored under its own name.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures stored_refusal_rule(refusal, stored)))]
pub fn stored_refusal(refusal: QuietRefusal) -> InactivityPauseRefusal {
    match refusal {
        QuietRefusal::SandboxNotActive => InactivityPauseRefusal::SandboxNotActive,
        QuietRefusal::InvalidRuntime => InactivityPauseRefusal::InvalidRuntime,
        QuietRefusal::NoLiveAgents => InactivityPauseRefusal::NoLiveAgents,
        QuietRefusal::AgentNotQuiet => InactivityPauseRefusal::AgentNotQuiet,
        QuietRefusal::MissingConversation => InactivityPauseRefusal::MissingConversation,
        QuietRefusal::PendingAgentWork => InactivityPauseRefusal::PendingAgentWork,
        QuietRefusal::PendingCommand => InactivityPauseRefusal::PendingCommand,
        QuietRefusal::OpenSession => InactivityPauseRefusal::OpenSession,
        QuietRefusal::MissingLogEvidence => InactivityPauseRefusal::MissingLogEvidence,
        QuietRefusal::InvalidLogEvidence => InactivityPauseRefusal::InvalidLogEvidence,
        QuietRefusal::RecentAgentActivity => InactivityPauseRefusal::RecentAgentActivity,
        QuietRefusal::InvalidActivityTime => InactivityPauseRefusal::InvalidActivityTime,
        QuietRefusal::PolicyChanged => InactivityPauseRefusal::PolicyChanged,
        QuietRefusal::RecentSandboxActivity => InactivityPauseRefusal::RecentSandboxActivity,
    }
}

// Rule — A live Agent has pending work, a requested stop or queued messages. An Agent that is not live has no activity to report.
#[cfg_attr(verus_keep_ghost, verus_spec(work => ensures live_work_rule(status, settled, lease, stop, queued@, work)))]
pub fn live_work<Lease, Reason, Message>(
    status: AgentStatus,
    settled: bool,
    lease: Option<&Lease>,
    stop: Option<&Reason>,
    queued: &[Message],
) -> Option<LiveWork> {
    if !status.is_live() {
        return None;
    }
    Some(LiveWork {
        pending: !settled || lease.is_some(),
        stop_requested: stop.is_some(),
        queued: queued.len() > 0,
    })
}

// Rule — A usable runtime has a visible name, a visible version and a readable start.
#[cfg_attr(verus_keep_ghost, verus_spec(usable => ensures usable_runtime_rule(runtime, usable)))]
pub fn usable_runtime(runtime: Option<&RuntimeBinding>) -> bool {
    match runtime {
        Some(runtime) => {
            nonblank(runtime.runtime_id.as_str())
                && nonblank(runtime.runtime_version.as_str())
                && read_time(runtime.bound_at.as_str()).is_some()
        }
        None => false,
    }
}

// Rule — An Agent is refused by its first reason: status, conversation, work, command, session, then the newest log entry, which must be its own, readable and old enough.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures agent_activity_rule(*activity, now, seconds, refusal)))]
pub fn agent_activity_refusal(
    activity: &SandboxAgentActivity,
    now: u64,
    seconds: u64,
) -> Option<InactivityPauseRefusal> {
    let conversation = match &activity.conversation_id {
        Some(conversation) => Some(conversation.as_str()),
        None => None,
    };
    if let Some(refusal) = quiet_agent(
        matches!(activity.status, AgentStatus::Ready | AgentStatus::Paused),
        complete_conversation(conversation, activity.runtime_generation, activity.last_seq),
        activity.active_turn,
        activity.work_pending,
        activity.stop_requested,
        activity.queued_messages_present,
        activity.external_activity_present,
        activity.open_terminal_or_desktop_session,
    ) {
        return Some(stored_refusal(refusal));
    }
    let log = match &activity.newest_log {
        Some(newest) => Some(LogEvidence {
            agent: newest.agent_id.as_str(),
            seq: newest.seq,
            appended_at: read_time(newest.appended_at.as_str()),
            activity_at: match &newest.activity_at {
                Some(at) => Some(read_time(at.as_str())),
                None => None,
            },
        }),
        None => None,
    };
    match quiet_log(
        activity.agent_id.as_str(),
        activity.last_seq,
        log,
        now,
        seconds,
    ) {
        Some(refusal) => Some(stored_refusal(refusal)),
        None => None,
    }
}

/// Whether an earlier row already names the Agent at this place.
#[cfg_attr(verus_keep_ghost, verus_spec(named =>
    requires place < activities@.len(),
    ensures named == !first_named(activities@, place as int),
))]
fn named_before(activities: &[SandboxAgentActivity], place: usize) -> bool {
    let mut earlier = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            earlier <= place < activities@.len(),
            forall|i: int| 0 <= i < earlier ==> (#[trigger] activities@[i]).agent_id.0@ != activities@[place as int].agent_id.0@,
        decreases place - earlier,
    ))]
    while earlier < place {
        if activities[earlier].agent_id.as_str() == activities[place].agent_id.as_str() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(activities@[earlier as int].agent_id.0@ == activities@[place as int].agent_id.0@);
            }
            return true;
        }
        earlier += 1;
    }
    false
}

// Rule — The first row with a reason decides. A row of another Sandbox or a repeated Agent makes the whole list invalid.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures roster_activity_rule(sandbox, activities@, now, seconds, refusal)))]
pub fn roster_activity_refusal(
    sandbox: &str,
    activities: &[SandboxAgentActivity],
    now: u64,
    seconds: u64,
) -> Option<InactivityPauseRefusal> {
    let mut place = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            place <= activities@.len(),
            forall|i: int| 0 <= i < place ==> (#[trigger] row_refusal(sandbox@, activities@, i, now, seconds)) is None,
        decreases activities@.len() - place,
    ))]
    while place < activities.len() {
        let refusal = if !roster_entry_valid(
            sandbox,
            activities[place].sandbox_id.as_str(),
            !named_before(activities, place),
        ) {
            Some(InactivityPauseRefusal::InvalidAgentSet)
        } else {
            agent_activity_refusal(&activities[place], now, seconds)
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(refusal == row_refusal(sandbox@, activities@, place as int, now, seconds));
        }
        if refusal.is_some() {
            return refusal;
        }
        place += 1;
    }
    None
}

// Rule — A quiet pause needs an active Sandbox, a usable runtime and at least one live Agent, in this order. Then every row must be quiet.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures quiet_pause_rule(subject, activities@, now, seconds, refusal)))]
pub fn quiet_pause_refusal(
    subject: PauseSubject<'_>,
    activities: &[SandboxAgentActivity],
    now: u64,
    seconds: u64,
) -> Option<InactivityPauseRefusal> {
    let active = matches!(subject.status, SandboxStatus::Active);
    let usable = active && usable_runtime(subject.runtime);
    match quiet_header(active, usable, activities.len(), false) {
        Some(refusal) => Some(stored_refusal(refusal)),
        None => roster_activity_refusal(subject.sandbox, activities, now, seconds),
    }
}

// Rule — An inactivity pause first needs readable times, a threshold inside its bounds and a Sandbox that was idle for longer. Then the quiet pause decides.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures timed_pause_rule(subject, last_activity_at, activities@, now, seconds, bounds, refusal)))]
pub fn timed_pause_refusal(
    subject: PauseSubject<'_>,
    last_activity_at: &str,
    activities: &[SandboxAgentActivity],
    now: &str,
    seconds: u64,
    bounds: (u64, u64),
) -> Option<InactivityPauseRefusal> {
    let observed = read_time(now);
    let last = read_time(last_activity_at);
    if let Some(refusal) = inactivity_time_refusal(observed, last, seconds, bounds.0, bounds.1) {
        return Some(stored_refusal(refusal));
    }
    match observed {
        Some(now) => quiet_pause_refusal(subject, activities, now, seconds),
        None => Some(InactivityPauseRefusal::InvalidActivityTime),
    }
}

// Rule — A spend stop pauses an active Sandbox with a usable runtime at a known time when no row has a reason against it. It may have no live Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures platform_stop_rule(subject, activities@, now, admitted)))]
pub fn platform_stop_admitted(
    subject: PauseSubject<'_>,
    activities: &[SandboxAgentActivity],
    now: &str,
) -> bool {
    let Some(now) = read_time(now) else {
        return false;
    };
    let active = matches!(subject.status, SandboxStatus::Active);
    let usable = active && usable_runtime(subject.runtime);
    quiet_header(active, usable, activities.len(), true).is_none()
        && roster_activity_refusal(subject.sandbox, activities, now, 0).is_none()
}
