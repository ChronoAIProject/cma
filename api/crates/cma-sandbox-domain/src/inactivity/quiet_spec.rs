use cma_types::clock::checked::timestamp;
use cma_types::resource_access::has_non_whitespace;

verus! {

pub open spec fn time_of(text: Seq<char>) -> Option<u64> {
    choose|seconds: Option<u64>| timestamp(vstd::utf8::encode_utf8(text), seconds)
}

pub open spec fn passed(now: u64, at: Option<u64>, seconds: u64) -> bool {
    at is Some && now > at->0 + seconds
}

pub open spec fn stored_refusal_rule(refusal: QuietRefusal, stored: InactivityPauseRefusal) -> bool {
    match refusal {
        QuietRefusal::SandboxNotActive => stored is SandboxNotActive,
        QuietRefusal::InvalidRuntime => stored is InvalidRuntime,
        QuietRefusal::NoLiveAgents => stored is NoLiveAgents,
        QuietRefusal::AgentNotQuiet => stored is AgentNotQuiet,
        QuietRefusal::MissingConversation => stored is MissingConversation,
        QuietRefusal::PendingAgentWork => stored is PendingAgentWork,
        QuietRefusal::PendingCommand => stored is PendingCommand,
        QuietRefusal::OpenSession => stored is OpenSession,
        QuietRefusal::MissingLogEvidence => stored is MissingLogEvidence,
        QuietRefusal::InvalidLogEvidence => stored is InvalidLogEvidence,
        QuietRefusal::RecentAgentActivity => stored is RecentAgentActivity,
        QuietRefusal::InvalidActivityTime => stored is InvalidActivityTime,
        QuietRefusal::PolicyChanged => stored is PolicyChanged,
        QuietRefusal::RecentSandboxActivity => stored is RecentSandboxActivity,
    }
}

pub open spec fn live_work_rule<Lease, Reason, Message>(
    status: AgentStatus, settled: bool, lease: Option<&Lease>, stop: Option<&Reason>, queued: Seq<Message>,
    work: Option<LiveWork>,
) -> bool {
    let live = status is Starting || status is Ready || status is Working || status is WaitingApproval || status is Paused;
    match work {
        None => !live,
        Some(work) => {
            &&& live
            &&& work.pending == (!settled || lease is Some)
            &&& work.stop_requested == stop is Some
            &&& work.queued == (queued.len() > 0)
        }
    }
}

pub open spec fn usable(runtime: Option<&RuntimeBinding>) -> bool {
    &&& runtime is Some
    &&& has_non_whitespace(runtime->0.runtime_id@)
    &&& has_non_whitespace(runtime->0.runtime_version@)
    &&& time_of(runtime->0.bound_at@) is Some
}

pub open spec fn usable_runtime_rule(runtime: Option<&RuntimeBinding>, result: bool) -> bool {
    result == usable(runtime)
}

pub open spec fn conversation_known(activity: SandboxAgentActivity) -> bool {
    &&& activity.conversation_id is Some
    &&& has_non_whitespace(activity.conversation_id->0@)
    &&& vstd::utf8::encode_utf8(activity.conversation_id->0@).len() <= 512
    &&& activity.runtime_generation is Some && activity.runtime_generation->0 > 0
    &&& activity.last_seq > 0
}

pub open spec fn log_is_current(activity: SandboxAgentActivity) -> bool {
    let log = activity.newest_log->0;
    let appended = time_of(log.appended_at@);
    &&& log.agent_id.0@ == activity.agent_id.0@
    &&& log.seq == activity.last_seq
    &&& appended is Some
    &&& log.activity_at is Some ==> time_of(log.activity_at->0@) is Some && time_of(log.activity_at->0@)->0 <= appended->0
}

pub open spec fn last_activity(activity: SandboxAgentActivity) -> Option<u64> {
    let log = activity.newest_log->0;
    if log.activity_at is Some { time_of(log.activity_at->0@) } else { time_of(log.appended_at@) }
}

pub open spec fn agent_refusal(activity: SandboxAgentActivity, now: u64, seconds: u64) -> Option<InactivityPauseRefusal> {
    if !(activity.status is Ready || activity.status is Paused) {
        Some(InactivityPauseRefusal::AgentNotQuiet)
    } else if !conversation_known(activity) {
        Some(InactivityPauseRefusal::MissingConversation)
    } else if activity.active_turn is Some || activity.work_pending || activity.stop_requested || activity.queued_messages_present {
        Some(InactivityPauseRefusal::PendingAgentWork)
    } else if activity.external_activity_present {
        Some(InactivityPauseRefusal::PendingCommand)
    } else if activity.open_terminal_or_desktop_session {
        Some(InactivityPauseRefusal::OpenSession)
    } else if activity.newest_log is None {
        Some(InactivityPauseRefusal::MissingLogEvidence)
    } else if !log_is_current(activity) {
        Some(InactivityPauseRefusal::InvalidLogEvidence)
    } else if !passed(now, last_activity(activity), seconds) {
        Some(InactivityPauseRefusal::RecentAgentActivity)
    } else {
        None
    }
}

pub open spec fn agent_activity_rule(
    activity: SandboxAgentActivity, now: u64, seconds: u64, refusal: Option<InactivityPauseRefusal>,
) -> bool {
    refusal == agent_refusal(activity, now, seconds)
}

pub open spec fn first_named(activities: Seq<SandboxAgentActivity>, place: int) -> bool {
    forall|i: int| 0 <= i < place ==> (#[trigger] activities[i]).agent_id.0@ != activities[place].agent_id.0@
}

pub open spec fn row_refusal(
    sandbox: Seq<char>, activities: Seq<SandboxAgentActivity>, place: int, now: u64, seconds: u64,
) -> Option<InactivityPauseRefusal> {
    if activities[place].sandbox_id.0@ == sandbox && first_named(activities, place) {
        agent_refusal(activities[place], now, seconds)
    } else {
        Some(InactivityPauseRefusal::InvalidAgentSet)
    }
}

pub open spec fn rows_quiet(
    sandbox: Seq<char>, activities: Seq<SandboxAgentActivity>, end: int, now: u64, seconds: u64,
) -> bool {
    forall|i: int| 0 <= i < end ==> (#[trigger] row_refusal(sandbox, activities, i, now, seconds)) is None
}

pub open spec fn roster_activity_rule(
    sandbox: &str, activities: Seq<SandboxAgentActivity>, now: u64, seconds: u64, refusal: Option<InactivityPauseRefusal>,
) -> bool {
    match refusal {
        None => rows_quiet(sandbox@, activities, activities.len() as int, now, seconds),
        Some(_) => exists|i: int| 0 <= i < activities.len()
            && #[trigger] row_refusal(sandbox@, activities, i, now, seconds) == refusal
            && rows_quiet(sandbox@, activities, i, now, seconds),
    }
}

pub open spec fn header_refusal(subject: PauseSubject<'_>, agents: nat, empty_allowed: bool) -> Option<InactivityPauseRefusal> {
    if !(subject.status is Active) {
        Some(InactivityPauseRefusal::SandboxNotActive)
    } else if !usable(subject.runtime) {
        Some(InactivityPauseRefusal::InvalidRuntime)
    } else if agents == 0 && !empty_allowed {
        Some(InactivityPauseRefusal::NoLiveAgents)
    } else {
        None
    }
}

pub open spec fn quiet_pause_rule(
    subject: PauseSubject<'_>, activities: Seq<SandboxAgentActivity>, now: u64, seconds: u64,
    refusal: Option<InactivityPauseRefusal>,
) -> bool {
    let header = header_refusal(subject, activities.len(), false);
    if header is Some {
        refusal == header
    } else {
        roster_activity_rule(subject.sandbox, activities, now, seconds, refusal)
    }
}

pub open spec fn timed_pause_rule(
    subject: PauseSubject<'_>, last_activity_at: &str, activities: Seq<SandboxAgentActivity>, now: &str, seconds: u64,
    bounds: (u64, u64), refusal: Option<InactivityPauseRefusal>,
) -> bool {
    let observed = time_of(now@);
    let last = time_of(last_activity_at@);
    if observed is None || last is None {
        refusal == Some(InactivityPauseRefusal::InvalidActivityTime)
    } else if !(bounds.0 <= seconds <= bounds.1) {
        refusal == Some(InactivityPauseRefusal::PolicyChanged)
    } else if !passed(observed->0, last, seconds) {
        refusal == Some(InactivityPauseRefusal::RecentSandboxActivity)
    } else {
        quiet_pause_rule(subject, activities, observed->0, seconds, refusal)
    }
}

pub open spec fn platform_stop_rule(
    subject: PauseSubject<'_>, activities: Seq<SandboxAgentActivity>, now: &str, admitted: bool,
) -> bool {
    let observed = time_of(now@);
    admitted == (observed is Some
        && header_refusal(subject, activities.len(), true) is None
        && rows_quiet(subject.sandbox@, activities, activities.len() as int, observed->0, 0))
}

} // verus!
