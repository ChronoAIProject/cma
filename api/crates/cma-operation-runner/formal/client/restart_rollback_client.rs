use cma_operation_runner::fenced_timeout::restart_rollback_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_rollback_step() {
    let ready = RollbackFacts {
        fence: Some(RollbackFence::Current), owner_fenced: true, current: Some(true),
        confirmed: Some(&1u8), lineage_fenced: true, stopped: Some(&2u8),
        written: Some(false), event_written: false,
    };
    let refused = rollback_step(&ready);
    assert(refused is Superseded); // checks restart_rollback_step_rule with restart_rollback_client::check_rollback_step in fenced_timeout::restart_rollback::rollback_requires_physical_stop_before_terminal_event
    let confirmed = rollback_step(&RollbackFacts { written: Some(true), ..ready });
    assert(confirmed is AppendEvent);
    let waiting = rollback_step(&RollbackFacts { confirmed: None, ..ready });
    assert(waiting is ConfirmStop);
}

pub fn check_rollback_reservation() {
    let resumed = rollback_reservation(true, RollbackPhase::FencingRollback, None);
    assert(resumed is Resume); // checks restart_reservation_rule with restart_rollback_client::check_rollback_reservation in fenced_timeout::restart_rollback::rollback_resume_cannot_take_a_new_cause
    let repeated = rollback_reservation(true, RollbackPhase::FencingRollback, Some(RollbackCause::Deadline));
    assert(repeated is Refuse);
    let deadline = rollback_reservation(true, RollbackPhase::Executing, Some(RollbackCause::Deadline));
    assert(deadline is Deadline);
}

}
