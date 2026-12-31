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

}
