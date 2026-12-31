use cma_operation_runner::retirement::cooperative_handoff::*;

verus! {

pub fn check_cooperative_handoff_step() {
    let cancelled = cooperative_handoff_step(CooperativeAuthority::Cancelled(true));
    assert(cancelled is DetachCancelled); // checks cooperative_handoff_step_result with check_cooperative_handoff_step in retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
    let live = cooperative_handoff_step(CooperativeAuthority::Cancelled(false));
    let current = cooperative_handoff_step(CooperativeAuthority::Current(true));
    let stale = cooperative_handoff_step(CooperativeAuthority::Current(false));
    assert(live is ObserveCurrent);
    assert(current is ReadAgent);
    assert(stale is Skip);
}

pub fn check_cooperative_handoff_snapshot() {
    let found = cooperative_handoff_snapshot::<u8, u8, u8>(Ok(Ok(Some(41))));
    assert(found == Some(Some(41u8))); // checks cooperative_handoff_snapshot_result with check_cooperative_handoff_snapshot in retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
    let absent = cooperative_handoff_snapshot::<u8, u8, u8>(Ok(Ok(None)));
    let failed = cooperative_handoff_snapshot::<u8, u8, u8>(Ok(Err(33u8)));
    let timed_out = cooperative_handoff_snapshot::<u8, u8, u8>(Err(71u8));
    assert(absent == Some(None));
    assert(failed is None);
    assert(timed_out is None);
}

pub fn check_cancelled_owner_observation() {
    let done = cancelled_owner_observation::<u8>(Ok(true));
    assert(done.0); // checks cancelled_owner_observation_result with check_cancelled_owner_observation in retirement::cancelled_handoff_keeps_the_exact_read_and_error
    assert(done.1 is None);
    let retained = cancelled_owner_observation::<u8>(Ok(false));
    let failed = cancelled_owner_observation(Err(71u8));
    assert(retained == (false, None));
    assert(failed == (false, Some(71u8)));
}

}
