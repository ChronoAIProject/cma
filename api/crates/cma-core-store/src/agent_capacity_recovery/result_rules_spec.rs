use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn recovery_identity_result(agent: RecoveryIdentity, request: RecoveryIdentity, result: bool) -> bool {
    result == ((agent.agent@, agent.key@, agent.fingerprint@) == (request.agent@, request.key@, request.fingerprint@))
}

pub open spec fn recovery_result_bounds_result(facts: RecoveryResultFacts, failure_seq: u64, result: bool) -> bool {
    let numbers_valid = 0 < facts.revision <= i64::MAX as u64 && failure_seq <= facts.through <= 9_007_199_254_740_991u64;
    result == (numbers_valid && facts.published_at.spec_bytes().len() <= 64)
}

pub open spec fn recovery_result_completion_time_result(
    published_at: &str, phase: ResultPhase, completed_at: Option<&str>, allowed: bool,
) -> bool {
    allowed == (phase is Completed ==> (completed_at matches Some(value) && value@ == published_at@))
}

pub open spec fn recovery_result_publication_result(result_fields: RecoveryResultFacts, publication: RecoveryPublication, phase: ResultPhase, result: bool) -> bool {
    let same_postimage = publication.result_revision as int == result_fields.revision as int
        && publication.last_seq as int == result_fields.through as int
        && publication.appended_at@ == result_fields.published_at@;
    let events = if phase is Completed { 1int } else { 0int };
    result == (same_postimage
        && publication.expected_revision as int + 1 == publication.result_revision as int
        && publication.last_seq as int - publication.expected_seq as int == events)
}

pub open spec fn recovery_result_log_result(facts: RecoveryResultFacts, phase: ResultPhase, agent: &str, active_turn: Option<u64>, logs: RecoveryLogBatch, result: bool) -> bool {
    let exact_completion = logs matches RecoveryLogBatch::OneStatus(entry)
        && (entry.agent@, entry.sequence, entry.appended_at@, entry.from@)
            == (agent@, facts.through, facts.published_at@, "failed"@)
        && (if active_turn.is_none() { entry.to@ == "ready"@ }
            else { entry.to@ == "working"@ || entry.to@ == "waiting_approval"@ });
    result == (if phase is Completed { exact_completion } else { logs is Empty })
}

#[verifier::prophetic]
pub open spec fn recovery_result_accepted_rule<T, P: FnOnce() -> Option<T>>(
    agent: RetainedDigest, logs: RetainedDigest, facts: RecoveryResultFacts, failure_seq: u64,
    published: P, phase: ResultPhase, completed_at: Option<&str>, result: bool,
) -> bool {
    let digests = (agent.generic, agent.bytes@.len()) == (true, 32nat) && (logs.generic, logs.bytes@.len()) == (true, 32nat);
    if digests && recovery_result_bounds_result(facts, failure_seq, true) {
        exists |time: Option<T>| #[trigger] published.ensures((), time)
            && result == (time is Some
                && recovery_result_completion_time_result(facts.published_at, phase, completed_at, true))
    } else {
        !result
    }
}

#[verifier::prophetic]
pub open spec fn recovery_publication_accepted_rule<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    stored: &'a T, computed: &'a T, equal: F, facts: RecoveryResultFacts,
    publication: RecoveryPublication, phase: ResultPhase, result: bool,
) -> bool {
    exists |same: bool| #[trigger] equal.ensures((stored, computed), same)
        && result == (same && recovery_result_publication_result(facts, publication, phase, true))
}

// The time is read only behind both digests and the bounds.
pub open spec fn recovery_result_time_asked(
    agent: RetainedDigest, logs: RetainedDigest, facts: RecoveryResultFacts, failure_seq: u64,
) -> bool {
    agent.generic && agent.bytes@.len() == 32 && logs.generic && logs.bytes@.len() == 32
        && recovery_result_bounds_result(facts, failure_seq, true)
}

// The stored time is read with one result.
#[verifier::prophetic]
pub open spec fn single_time_answer<T, P: FnOnce() -> Option<T>>(published: P) -> bool {
    forall |a: Option<T>, b: Option<T>| #[trigger] published.ensures((), a) && #[trigger] published.ensures((), b) ==> a == b
}

// The comparison of the two digests has one answer.
#[verifier::prophetic]
pub open spec fn single_publication_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(equal: F, stored: &'a T, computed: &'a T) -> bool {
    !(equal.ensures((stored, computed), true) && equal.ensures((stored, computed), false))
}

}
