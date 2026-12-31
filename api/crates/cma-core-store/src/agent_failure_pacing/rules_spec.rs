verus! {

pub open spec fn pacing_text(value: Option<&str>) -> Option<Seq<char>> {
    match value { Some(text) => Some(text@), None => None }
}

pub open spec fn pacing_command_counter_rule(stored: CommandCounter, result: Option<u64>) -> bool {
    match stored {
        CommandCounter::Absent => result == Some(0u64),
        CommandCounter::Signed(value) => if value >= 0 {
            result matches Some(counter) && counter as int == value as int
        } else {
            result is None
        },
        CommandCounter::Other => result is None,
    }
}

pub open spec fn pacing_class_rule(class: &str, result: bool) -> bool {
    result <==> class@ == "agent_runtime_unavailable"@ || class@ == "agent_parent_not_ready"@
}

pub open spec fn pacing_evidence_rule(logs: usize, repeated: bool, result: Option<FailureEvidence>) -> bool {
    match result {
        Some(FailureEvidence::PublishedLog) => logs == 1 && !repeated,
        Some(FailureEvidence::RepeatedMarker) => logs == 0 && repeated,
        None => logs > 1 || (logs == 1 <==> repeated),
    }
}

pub open spec fn pacing_failure_step_rule(kind: Option<&str>, step: Option<&str>, result: bool) -> bool {
    result <==> pacing_text(kind) == Some("work_step_failed"@) && pacing_text(step) == Some("publish_connection"@)
}

// The first delay is the Agent's own backoff. A longer one already waits without a hint.
pub open spec fn pacing_base_rule(retry: &FailedRetry, result: Option<u64>) -> bool {
    let paced = {
        &&& pacing_class_rule(retry.class, true) && retry.reattachable && !retry.leased
        &&& retry.appended_at matches Some(appended) && retry.ready_at matches Some(ready)
            && appended < ready && ready - appended < 300
    };
    match result {
        Some(base) => paced && base as int == retry.ready_at->0 as int - retry.appended_at->0 as int,
        None => !paced,
    }
}

pub open spec fn pacing_continues(
    previous: StoredPacing, class: &str, observed: &ObservedParents, next_revision: u64, next_attempts: u32,
) -> bool {
    &&& previous.class@ == class@ && previous.parents == *observed && previous.repeats <= 4
    &&& previous.agent_revision as int + 2 == next_revision as int
    &&& previous.attempts as int + 1 == next_attempts as int
}

pub open spec fn pacing_repeats_rule(
    previous: Option<StoredPacing>, class: &str, observed: &ObservedParents, next_revision: u64,
    next_attempts: u32, result: u32,
) -> bool {
    let continued = previous matches Some(kept)
        && pacing_continues(kept, class, observed, next_revision, next_attempts);
    result as int == if !continued { 0int }
        else if previous->0.repeats < 4 { previous->0.repeats + 1 }
        else { 4 }
}

pub open spec fn pacing_doubled(base: u64, repeats: u32) -> int {
    if repeats == 0 { base as int }
    else if repeats == 1 { 2 * base }
    else if repeats == 2 { 4 * base }
    else if repeats == 3 { 8 * base }
    else { 16 * base }
}

pub open spec fn pacing_delay_rule(base: u64, repeats: u32, result: u64) -> bool {
    result as int == if pacing_doubled(base, repeats) < 300 { pacing_doubled(base, repeats) } else { 300 }
}

pub open spec fn pacing_applies_rule(
    pacing: &StoredPacing, work: &PacedWork, now: Option<u64>, result: bool,
) -> bool {
    result <==> {
        &&& pacing_class_rule(pacing.class, true) && work.reattachable && pacing.repeats <= 4
        &&& pacing.ready_at@ == work.ready_at@ && pacing.attempts == work.attempts
        &&& now matches Some(now) && pacing.until matches Some(until) && now < until && until - now <= 300
    }
}

pub open spec fn pacing_agent_unchanged_rule(
    pacing: &StoredPacing, agent_revision: u64, command_generation: Option<u64>, result: bool,
) -> bool {
    result <==> pacing.agent_revision == agent_revision
        && command_generation == Some(pacing.parents.command_generation)
}

pub open spec fn pacing_parent_unchanged_rule(
    observed: i64, envelope: Option<i64>, record: Option<i64>, result: bool,
) -> bool {
    result <==> envelope == Some(observed) && record == Some(observed)
}

pub open spec fn pacing_latest_rule(now: &str, seconds: Option<u64>, result: LatestDelay) -> bool {
    match (seconds, result) {
        (Some(seconds), LatestDelay::Second(end)) =>
            end as int == if seconds + 300 < u64::MAX { seconds + 300 } else { u64::MAX as int },
        (None, LatestDelay::Unread(kept)) => kept@ == now@,
        _ => false,
    }
}

pub open spec fn paced_ready_rule<T>(decision: Decision, stored: T, now: T, ready: Option<T>) -> bool {
    match decision {
        Decision::Ordinary => ready == Some(stored),
        Decision::Wake => ready == Some(now),
        Decision::Hold => ready is None,
    }
}

}
