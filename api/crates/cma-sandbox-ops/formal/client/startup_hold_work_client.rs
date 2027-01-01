use cma_sandbox_ops::agent_worker::startup_hold_work_rules::startup_hold_before_rollback;
use vstd::prelude::*;

verus! {

pub fn check_startup_hold_before_rollback_rule(
    eligible: bool,
    now: Option<i64>,
    deadline: Option<i64>,
) {
    let accepted = startup_hold_before_rollback(eligible, now, deadline);
    let ghost before_deadline = match (now, deadline) {
        (Some(now), Some(deadline)) => now < deadline,
        _ => false,
    };
    assert(accepted <==> eligible && before_deadline); // checks startup_hold_before_rollback_rule with startup_hold_work_client::check_startup_hold_before_rollback_rule in startup_hold_sweep::startup_hold_admission_checks_the_original_deadline_and_parent

    let live = startup_hold_before_rollback(true, Some(8), Some(9));
    assert(live);
    let expired = startup_hold_before_rollback(true, Some(9), Some(9));
    assert(!expired);
    let missing = startup_hold_before_rollback(true, Some(8), None);
    assert(!missing);
    let unknown_time = startup_hold_before_rollback(true, None, Some(9));
    assert(!unknown_time);
    let other_work = startup_hold_before_rollback(false, Some(8), Some(9));
    assert(!other_work);
}

}
