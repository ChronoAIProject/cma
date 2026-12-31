verus! {

pub open spec fn capacity_checks(bounds: CapacityBounds) -> Seq<(CapacityConfigurationError, bool)> {
    use CapacityConfigurationError::*;
    seq![
        (StreamLimit, 1 <= bounds.stream_limit <= 4096),
        (StreamReserve, bounds.stream_reserve < bounds.stream_limit),
        (RequestLimit, 1 <= bounds.request_limit <= 4096),
        (RequestReserve, bounds.request_reserve < bounds.request_limit),
        (SessionLimit, 16 <= bounds.session_limit <= 128),
        (SessionReserve, bounds.session_reserve < 16),
        (QueueLimit, bounds.queue_limit <= 1024),
        (QueueWait, 1_000_000 <= bounds.queue_wait_ns <= 60_000_000_000),
    ]
}

pub open spec fn configuration_fault_rule(
    bounds: CapacityBounds,
    result: Option<CapacityConfigurationError>,
) -> bool {
    let checks = capacity_checks(bounds);
    match result {
        Some(error) => exists |i: int| {
            &&& 0 <= i < checks.len()
            &&& checks[i].0 == error
            &&& !checks[i].1
            &&& forall |j: int| 0 <= j < i ==> (#[trigger] checks[j]).1
        },
        None => forall |i: int| 0 <= i < checks.len() ==> (#[trigger] checks[i]).1,
    }
}

pub open spec fn usable_capacity_rule(limit: usize, reserve: usize, result: usize) -> bool {
    &&& reserve >= limit ==> result == 0
    &&& reserve < limit ==> result as int + reserve as int == limit as int
}

pub open spec fn session_reserve_rule(configured: usize, result: usize) -> bool {
    &&& 4 <= result <= 15
    &&& configured < 4 ==> result == 4
    &&& configured > 15 ==> result == 15
    &&& 4 <= configured <= 15 ==> result == configured
}

pub open spec fn cap_range(value: int, minimum: int, maximum: int) -> int {
    if value < minimum { minimum } else if value > maximum { maximum } else { value }
}

pub open spec fn default_reserve(limit: int) -> int {
    if limit < 2 { 0 } else { cap_range(limit / 4, 1, 8) }
}

pub open spec fn default_request_reserve_rule(limit: usize, result: usize) -> bool {
    &&& result as int == default_reserve(limit as int)
    &&& limit > 0 ==> result < limit
}

pub open spec fn unpooled_request_reserve_rule(limit: usize, configured: usize, result: usize) -> bool {
    if limit <= 1 {
        result == 0
    } else {
        &&& result < limit
        &&& result as int == cap_range(configured as int, default_reserve(limit as int), limit as int - 1)
    }
}

pub open spec fn required_ready_count_rule(
    stream_instances: usize,
    request_instances: usize,
    result: Option<usize>,
) -> bool {
    match result {
        Some(count) => {
            &&& count > stream_instances
            &&& count > request_instances
            &&& (count as int - 1 == stream_instances || count as int - 1 == request_instances)
        },
        None => stream_instances == usize::MAX || request_instances == usize::MAX,
    }
}

}
