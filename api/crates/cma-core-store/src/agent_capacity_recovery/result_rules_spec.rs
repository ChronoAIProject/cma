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

}
