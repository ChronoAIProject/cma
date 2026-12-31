verus! {

pub open spec fn credit_owner_poll_mode_rule<W>(worker: Option<W>, result: CreditOwnerPoll<W>) -> bool {
    match worker {
        Some(worker) => result matches CreditOwnerPoll::Drain(actual) && actual == worker,
        None => result is Refresh,
    }
}

pub open spec fn credit_owner_poll_next_rule(next: Option<String>, result: CreditOwnerPage) -> bool {
    match next {
        Some(cursor) => result matches CreditOwnerPage::Resume(actual) && actual@ == cursor@,
        None => result matches CreditOwnerPage::Restart { delay_seconds } && delay_seconds == 30,
    }
}

pub open spec fn credit_sweep_fresh_rule<T>(restriction: Option<&T>, result: bool) -> bool {
    result <==> restriction.is_some()
}

pub open spec fn credit_sweep_progress_rule(progress: CreditPauseProgress, result: bool) -> bool {
    result <==> !(progress is StandingUnconfirmed)
}

pub open spec fn credit_target_generation_rule(generation: Option<u64>, result: Option<u64>) -> bool {
    match result {
        Some(actual) => actual > 0 && generation == Some(actual),
        None => generation.is_none() || generation == Some(0),
    }
}

pub closed spec fn scanned_count(scan: &CreditTargetScan) -> u64 {
    scan.scanned
}

pub closed spec fn scanned_tail(scan: &CreditTargetScan) -> Option<String> {
    scan.tail
}

pub open spec fn credit_target_scan_start_rule(scan: &CreditTargetScan) -> bool {
    scanned_count(scan) == 0 && scanned_tail(scan).is_none()
}

pub open spec fn credit_target_scan_row_rule(
    before: &CreditTargetScan, after: &CreditTargetScan, id: String,
) -> bool {
    let successor = scanned_count(before) as int + 1;
    &&& scanned_count(after) as int == if successor <= u64::MAX { successor } else { u64::MAX as int }
    &&& scanned_tail(after) matches Some(actual) && actual@ == id@
}

pub open spec fn credit_target_next_rule(scan: &CreditTargetScan, limit: u64, result: Option<String>) -> bool {
    if scanned_count(scan) == limit {
        result == scanned_tail(scan)
    } else {
        result.is_none()
    }
}

}
