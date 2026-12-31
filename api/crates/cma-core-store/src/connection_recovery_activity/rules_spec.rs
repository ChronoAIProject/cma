use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn reconnection_text(value: Option<&str>) -> Option<Seq<char>> {
    match value { Some(text) => Some(text@), None => None }
}

// Accepted first messages and unresolved commands keep the material clock running.
pub open spec fn reconnection_quiet_rule(work: &RecoveryWork, result: bool) -> bool {
    result <==> {
        &&& !work.stop_requested && !work.active_turn && work.queued_messages == 0
        &&& work.first_message matches Some(state) ==> state is Completed || state is Failed
        &&& work.operation matches Some(state) ==>
            state is ExecutionObserved || state is PreWriteFailed || state is RuntimeLost
        &&& forall |i: int| 0 <= i < work.skills@.len() ==> !(#[trigger] work.skills@[i] is Pending)
    }
}

pub open spec fn reconnection_scheduled(agent: &RecoveryAgent) -> bool {
    &&& agent.status is Restarting && reconnection_quiet_rule(&agent.work, true)
    &&& agent.lease matches Some(lease) && lease_facts(lease).1 is RestartAgent && lease_facts(lease).7 is Executing
    &&& agent.conversation is Some && agent.generation is Some
}

pub open spec fn reconnection_schedule_rule(agent: &RecoveryAgent, result: Option<RecoverySchedule>) -> bool {
    match result {
        None => !reconnection_scheduled(agent),
        Some(schedule) => {
            &&& reconnection_scheduled(agent)
            &&& reconnection_text(agent.conversation) == Some(schedule.conversation@)
            &&& agent.generation == Some(schedule.generation)
            &&& schedule.previous_seq == agent.last_seq && schedule.due_at@ == agent.ready_at@
            &&& agent.lease matches Some(lease) && schedule.fence == lease_facts(lease).2
        },
    }
}

pub open spec fn reconnection_completion_rule(entry: &RecoveryEntry, result: bool) -> bool {
    result <==> reconnection_text(entry.kind) == Some("work_step_completed"@)
        && reconnection_text(entry.step) == Some("publish_connection"@)
}

pub open spec fn reconnection_clock_rule(
    position: &RecoveryPosition, head: &RecoveryEntry, clock: &RecoveryClock, result: bool,
) -> bool {
    result <==> {
        &&& reconnection_completion_rule(head, true) && head.agent@ == position.id@ && head.seq == position.last_seq
        &&& clock.seq == head.seq && clock.appended_at@ == head.appended_at@
        &&& reconnection_text(position.conversation) == Some(clock.conversation@)
            && position.generation == Some(clock.generation)
        &&& clock.activity_seconds matches Some(activity) && head.appended_seconds matches Some(appended)
            && activity <= appended
    }
}

pub open spec fn reconnection_schedule_retained_rule(
    stored: Option<RecoverySchedule>, current: &RecoverySchedule, result: bool,
) -> bool {
    result <==> (stored matches Some(stored) && stored.conversation@ == current.conversation@
        && stored.due_at@ == current.due_at@ && (stored.generation, stored.previous_seq, stored.fence)
            == (current.generation, current.previous_seq, current.fence))
}

pub open spec fn reconnection_position<'a>(agent: &RecoveryAgent<'a>) -> RecoveryPosition<'a> {
    RecoveryPosition {
        id: agent.id, conversation: agent.conversation, generation: agent.generation, last_seq: agent.last_seq,
    }
}

// The reopened Agent is settled in the same conversation, and exactly its completion follows the scheduled head.
pub open spec fn reconnection_completed(
    current: &RecoveryAgent, next: &RecoveryAgent, stored: Option<RecoverySchedule>,
    previous: &RecoveryEntry, entry: &RecoveryEntry,
) -> bool {
    &&& reconnection_scheduled(current) && next.status is Ready && next.lease is None && reconnection_quiet_rule(&next.work, true)
    &&& stored matches Some(kept) && reconnection_schedule_rule(current, Some(kept))
    &&& reconnection_text(next.conversation) == reconnection_text(current.conversation) && next.generation == current.generation
    &&& previous.agent@ == current.id@ && previous.seq == current.last_seq
    &&& entry.seq == next.last_seq && reconnection_completion_rule(entry, true)
    &&& previous.appended_seconds matches Some(before) && entry.appended_seconds matches Some(after) && before <= after
}

pub open spec fn reconnection_publication_rule(
    current: &RecoveryAgent, next: &RecoveryAgent, stored: Option<RecoverySchedule>,
    previous: &RecoveryEntry, entry: &RecoveryEntry, clock: Option<RecoveryClock>,
    result: Option<(RecoverySchedule, RecoveryActivity)>,
) -> bool {
    match result {
        None => !reconnection_completed(current, next, stored, previous, entry),
        Some((schedule, activity)) => {
            &&& reconnection_completed(current, next, stored, previous, entry)
            &&& reconnection_schedule_rule(current, Some(schedule))
            &&& (activity is Carried <==> (clock matches Some(clock) && reconnection_clock_rule(&reconnection_position(current), previous, &clock, true)))
        },
    }
}

}
