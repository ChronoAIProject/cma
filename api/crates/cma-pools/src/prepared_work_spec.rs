verus! {

pub open spec fn prepared_write_matched_rule(count: u64, result: bool) -> bool {
    result <==> count == 1
}

pub open spec fn prepared_timestamp_millis_rule(seconds: Option<u64>, result: Option<i64>) -> bool {
    &&& result is Some <==> seconds is Some && (seconds->Some_0 as int) * 1000 <= i64::MAX
    &&& result is Some ==> result->Some_0 as int == (seconds->Some_0 as int) * 1000
}

pub open spec fn prepared_completion_plan_rule(
    current: WarmSandboxState,
    next: WarmSandboxState,
    held_revision: u64,
    next_revision: u64,
    evidence: PreparedCompletionEvidence,
    result: Option<PreparedWorkCompletion>,
) -> bool {
    let admissible = evidence.same_id && evidence.same_plan && evidence.same_creation_time
        && held_revision == next_revision && next_revision < u64::MAX
        && crate::prepared_state::prepared_work_completion_rule(current, next, true)
        && evidence.observation_in_order && evidence.check_in_order
        && evidence.valid_observation && evidence.valid_check_time;
    &&& (result is Some) <==> admissible
    &&& result matches Some(plan) ==> {
        &&& plan.revision as int == held_revision as int + 1
        &&& ((plan.home matches Some(PreparedHomeEffect::Settle)) <==> (next is Retired))
        &&& ((plan.home matches Some(PreparedHomeEffect::Upsert))
            <==> (next is Retiring && !(current is Retiring)))
    }
}

pub open spec fn prepared_retry_rule(
    observation: PreparedRetryObservation, attempt: usize, limit: usize, retry: bool,
) -> bool {
    retry <==> (attempt < limit && (observation is CommitRetry
        || (observation matches PreparedRetryObservation::BodyError { transient } && transient)))
}

}
