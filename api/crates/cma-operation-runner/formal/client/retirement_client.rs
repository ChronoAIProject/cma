use cma_operation_runner::retirement::{
    inactive_handoff, inactive_retirement_may_read, InactiveHandoff,
};

verus! {

pub fn check_inactive_retirement_may_read(retiring: Option<bool>) {
    let actual = inactive_retirement_may_read(retiring);
    let cancelled = inactive_retirement_may_read(None);
    let already_retiring = inactive_retirement_may_read(Some(true));
    let idle = inactive_retirement_may_read(Some(false));
    assert((actual <==> retiring == Some(false)) && !cancelled && !already_retiring && idle); // checks inactive_retirement_may_read_result with check_inactive_retirement_may_read in retirement::inactive_retirement_reads_only_nonretiring_receivers
}

pub fn check_inactive_handoff<E>(observed: Result<bool, E>) {
    let ghost original = observed;
    let reply = inactive_handoff(observed);
    let ghost actual = reply;
    let confirmed = inactive_handoff::<u8>(Ok(true));
    let pending = inactive_handoff::<u8>(Ok(false));
    let failed = inactive_handoff(Err(83u8));
    let ghost exact = ((actual is ClearTiming) <==> original == Ok(true))
        && ((actual is KeepTiming) <==> original == Ok(false))
        && (original matches Err(error) ==> actual == InactiveHandoff::Contain(error));
    assert(exact && confirmed is ClearTiming && pending is KeepTiming && failed == InactiveHandoff::Contain(83u8)); // checks inactive_handoff_result with check_inactive_handoff in retirement::inactive_handoff_preserves_confirmation_and_error
}

}
