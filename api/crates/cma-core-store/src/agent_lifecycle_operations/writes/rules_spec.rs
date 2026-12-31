verus! {

pub open spec fn lifecycle_write_rule(matched: u64, result: Result<(), StoreError>) -> bool {
    if matched == 1 {
        result is Ok
    } else {
        result == Err::<(), StoreError>(StoreError::RevisionConflict { expected: 0, actual: 1 })
    }
}

pub open spec fn lifecycle_retry_rule(attempts: u32, delay: i64) -> bool {
    delay == if attempts <= 1 { 5_000int }
        else if attempts == 2 { 10_000int }
        else if attempts == 3 { 20_000int }
        else if attempts == 4 { 40_000int }
        else { 60_000int }
}

pub open spec fn lifecycle_quota_rule(refusals: Option<u32>, retry: Option<QuotaRetry>) -> bool {
    match refusals {
        None => retry == Some(QuotaRetry { delay_ms: 5_000, refusals: 1 }),
        Some(count) => if count == 1 {
            retry == Some(QuotaRetry { delay_ms: 10_000, refusals: 2 })
        } else {
            retry is None
        },
    }
}

pub open spec fn lifecycle_budget_rule(deadline: i64, now: i64, left: u64) -> bool {
    left == if deadline <= now { 0int }
        else if deadline - now >= 600_000 { 600_000int }
        else { deadline - now }
}

pub open spec fn lifecycle_observations_rule(count: usize, fit: bool) -> bool {
    fit == (1 <= count <= 2)
}

pub open spec fn records_progress(event: EventFacts, phase: &str, status: &str) -> bool {
    &&& event.phase@ == phase@
    &&& (event.status@ == status@ || event.status@ == "ready"@)
}

pub open spec fn lifecycle_progress_rule(known: &[EventFacts], phase: &str, status: &str, recorded: bool) -> bool {
    recorded <==> exists |i: int| 0 <= i < known@.len() && records_progress(#[trigger] known@[i], phase, status)
}

pub open spec fn lifecycle_highest_rule(known: &[EventFacts], highest: u64) -> bool {
    &&& forall |i: int| 0 <= i < known@.len() ==> (#[trigger] known@[i]).sequence <= highest
    &&& highest == 0 || exists |i: int| 0 <= i < known@.len() && (#[trigger] known@[i]).sequence == highest
}

pub open spec fn lifecycle_sequence_rule(sequence: u64, next: Option<u64>) -> bool {
    if sequence < i64::MAX {
        next == Some((sequence + 1) as u64)
    } else {
        next is None
    }
}

} // verus!
