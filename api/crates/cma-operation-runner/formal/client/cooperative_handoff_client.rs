use cma_operation_runner::retirement::cooperative_handoff::*;

verus! {

pub fn check_cooperative_handoff_step() {
    let cancelled = cooperative_handoff_step(CooperativeAuthority::Cancelled(true));
    assert(cancelled is DetachCancelled); // checks cooperative_handoff_step_result with check_cooperative_handoff_step in retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
    assert(cooperative_handoff_step(CooperativeAuthority::Cancelled(false)) is ObserveCurrent);
    assert(cooperative_handoff_step(CooperativeAuthority::Current(true)) is ReadAgent);
    assert(cooperative_handoff_step(CooperativeAuthority::Current(false)) is Skip);
}

pub fn check_cooperative_handoff_snapshot() {
    let found = cooperative_handoff_snapshot::<u8, u8, u8>(Ok(Ok(Some(41))));
    assert(found == Some(Some(41u8))); // checks cooperative_handoff_snapshot_result with check_cooperative_handoff_snapshot in retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
    assert(cooperative_handoff_snapshot::<u8, u8, u8>(Ok(Ok(None))) == Some(None));
    assert(cooperative_handoff_snapshot::<u8, u8, u8>(Ok(Err(33u8))) is None);
    assert(cooperative_handoff_snapshot::<u8, u8, u8>(Err(71u8)) is None);
}

pub fn check_cancelled_owner_observation() {
    let done = cancelled_owner_observation::<u8>(Ok(true));
    assert(done.0); // checks cancelled_owner_observation_result with check_cancelled_owner_observation in retirement::cancelled_handoff_keeps_the_exact_read_and_error
    assert(done.1 is None);
    assert(cancelled_owner_observation::<u8>(Ok(false)) == (false, None));
    assert(cancelled_owner_observation(Err(71u8)) == (false, Some(71u8)));
}

}
