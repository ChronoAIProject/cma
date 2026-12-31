use cma_core_store::agent_capacity_recovery::commit_result::RecoveryCommit;
use cma_core_store::agent_capacity_recovery::result_rules::ResultPhase;
use cma_core_store::agent_capacity_recovery::transactions::rules::*;
use vstd::prelude::*;

verus! {

fn new_work_needs_the_open_switch() {
    let open = admission_switch(true);
    let closed = admission_switch(false);
    assert(open is Ok && closed is Err); // checks recovery_admission_switch_rule with recovery_transactions_client::new_work_needs_the_open_switch in recovery_transactions::new_work_needs_the_open_switch
}

fn an_absent_result_stays_unknown() {
    let recorded = accepted_answer(Some(7u64));
    let absent = accepted_answer(None::<u64>);
    assert(recorded == Accepted::Recorded(7u64) && absent is Unknown); // checks recovery_accepted_answer_rule with recovery_transactions_client::an_absent_result_stays_unknown in recovery_transactions::an_absent_result_stays_unknown
}

fn a_claim_is_proposed_only_after_its_commit() {
    let committed = claim_answer(RecoveryCommit::Recorded(7u64), 0);
    let unknown = claim_answer(RecoveryCommit::<u64>::Unknown, 0);
    let aborted = claim_answer(RecoveryCommit::<u64>::KnownAbort, 0);
    assert(committed == Ok::<u64, Aborted>(7) && unknown == Ok::<u64, Aborted>(0) && aborted is Err); // checks recovery_claim_answer_rule with recovery_transactions_client::a_claim_is_proposed_only_after_its_commit in recovery_transactions::a_claim_is_proposed_only_after_its_commit
}

fn only_found_completed_work_is_a_repeated_completion() {
    let repeated = repeated_completion(ResultPhase::Completed, true);
    let missing = repeated_completion(ResultPhase::Completed, false);
    let attaching = repeated_completion(ResultPhase::Attaching, true);
    assert(repeated && !missing && !attaching); // checks recovery_repeated_completion_rule with recovery_transactions_client::only_found_completed_work_is_a_repeated_completion in recovery_transactions::only_found_completed_work_is_a_repeated_completion
}

} // verus!
