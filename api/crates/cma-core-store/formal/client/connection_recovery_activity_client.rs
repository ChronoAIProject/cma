use cma_core_store::connection_recovery_activity::rules::*;
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn idle<'a>() -> (work: RecoveryWork<'a>)
    ensures
        !work.stop_requested && !work.active_turn && work.queued_messages == 0,
        work.first_message is None && work.operation is None && work.skills@.len() == 0,
{
    RecoveryWork {
        stop_requested: false, active_turn: false, queued_messages: 0, first_message: None, operation: None, skills: &[],
    }
}

fn restarting<'a>(lease: &'a ActiveOpLease) -> (agent: RecoveryAgent<'a>)
    ensures
        agent.id == "agent-a" && agent.status is Restarting && agent.lease == Some(lease),
        agent.conversation == Some("talk-a") && agent.generation == Some(3u64) && agent.last_seq == 40,
        agent.ready_at == "12:00" && reconnection_quiet_rule(&agent.work, true),
{
    RecoveryAgent {
        id: "agent-a", status: AgentStatus::Restarting, lease: Some(lease), work: idle(),
        conversation: Some("talk-a"), generation: Some(3), last_seq: 40, ready_at: "12:00",
    }
}

fn completion<'a>(seq: u64, seconds: u64) -> (entry: RecoveryEntry<'a>)
    ensures
        entry.agent == "agent-a" && entry.seq == seq && entry.appended_at == "12:05",
        entry.appended_seconds == Some(seconds),
        entry.kind == Some("work_step_completed") && entry.step == Some("publish_connection"),
{
    RecoveryEntry {
        agent: "agent-a", seq, appended_at: "12:05", appended_seconds: Some(seconds),
        kind: Some("work_step_completed"), step: Some("publish_connection"),
    }
}

fn pending_work_is_not_quiet() {
    let rest = idle();
    let skills = [RecoverySkill::Installed, RecoverySkill::Pending];
    let settled = quiet(&RecoveryWork {
        first_message: Some(RecoveryMessage::Failed), operation: Some(RecoveryOperation::RuntimeLost), ..rest });
    let skill = quiet(&RecoveryWork { skills: &skills, ..rest });
    let stop = quiet(&RecoveryWork { stop_requested: true, ..rest });
    let turn = quiet(&RecoveryWork { active_turn: true, ..rest });
    let queued = quiet(&RecoveryWork { queued_messages: 1, ..rest });
    let first = quiet(&RecoveryWork { first_message: Some(RecoveryMessage::ExecutionObserved), ..rest });
    let command = quiet(&RecoveryWork { operation: Some(RecoveryOperation::RecoveryRequired), ..rest });
    proof { assert(skills@[1] is Pending); }
    assert(settled && !skill && !stop && !turn && !queued && !first && !command); // checks reconnection_quiet_rule with connection_recovery_activity_client::pending_work_is_not_quiet in connection_recovery_activity::pending_work_keeps_the_material_clock_running
}

fn only_an_executing_restart_schedules(restart: &ActiveOpLease, waiting: &ActiveOpLease)
    requires
        lease_facts(restart).1 is RestartAgent, lease_facts(restart).2 == 9, lease_facts(restart).7 is Executing,
        lease_facts(waiting).1 is RestartAgent, !(lease_facts(waiting).7 is Executing),
{
    let agent = restarting(restart);
    let exact = schedule(&agent);
    let early = schedule(&RecoveryAgent { lease: Some(waiting), ..agent });
    let ready = schedule(&RecoveryAgent { status: AgentStatus::Ready, ..agent });
    let unbound = schedule(&RecoveryAgent { conversation: None, ..agent });
    let released = schedule(&RecoveryAgent { lease: None, ..agent });
    assert((exact matches Some(s) && s.conversation@ == "talk-a"@ && s.generation == 3 && s.previous_seq == 40 && s.fence == 9 && s.due_at@ == "12:00"@) && early is None && ready is None && unbound is None && released is None); // checks reconnection_schedule_rule with connection_recovery_activity_client::only_an_executing_restart_schedules in connection_recovery_activity::only_the_scheduled_completion_carries_the_clock
}

fn other_history_is_not_a_connection() {
    let entry = completion(41, 9);
    let exact = connection_completion(&entry);
    let step = connection_completion(&RecoveryEntry { step: Some("close_process"), ..entry });
    let kind = connection_completion(&RecoveryEntry { kind: Some("work_step_started"), ..entry });
    let plain = connection_completion(&RecoveryEntry { kind: None, step: None, ..entry });
    proof {
        reveal_strlit("publish_connection"); reveal_strlit("close_process");
        reveal_strlit("work_step_completed"); reveal_strlit("work_step_started");
        assert("publish_connection"@.len() != "close_process"@.len());
        assert("work_step_completed"@.len() != "work_step_started"@.len());
    }
    assert(exact && !step && !kind && !plain); // checks reconnection_completion_rule with connection_recovery_activity_client::other_history_is_not_a_connection in connection_recovery_activity::only_the_historical_connection_step_is_recognized
}

fn the_clock_belongs_to_the_verified_head(lease: &ActiveOpLease) {
    let agent = restarting(lease);
    let head = completion(40, 500);
    let clock = RecoveryClock {
        conversation: "talk-a", generation: 3, seq: 40, appended_at: "12:05", activity_seconds: Some(500) };
    let position = RecoveryPosition {
        id: agent.id, conversation: agent.conversation, generation: agent.generation, last_seq: agent.last_seq,
    };
    let exact = clock_matches(&position, &head, &clock);
    let later = clock_matches(&position, &head, &RecoveryClock { activity_seconds: Some(501), ..clock });
    let unread = clock_matches(&position, &head, &RecoveryClock { activity_seconds: None, ..clock });
    let rebuilt = clock_matches(&position, &head, &RecoveryClock { generation: 4, ..clock });
    let moved = clock_matches(&RecoveryPosition { last_seq: 41, ..position }, &head, &clock);
    let older = clock_matches(&position, &head, &RecoveryClock { seq: 39, ..clock });
    assert(exact && !later && !unread && !rebuilt && !moved && !older); // checks reconnection_clock_rule with connection_recovery_activity_client::the_clock_belongs_to_the_verified_head in connection_recovery_activity::the_retained_clock_belongs_to_the_verified_head
}

fn every_schedule_field_is_retained() {
    let schedule = RecoverySchedule { conversation: "talk-a", generation: 3, previous_seq: 40, fence: 9, due_at: "12:00" };
    let exact = schedule_retained(Some(schedule), &schedule);
    let fence = schedule_retained(Some(RecoverySchedule { fence: 8, ..schedule }), &schedule);
    let seq = schedule_retained(Some(RecoverySchedule { previous_seq: 39, ..schedule }), &schedule);
    let generation = schedule_retained(Some(RecoverySchedule { generation: 2, ..schedule }), &schedule);
    let due = schedule_retained(Some(RecoverySchedule { due_at: "12:000", ..schedule }), &schedule);
    let absent = schedule_retained(None, &schedule);
    proof { reveal_strlit("12:00"); reveal_strlit("12:000"); assert("12:00"@.len() != "12:000"@.len()); }
    assert(exact && !fence && !seq && !generation && !due && !absent); // checks reconnection_schedule_retained_rule with connection_recovery_activity_client::every_schedule_field_is_retained in connection_recovery_activity::only_the_scheduled_completion_carries_the_clock
}

fn one_completion_ends_the_scheduled_restart(restart: &ActiveOpLease)
    requires lease_facts(restart).1 is RestartAgent, lease_facts(restart).2 == 9, lease_facts(restart).7 is Executing,
{
    let current = restarting(restart);
    let next = RecoveryAgent { status: AgentStatus::Ready, lease: None, last_seq: 41, ..current };
    let stored = RecoverySchedule { conversation: "talk-a", generation: 3, previous_seq: 40, fence: 9, due_at: "12:00" };
    let (head, entry) = (completion(40, 500), completion(41, 600));
    let clock = RecoveryClock {
        conversation: "talk-a", generation: 3, seq: 40, appended_at: "12:05", activity_seconds: Some(200) };
    let carried = completed_publication(&current, &next, Some(stored), &head, &entry, Some(clock));
    let first = completed_publication(&current, &next, Some(stored), &head, &entry, None);
    let lost = completed_publication(&current, &next, None, &head, &entry, Some(clock));
    let held = completed_publication(&current, &RecoveryAgent { lease: Some(restart), ..next }, Some(stored), &head, &entry, None);
    let backward = completed_publication(&current, &next, Some(stored), &head, &completion(41, 499), None);
    let skipped = completed_publication(&current, &next, Some(stored), &head, &completion(42, 600), None);
    let foreign = completed_publication(
        &current, &next, Some(stored), &RecoveryEntry { seq: 39, ..head }, &entry, None);
    assert((carried matches Some((s, activity)) && s.fence == 9 && activity is Carried) && (first matches Some((_, activity)) && activity is PreviousEntry) && lost is None && held is None && backward is None && skipped is None && foreign is None); // checks reconnection_publication_rule with connection_recovery_activity_client::one_completion_ends_the_scheduled_restart in connection_recovery_activity::only_the_scheduled_completion_carries_the_clock
}

}
