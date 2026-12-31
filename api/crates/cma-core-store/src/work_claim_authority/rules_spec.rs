verus! {

pub open spec fn held_work_fence_rule(holder: &str, fence: u64, result: Option<i64>) -> bool {
    &&& (result is Some <==> holder@.len() != 0 && 0 < fence <= i64::MAX as u64)
    &&& (result matches Some(stored) ==> stored as int == fence as int)
}

pub open spec fn acquisition_deadline_rule(until: Option<i64>, result: AcquisitionDeadline) -> bool {
    &&& (result is Due <==> until is None)
    &&& (result matches AcquisitionDeadline::Future(deadline) ==> until == Some(deadline))
}

}
