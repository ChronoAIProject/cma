use layer2_core::sandbox::store::pause_fences::advance_pause_fences;

verus! {

pub fn check_pause_fences(operation: u64, work: u64) {
    let actual = advance_pause_fences(operation, work);
    let selected = advance_pause_fences(8, 23);
    assert(selected == Some((9u64, 24u64))); // checks pause_fences_result with check_pause_fences in pause_fence_advancement_keeps_independent_fields_and_refuses_overflow
    let overflow = advance_pause_fences(0, u64::MAX);
    assert(overflow is None);
    match actual {
        Some((next_operation, next_work)) => {
            assert(next_operation as int == operation as int + 1);
            assert(next_work as int == work as int + 1);
        }
        None => assert(operation == u64::MAX || work == u64::MAX),
    }
}

} // verus!
