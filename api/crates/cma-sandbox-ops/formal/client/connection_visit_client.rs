use cma_sandbox_ops::agent_worker::connection_visit_rules::{
    connection_visit_progress, ConnectionVisitObservation,
};
use vstd::prelude::*;

verus! {

pub fn check_connection_visit_progress_rule() {
    let completed = connection_visit_progress::<u64>(
        ConnectionVisitObservation::Completed, "first", false, true);
    let corrupt = connection_visit_progress::<u64>(
        ConnectionVisitObservation::Corrupt, "second", false, true);
    let promoted = connection_visit_progress::<u64>(
        ConnectionVisitObservation::Corrupt, "second", true, true);
    let refused = connection_visit_progress(
        ConnectionVisitObservation::Refused(42u64), "third", false, true);
    let ghost exact = completed is Ok && completed.unwrap().cursor == Some("first")
        && !completed.unwrap().warn && !completed.unwrap().resume_in_order
        && corrupt is Ok && corrupt.unwrap().cursor == Some("second") && corrupt.unwrap().warn
        && promoted is Ok && promoted.unwrap().cursor is None && promoted.unwrap().resume_in_order
        && refused == Err(42u64);
    assert(exact); // checks connection_visit_progress_rule with check_connection_visit_progress_rule in retained_connection::connection_visit_settlement_preserves_the_original_store_error
}

}
