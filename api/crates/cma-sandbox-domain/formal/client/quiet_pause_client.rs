use cma_sandbox_domain::inactivity::quiet::*;
use cma_sandbox_domain::inactivity::refusal_form::*;
use cma_sandbox_domain::inactivity::{InactivityPauseRefusal, SandboxAgentActivity};
use cma_sandbox_domain::pause::QuietRefusal;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_types::resource_access::has_non_whitespace;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_stored_refusal() {
    let session = stored_refusal(QuietRefusal::OpenSession);
    let command = stored_refusal(QuietRefusal::PendingCommand);
    let recent = stored_refusal(QuietRefusal::RecentSandboxActivity);
    let ghost exact = session is OpenSession && command is PendingCommand && recent is RecentSandboxActivity;
    assert(exact); // checks stored_refusal_rule with quiet_pause_client::check_stored_refusal in idle_sandbox::each_quiet_refusal_keeps_its_name
}

pub fn check_live_work(lease: &u64, none: &[u64], one: &[u64])
    requires none@.len() == 0, one@.len() == 1,
{
    let free = live_work::<u64, u64, u64>(AgentStatus::Ready, true, None, None, none);
    let leased = live_work::<u64, u64, u64>(AgentStatus::Ready, true, Some(lease), None, one);
    let ended = live_work::<u64, u64, u64>(AgentStatus::Stopped, true, None, None, none);
    let ghost exact = free == Some(LiveWork { pending: false, stop_requested: false, queued: false })
        && leased == Some(LiveWork { pending: true, stop_requested: false, queued: true }) && ended is None;
    assert(exact); // checks live_work_rule with quiet_pause_client::check_live_work in idle_sandbox::a_live_agent_reports_its_open_work
}

pub open spec fn started(runtime: RuntimeBinding) -> bool {
    has_non_whitespace(runtime.runtime_id@) && time_of(runtime.bound_at@) is Some
}

pub fn check_usable_runtime(full: &RuntimeBinding, unversioned: &RuntimeBinding)
    requires
        started(*full), has_non_whitespace(full.runtime_version@),
        started(*unversioned), !has_non_whitespace(unversioned.runtime_version@),
{
    let known = usable_runtime(Some(full));
    let blank = usable_runtime(Some(unversioned));
    let absent = usable_runtime(None);
    let ghost exact = known && !blank && !absent;
    assert(exact); // checks usable_runtime_rule with quiet_pause_client::check_usable_runtime in idle_sandbox::a_usable_runtime_has_names_and_a_start
}

/// An Agent that is ready, has a conversation, no open work, and a log that ended at second 100.
pub open spec fn finished(activity: SandboxAgentActivity) -> bool {
    &&& activity.status is Ready && activity.active_turn is None
    &&& activity.conversation_id is Some && has_non_whitespace(activity.conversation_id->0@)
    &&& encode_utf8(activity.conversation_id->0@).len() == 9
    &&& activity.runtime_generation == Some(1u64) && activity.last_seq == 7
    &&& !activity.work_pending && !activity.queued_messages_present
    &&& !activity.external_activity_present && !activity.open_terminal_or_desktop_session
    &&& activity.newest_log is Some && activity.newest_log->0.seq == 7
    &&& activity.newest_log->0.agent_id.0@ == activity.agent_id.0@
    &&& activity.newest_log->0.activity_at is None && time_of(activity.newest_log->0.appended_at@) == Some(100u64)
}

pub fn check_agent_activity(quiet: &SandboxAgentActivity, stopping: &SandboxAgentActivity)
    requires finished(*quiet), !quiet.stop_requested, finished(*stopping), stopping.stop_requested,
{
    let old = agent_activity_refusal(quiet, 111, 10);
    let recent = agent_activity_refusal(quiet, 110, 10);
    let stopped = agent_activity_refusal(stopping, 111, 10);
    let ghost exact = old is None && recent == Some(InactivityPauseRefusal::RecentAgentActivity)
        && stopped == Some(InactivityPauseRefusal::PendingAgentWork);
    assert(exact); // checks agent_activity_rule with quiet_pause_client::check_agent_activity in idle_sandbox::the_first_reason_of_an_agent_decides
}

pub fn check_roster_activity(sandbox: &str, other: &str, one: &[SandboxAgentActivity], twice: &[SandboxAgentActivity])
    requires
        other@ != sandbox@,
        one@.len() == 1, finished(one@[0]), !one@[0].stop_requested, one@[0].sandbox_id.0@ == sandbox@,
        twice@.len() == 2, twice@[0] == one@[0], twice@[1] == one@[0],
{
    let quiet = roster_activity_refusal(sandbox, one, 111, 10);
    let foreign = roster_activity_refusal(other, one, 111, 10);
    let repeated = roster_activity_refusal(sandbox, twice, 111, 10);
    proof {
        assert(row_refusal(sandbox@, one@, 0, 111, 10) is None);
        assert(row_refusal(other@, one@, 0, 111, 10) == Some(InactivityPauseRefusal::InvalidAgentSet));
        assert(row_refusal(sandbox@, twice@, 0, 111, 10) is None);
        assert(!first_named(twice@, 1)) by { assert(twice@[0].agent_id.0@ == twice@[1].agent_id.0@); }
        assert(row_refusal(sandbox@, twice@, 1, 111, 10) == Some(InactivityPauseRefusal::InvalidAgentSet));
    }
    let ghost exact = quiet is None && foreign == Some(InactivityPauseRefusal::InvalidAgentSet)
        && repeated == Some(InactivityPauseRefusal::InvalidAgentSet);
    assert(exact); // checks roster_activity_rule with quiet_pause_client::check_roster_activity in idle_sandbox::a_list_names_each_own_agent_once
}

pub fn check_quiet_pause(running: PauseSubject<'_>, paused: PauseSubject<'_>, none: &[SandboxAgentActivity])
    requires
        running.status is Active, usable(running.runtime), paused.status is Paused, none@.len() == 0,
{
    let empty = quiet_pause_refusal(running, none, 111, 10);
    let stopped = quiet_pause_refusal(paused, none, 111, 10);
    let ghost exact = empty == Some(InactivityPauseRefusal::NoLiveAgents)
        && stopped == Some(InactivityPauseRefusal::SandboxNotActive);
    assert(exact); // checks quiet_pause_rule with quiet_pause_client::check_quiet_pause in idle_sandbox::a_quiet_pause_needs_a_running_sandbox
}

pub fn check_timed_pause(subject: PauseSubject<'_>, now: &str, last: &str, none: &[SandboxAgentActivity])
    requires
        time_of(now@) == Some(1_000u64), time_of(last@) == Some(100u64),
        subject.status is Paused, none@.len() == 0,
{
    let recent = timed_pause_refusal(subject, last, none, now, 900, (60, 3_600));
    let outside = timed_pause_refusal(subject, last, none, now, 3_601, (60, 3_600));
    let passed = timed_pause_refusal(subject, last, none, now, 899, (60, 3_600));
    let ghost exact = recent == Some(InactivityPauseRefusal::RecentSandboxActivity)
        && outside == Some(InactivityPauseRefusal::PolicyChanged)
        && passed == Some(InactivityPauseRefusal::SandboxNotActive);
    assert(exact); // checks timed_pause_rule with quiet_pause_client::check_timed_pause in idle_sandbox::an_inactivity_pause_needs_a_passed_threshold
}

pub fn check_platform_stop(running: PauseSubject<'_>, paused: PauseSubject<'_>, now: &str, unread: &str, none: &[SandboxAgentActivity])
    requires
        running.status is Active, usable(running.runtime), paused.status is Paused,
        time_of(now@) is Some, time_of(unread@) is None, none@.len() == 0,
{
    let empty = platform_stop_admitted(running, none, now);
    let stopped = platform_stop_admitted(paused, none, now);
    let untimed = platform_stop_admitted(running, none, unread);
    let ghost exact = empty && !stopped && !untimed;
    assert(exact); // checks platform_stop_rule with quiet_pause_client::check_platform_stop in idle_sandbox::a_spend_stop_pauses_an_empty_sandbox
}

pub fn check_refusal_form() {
    let session = refusal_form(InactivityPauseRefusal::OpenSession);
    let command = refusal_form(InactivityPauseRefusal::PendingCommand);
    let ghost exact = session.0 == 9 && session.1@ == "open_session"@ && command.0 == 23 && command.1@ == "pending_command"@;
    assert(exact); // checks refusal_form_rule with quiet_pause_client::check_refusal_form in idle_sandbox::each_refusal_keeps_its_stored_form
}

} // verus!
