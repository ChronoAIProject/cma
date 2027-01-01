use cma_core_store::agent_log_segments::telemetry::rules::*;
use vstd::prelude::*;

verus! {

pub fn only_a_reconciliation_is_counted_while_it_runs() {
    proof {
        reveal_strlit("reconcile"); reveal_strlit("persist"); reveal_strlit("yes"); reveal_strlit("no");
        assert("reconcile"@.len() != "persist"@.len() && "yes"@.len() != "no"@.len());
    }
    let reconcile = phase_start("reconcile", false);
    let persist = phase_start("persist", true);
    assert(reconcile.in_flight && reconcile.rollover@ == "no"@ && !persist.in_flight && persist.rollover@ == "yes"@); // checks segment_phase_start_rule with segment_work_client::only_a_reconciliation_is_counted_while_it_runs in agent_log_segment_schema::segment_work_is_named_without_its_content
}

pub fn a_refusal_is_never_finished_work() {
    let done = work_outcome(WorkResult::Done);
    let unknown = work_outcome(WorkResult::Unknown);
    let conflict = work_outcome(WorkResult::SequenceConflict);
    let corrupt = work_outcome(WorkResult::Corrupt);
    let driver = work_outcome(WorkResult::Driver);
    assert(done@ == "ok"@ && unknown@ == "unknown"@ && conflict@ == "conflict"@ && corrupt@ == "integrity"@ && driver@ == "driver"@); // checks segment_work_outcome_rule with segment_work_client::a_refusal_is_never_finished_work in agent_log_segment_schema::segment_work_is_named_without_its_content
}

pub fn a_lag_has_its_distance_and_direction() {
    let behind = evidence_lag(10, 12);
    let ahead = evidence_lag(12, 10);
    let current = evidence_lag(7, 7);
    let widest = evidence_lag(i64::MIN, i64::MAX);
    assert(behind.0 == 2 && behind.1@ == "behind"@ && ahead.0 == 2 && ahead.1@ == "ahead"@ && current.0 == 0 && widest.0 == u64::MAX); // checks segment_evidence_lag_rule with segment_work_client::a_lag_has_its_distance_and_direction in agent_log_segment_schema::segment_work_is_named_without_its_content
}

}
