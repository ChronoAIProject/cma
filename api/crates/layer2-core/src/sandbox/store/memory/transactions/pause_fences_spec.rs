vstd::prelude::verus! {

pub open spec fn pause_fences_result(operation: u64, work: u64, result: Option<(u64, u64)>) -> bool {
    match result {
        Some((next_operation, next_work)) =>
            next_operation as int == operation as int + 1 && next_work as int == work as int + 1,
        None => operation == u64::MAX || work == u64::MAX,
    }
}

} // verus!
