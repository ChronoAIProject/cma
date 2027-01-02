verus! {

pub open spec fn payload_event_cutoff_rule(minute: u64, result: Option<u64>) -> bool {
    let sum = minute as int + 60;
    match result {
        Some(value) => value as int == sum,
        None => sum > u64::MAX,
    }
}

pub open spec fn payload_fact_end_rule(start_ms: u64, result: Option<u64>) -> bool {
    let sum = start_ms as int + 60_000;
    match result {
        Some(value) => value as int == sum,
        None => sum > u64::MAX,
    }
}

pub open spec fn payload_milliseconds_rule(seconds: u64, result: Option<u64>) -> bool {
    let milliseconds = seconds as int * 1000;
    match result {
        Some(value) => value as int == milliseconds,
        None => milliseconds > u64::MAX,
    }
}

pub open spec fn payload_event_sequence_rule(now: u64, cutoff: u64, previous: u64, result: Option<u64>) -> bool {
    let admitted = cutoff <= now && (previous as int) < i64::MAX;
    match result {
        Some(sequence) => admitted && sequence as int == previous as int + 1,
        None => !admitted,
    }
}

pub open spec fn payload_historical_gap_rule(tracking: u64, capture: u64, result: Option<(u64, u64)>) -> bool {
    match result {
        Some((start, end)) => start == tracking && end == capture && start < end,
        None => tracking >= capture,
    }
}

pub open spec fn payload_metric_order_rule<T>(metrics: &[T; 3], order: (&T, &T, &T)) -> bool {
    *order.0 == metrics@[0] && *order.1 == metrics@[1] && *order.2 == metrics@[2]
}

}
